//! The GPU lost on demand ([`Compositor::lose_gpu`]) and frames that fail (`yuna-core/src/drawing/recovery.rs`): every
//! window keeps its picture, captures fail in a way that may be asked again, and Yuna tries again a
//! bounded number of times. lavapipe, which nothing resets, plays the GPU.
//!
//! The compositor is `captures_out.rs`'s, a window in the first column of an output of 640 × 360.

use std::time::{Duration, Instant};

use rustix::fs::SealFlags;
use wayland_protocols::wp::color_representation::v1::client::wp_color_representation_surface_v1::{
    Coefficients, Range,
};
use yuna_clock::ClockMode;
use yuna_core::{
    AGENT_SEAT, CaptureSize, CaptureTarget, Compositor, Fault, FrameOutcome, FrameRecord,
    HeldFrames, PageLimits, Reopened,
};
use yuna_ipc::{Caller, Command};
use yuna_types::{PixelRect, WindowId};

use crate::capture_client::{FailureReason, Format};
use crate::captures_out::{
    PATIENCE, RED_IN_MEMORY, Story, WHOLE, XRGB8888, colour_of, shared, small_output,
};
use crate::client::memory_file_sealed_with;
use crate::colour_representation::is_jpegs;
use crate::dmabuf::{GREEN_CHROMA, SHARED_SIDE, video_of};
use crate::{BLUE, RED, assert_rests, run_armed_deadlines};

const RED_SHOWN: [u8; 4] = [255, 0, 0, 255];
const BLUE_SHOWN: [u8; 4] = [0, 0, 255, 255];

impl Story {
    /// The pixel at (`x`, `y`) of the output: R, G, B, A.
    fn shown_at(&mut self, x: u32, y: u32) -> [u8; 4] {
        let pixels = self
            .compositor
            .read_pixels(self.output, PixelRect::pixel(x, y));
        pixels.expect("it holds a frame")[..4]
            .try_into()
            .expect("a pixel")
    }

    /// Runs until the pixel at (100, 100) of the output `is` what is awaited, then until nothing is due.
    fn settle_once_shown(&mut self, is: fn(&[u8]) -> bool) {
        let until = Instant::now() + PATIENCE;
        // None while the GPU is lost.
        while !self
            .compositor
            .read_pixels(self.output, PixelRect::pixel(100, 100))
            .is_ok_and(|pixel| is(&pixel))
        {
            assert!(Instant::now() < until, "it is never shown");
            self.compositor
                .dispatch(Some(Duration::from_millis(1)))
                .expect("the compositor dispatches");
        }
        self.settle();
    }

    /// Commits the window filled with `colour`, and lets nothing be drawn yet.
    pub(crate) fn commit(&mut self, colour: u32) {
        self.client.attach(0, 296, 328, colour);
        self.client.request_frame(0);
        self.client.commit(0);
        self.client.roundtrip(&mut self.compositor);
    }

    fn drawn(&self) -> u64 {
        self.compositor.counters().frames_drawn
    }

    /// The output's last frames, the oldest first.
    fn frames(&self) -> Vec<FrameRecord> {
        let limits = PageLimits {
            frames: 100,
            records: 100,
        };
        self.compositor
            .frames(self.output, 0, limits)
            .expect("the output's frames")
            .frames
    }

    /// How they ended.
    fn outcomes(&self) -> Vec<FrameOutcome> {
        self.frames().iter().map(|frame| frame.outcome).collect()
    }

    /// How many of them failed.
    pub(crate) fn failed(&self) -> usize {
        let outcomes = self.outcomes();
        let failed = |outcome: &&FrameOutcome| **outcome == FrameOutcome::Failed;
        outcomes.iter().filter(failed).count()
    }
}

/// Lost at rest, the GPU is missed by the next frame alone: nothing asked it meanwhile. That frame
/// fails, and the output is drawn at once by the device opened again, its client asked nothing.
#[test]
fn a_gpu_lost_at_rest_is_missed_by_the_next_frame_which_is_drawn_again() {
    let mut story = Story::new(ClockMode::Manual);
    story.compositor.lose_gpu();
    assert_rests(&mut story.compositor);
    let drawn = story.drawn();
    let called_back = story.client.window(0).frames.len();
    story.commit(BLUE);
    let before = story.compositor.now();
    story.settle();
    assert!(story.compositor.now() - before < Duration::from_millis(100));
    assert_eq!(story.drawn(), drawn + 1);
    assert_eq!(story.shown_at(100, 100), BLUE_SHOWN);
    let outcomes = story.outcomes();
    assert!(
        outcomes.ends_with(&[FrameOutcome::Failed, FrameOutcome::Drawn]),
        "{outcomes:?}"
    );
    assert_eq!(story.client.window(0).frames.len(), called_back + 1);
    assert_rests(&mut story.compositor);
}

/// The windows keep their pictures, whichever way their client gave them, on every output, though none
/// of them draws; those hidden have theirs once shown.
#[test]
fn every_window_keeps_its_picture() {
    let mut story = Story::new(ClockMode::Manual);
    let second = story.client.open_window(&mut story.compositor);
    story.client.ack(second);
    let has_dmabufs = story.compositor.dmabuf_format_count() > 0;
    if has_dmabufs {
        let buffer = crate::dmabuf::shared_buffer(&mut story.client, BLUE);
        crate::dmabuf::show(&mut story.compositor, &mut story.client, second, &buffer);
    } else {
        story.client.attach(second, 296, 328, BLUE);
        story.client.commit(second);
        story.settle();
    }
    let other = story
        .compositor
        .add_output(small_output())
        .expect("another output");
    story.settle();
    let whole = PixelRect {
        x: 0,
        y: 0,
        width: WHOLE.0,
        height: WHOLE.1,
    };
    let picture = |story: &mut Story, output| {
        story
            .compositor
            .read_pixels(output, whole)
            .expect("a frame")
    };
    let before = [story.output, other].map(|output| picture(&mut story, output));
    let commits = story.compositor.counters().commits;

    story.compositor.lose_gpu();
    // A capture alone misses it.
    story.capture().expect("a capture is taken");
    let why = story.captured().expect_err("the GPU was lost");
    assert!(why.contains("capture again"), "{why}");
    story.settle();
    let after = [story.output, other].map(|output| picture(&mut story, output));
    assert!(before == after, "a picture changed");
    assert_eq!(story.compositor.counters().commits, commits);
    assert_rests(&mut story.compositor);
}

/// A buffer made while the GPU is lost is not refused for it, which would leave it empty for good: it is
/// shown once the GPU is opened again.
#[test]
fn a_buffer_made_while_the_gpu_is_lost_is_shown() {
    let mut story = Story::new(ClockMode::Manual);
    if story.compositor.dmabuf_format_count() == 0 {
        return;
    }
    story.compositor.lose_gpu();
    let buffer = crate::dmabuf::shared_buffer(&mut story.client, BLUE);
    crate::dmabuf::show(&mut story.compositor, &mut story.client, 0, &buffer);
    story.settle();
    assert!(story.client.state.dmabuf_results.is_empty(), "refused");
    assert_eq!(story.shown_at(100, 100), BLUE_SHOWN);

    // A first video's too, whose pipelines are the next renderer's.
    story.compositor.lose_gpu();
    let video = crate::dmabuf::video_of(&mut story.client, crate::dmabuf::GREEN_CHROMA);
    crate::dmabuf::show(&mut story.compositor, &mut story.client, 0, &video);
    story.settle();
    assert!(story.client.state.dmabuf_results.is_empty(), "refused");
    assert!(crate::dmabuf::is_green(&story.shown_at(100, 100)));
    assert_rests(&mut story.compositor);
}

/// A video on screen when the GPU is lost is drawn by the renderer opened again. On the real clock too, the
/// loop compiles its pipelines then, before any frame that would wait for a task.
#[test]
fn a_video_shown_is_drawn_by_the_next_renderer() {
    let mut story = Story::new(ClockMode::Real);
    if story.compositor.dmabuf_format_count() == 0 {
        return;
    }
    let video = crate::dmabuf::video_of(&mut story.client, crate::dmabuf::GREEN_CHROMA);
    let side = crate::dmabuf::SHARED_SIDE;
    story.client.attach_buffer(0, &video, side, side);
    story.client.commit(0);
    story.client.roundtrip(&mut story.compositor);
    story.settle_once_shown(crate::dmabuf::is_green);

    let (tell, told) = std::sync::mpsc::channel::<()>();
    story.compositor.set_video_compile_hook(move || {
        let _ = tell.send(());
    });
    story.compositor.lose_gpu();
    // A capture alone misses the GPU.
    story.capture().expect("a capture is taken");
    story.captured().expect_err("the GPU was lost");
    let until = Instant::now() + PATIENCE;
    while !story.compositor.is_ready_for_videos() {
        assert!(Instant::now() < until, "nothing compiles them");
        story
            .compositor
            .dispatch(Some(Duration::from_millis(1)))
            .expect("the compositor dispatches");
    }
    story.settle_once_shown(crate::dmabuf::is_green);
    drop(story);
    told.recv().expect_err("a task compiled them");
}

/// A first video that waits for its pipelines is not left waiting for those of a GPU that is lost, though
/// the task that compiles them never ends.
#[test]
fn a_loss_lets_a_first_video_go_that_waits_for_its_pipelines() {
    let mut story = Story::new(ClockMode::Real);
    if story.compositor.dmabuf_format_count() == 0 {
        return;
    }
    let (go_on, held) = std::sync::mpsc::channel::<()>();
    story.compositor.set_video_compile_hook(move || {
        let _ = held.recv();
    });
    let video = crate::dmabuf::video_of(&mut story.client, crate::dmabuf::GREEN_CHROMA);
    let side = crate::dmabuf::SHARED_SIDE;
    story.client.attach_buffer(0, &video, side, side);
    story.client.commit(0);
    story.client.roundtrip(&mut story.compositor);
    assert_eq!(story.compositor.fences_waited(), 1);

    // Another client's window, whose frame misses the GPU.
    story.compositor.lose_gpu();
    let mut other = crate::client::Client::connect(&mut story.compositor);
    let beside = other.open_window(&mut story.compositor);
    other.ack(beside);
    other.attach(beside, 64, 64, RED);
    other.commit(beside);
    other.roundtrip(&mut story.compositor);
    story.settle_once_shown(crate::dmabuf::is_green);
    assert_eq!(story.compositor.fences_waited(), 0);
    // Never let go: it would compile while the tests' process ends.
    std::mem::forget(go_on);
}

/// Lost while a frame is drawn and captures of every kind are copied or wait, the GPU fails them all,
/// each once, and nothing is written into their buffers; asked again, they are right.
#[test]
fn captures_fail_at_a_loss_and_may_be_asked_again() {
    let mut story = Story::new(ClockMode::Manual);
    let name = story.name();
    let (mut wlr, mut ext) = (story.wlr(), story.ext());
    let session = ext.start_session(&name);
    let blank = vec![0; (WHOLE.0 * WHOLE.1) as usize];
    let has_dmabufs = {
        let frame = wlr.frame(&name, None);
        wlr.roundtrip(&mut story.compositor);
        let told = wlr.events(frame).dmabuf.is_some();
        wlr.destroy(frame);
        told
    };
    let into_dmabuf = |wlr: &mut crate::wlr_capture_client::WlrCaptureClient, with_damage| {
        let frame = wlr.frame(&name, None);
        let file = memory_file_sealed_with(&blank, SealFlags::SHRINK);
        let buffer = shared(wlr, &file, WHOLE, XRGB8888);
        wlr.copy_into(frame, &buffer, (file, WHOLE.0 * 4), with_damage);
        frame
    };
    // What the client copied already, so that a copy with damage waits for a new frame.
    let first = wlr.frame(&name, None);
    wlr.copy(first, Format::Xrgb8888, WHOLE, false);
    story.serve_wlr(&mut wlr);

    // Copied.
    story.compositor.hold_captures(true);
    story.capture().expect("a capture is taken");
    let of_wlr = wlr.frame(&name, None);
    wlr.copy(of_wlr, Format::Xrgb8888, WHOLE, false);
    let of_ext = ext.capture(session, Format::Argb8888, WHOLE.0, WHOLE.1);
    let written = has_dmabufs.then(|| into_dmabuf(&mut wlr, false));
    let mut lost = vec![of_wlr];
    lost.extend(written);
    wlr.roundtrip(&mut story.compositor);
    story.serve_ext(&mut ext);
    assert_eq!(
        story.compositor.captures_copied(),
        2 + usize::from(has_dmabufs)
    );
    // Waiting for a new frame, then for the one in flight.
    let waiting = wlr.frame(&name, None);
    wlr.copy(waiting, Format::Xrgb8888, WHOLE, true);
    lost.push(waiting);
    if has_dmabufs {
        lost.push(into_dmabuf(&mut wlr, true));
    }
    wlr.roundtrip(&mut story.compositor);
    story.compositor.hold_frames(HeldFrames::InFlight);
    story.commit(BLUE);
    run_armed_deadlines(&mut story.compositor);
    assert_eq!(story.compositor.frames_out(), 1);

    story.compositor.lose_gpu();
    story.compositor.hold_frames(HeldFrames::Free);
    story.compositor.hold_captures(false);
    story.settle();
    wlr.roundtrip(&mut story.compositor);
    ext.roundtrip(&mut story.compositor);
    story.captured().expect_err("the GPU was lost");
    for &frame in &lost {
        let events = wlr.events(frame);
        assert!(events.failed && !events.ready(), "{frame}: {events:?}");
        // The GPU had written the first dmabuf.
        if Some(frame) != written {
            assert_eq!(wlr.pixel(frame, 100, 100), [0; 4], "{frame}");
        }
    }
    assert_eq!(ext.frame(of_ext).failed, Some(FailureReason::Unknown));
    assert_eq!(ext.pixel(of_ext, 100, 100), [0; 4]);
    ext.destroy_frame(of_ext);
    assert_eq!(story.compositor.pending_captures(), 0);
    assert_eq!(story.compositor.captures_copied(), 0);

    story.capture().expect("a capture is taken");
    let of_wlr = wlr.frame(&name, None);
    wlr.copy(of_wlr, Format::Xrgb8888, WHOLE, true);
    let of_ext = ext.capture(session, Format::Argb8888, WHOLE.0, WHOLE.1);
    let mut asked = vec![of_wlr];
    if has_dmabufs {
        asked.push(into_dmabuf(&mut wlr, false));
    }
    story.serve_wlr(&mut wlr);
    story.serve_ext(&mut ext);
    let capture = story.captured().expect("an image");
    assert_eq!(colour_of(&capture), [0, 0, 255]);
    assert_eq!(wlr.events(of_wlr).damage, [(0, 0, WHOLE.0, WHOLE.1)]);
    let blue = [255, 0, 0];
    for frame in asked {
        assert!(wlr.events(frame).ready(), "{:?}", wlr.events(frame));
        assert_eq!(wlr.pixel(frame, 100, 100)[..3], blue);
    }
    assert_eq!(ext.pixel(of_ext, 100, 100)[..3], blue);
    story.assert_over();
}

/// On the real clock, the tasks that wait for the GPU tell of the loss, and wait for the device opened
/// again: frames and captures go on.
#[test]
fn on_the_real_clock_frames_and_captures_go_on() {
    let mut story = Story::new(ClockMode::Real);
    let name = story.name();
    let mut wlr = story.wlr();
    for round in 0..2 {
        story.compositor.lose_gpu();
        for (colour, shown) in [(BLUE, BLUE_SHOWN), (RED, RED_SHOWN)] {
            story.paint(colour);
            assert_eq!(story.shown_at(100, 100), shown, "{round}");
        }
        let frame = wlr.frame(&name, None);
        wlr.copy(frame, Format::Xrgb8888, WHOLE, false);
        let until = Instant::now() + PATIENCE;
        while !wlr.events(frame).ready() {
            assert!(!wlr.events(frame).failed && Instant::now() < until);
            wlr.roundtrip(&mut story.compositor);
        }
        assert_eq!(wlr.pixel(frame, 100, 100), RED_IN_MEMORY);
        story.capture().expect("a capture is taken");
        let capture = story.captured().expect("an image");
        assert_eq!(colour_of(&capture), [255, 0, 0]);
    }
    story.settle();
    story.assert_over();
}

/// A frame whose submission is refused is drawn again a second later, though nothing changes, with
/// the causes of the one that failed.
#[test]
fn a_frame_that_failed_is_drawn_again_by_itself() {
    let mut story = Story::new(ClockMode::Manual);
    let drawn = story.drawn();
    story.compositor.fail_renderer(Fault::Submission);
    story.commit(BLUE);
    let failed_at = story.compositor.now();
    let next = |story: &Story| story.compositor.next_deadline().expect("it is tried again");
    while next(&story) < failed_at + Duration::from_millis(500) {
        let wait = next(&story) - story.compositor.now();
        story.compositor.advance(wait).expect("the clock moves");
    }
    assert_eq!(story.drawn(), drawn);
    let again = next(&story) - failed_at;
    assert!(again <= Duration::from_millis(1_050), "{again:?}");
    story.settle();
    assert_eq!(story.drawn(), drawn + 1);
    assert_eq!(story.shown_at(100, 100), BLUE_SHOWN);
    let frames = story.frames();
    let [.., failed, last] = frames.as_slice() else {
        panic!("two frames at least");
    };
    assert_eq!(failed.outcome, FrameOutcome::Failed);
    assert_eq!(last.outcome, FrameOutcome::Drawn);
    assert!(last.causes == failed.causes, "{last:?}");
    assert_rests(&mut story.compositor);
}

/// A client's capture asked once a frame failed has the output drawn again for it, sooner than it
/// would be by itself.
#[test]
fn a_clients_capture_has_a_failed_frame_drawn_again() {
    let mut story = Story::new(ClockMode::Manual);
    let name = story.name();
    let mut wlr = story.wlr();
    let failed = story.failed();
    story.compositor.fail_renderer(Fault::Submission);
    story.commit(BLUE);
    while story.failed() == failed {
        let next = story.compositor.next_deadline().expect("a refresh is due");
        let wait = next.saturating_sub(story.compositor.now());
        story.compositor.advance(wait).expect("the clock moves");
    }
    let asked_at = story.compositor.now();
    let frame = wlr.frame(&name, None);
    wlr.copy(frame, Format::Xrgb8888, WHOLE, false);
    story.serve_wlr(&mut wlr);
    let events = wlr.events(frame);
    assert!(events.ready(), "{events:?}");
    let waited = events.presented.expect("a time") - asked_at;
    assert!(waited < Duration::from_millis(500), "{waited:?}");
    assert_eq!(wlr.pixel(frame, 100, 100)[..3], [255, 0, 0]);
    story.assert_over();
}

/// A capture of a story's window, asked after `command` and before the windows are arranged again, is
/// refused at the refresh that arranges them, whose drawing fails, not once the output is drawn again.
/// Gives why.
fn refused_at_a_failed_arrangement(command: impl FnOnce(WindowId) -> Command) -> String {
    let mut story = Story::new(ClockMode::Manual);
    let window = story.compositor.windows()[0].id;
    story
        .compositor
        .command(Caller::on_seat(AGENT_SEAT), command(window))
        .expect("the command is carried out");
    let target = CaptureTarget::Window(window);
    story
        .compositor
        .capture(target, CaptureSize::Physical, None)
        .expect("the capture waits for the arrangement");
    story.compositor.fail_renderer(Fault::Submission);
    let asked_at = story.compositor.now();
    let failed = story.failed();
    while story.failed() == failed {
        let next = story.compositor.next_deadline().expect("a refresh is due");
        let wait = next.saturating_sub(story.compositor.now());
        story.compositor.advance(wait).expect("the clock moves");
    }
    assert!(story.compositor.now() - asked_at < Duration::from_millis(500));
    let captures = story.compositor.take_captures();
    let [(_, Err(why))] = captures.as_slice() else {
        panic!("one capture, refused: {captures:?}");
    };
    let why = why.clone();
    story.settle();
    assert_rests(&mut story.compositor);
    why
}

/// A window that the arrangement hides is said to be hidden, though nothing is drawn.
#[test]
fn a_hidden_windows_capture_is_refused_though_its_refresh_draws_nothing() {
    let why = refused_at_a_failed_arrangement(|window| Command::Minimise(Some(window)));
    assert!(why.contains("hidden"), "{why}");
}

/// A window that the arrangement shows is captured no more than its output, whose frame failed.
#[test]
fn a_shown_windows_capture_fails_with_the_frame_that_arranges_it() {
    let why = refused_at_a_failed_arrangement(|window| Command::SetFullscreen {
        window: Some(window),
        on: true,
    });
    assert!(!why.contains("hidden"), "{why}");
}

/// An output whose frames keep failing is drawn again ten times, then waits for something to change:
/// it wakes nothing for ever.
#[test]
fn an_output_that_keeps_failing_is_drawn_again_ten_times() {
    let mut story = Story::new(ClockMode::Manual);
    story.compositor.fail_renderer(Fault::Submission);
    story.commit(BLUE);
    let mut before = 0;
    while let Some(at) = story.compositor.next_deadline() {
        let wait = at.saturating_sub(story.compositor.now());
        story.compositor.advance(wait).expect("the clock moves");
        if story.failed() > before {
            before = story.failed();
            story.compositor.fail_renderer(Fault::Submission);
        }
        assert!(before < 20, "it never stops");
    }
    assert_eq!(before, 11, "the frame, then ten tries");
    assert_rests(&mut story.compositor);
    // One more fault waits: this frame meets it, and the one drawn again a second later is right.
    story.commit(RED);
    story.settle();
    assert_eq!(story.shown_at(100, 100), RED_SHOWN);
    assert_rests(&mut story.compositor);
}

/// A GPU that opens again at the third try: Yuna goes on. One that does not come back ends Yuna, with
/// the reason, ten seconds later.
#[test]
fn a_gpu_that_does_not_come_back_ends_yuna() {
    let mut story = Story::new(ClockMode::Manual);
    let advance = |compositor: &mut Compositor| compositor.advance(Duration::from_secs(1));
    story.compositor.have_renderers_open(Reopened::Refused);
    story.compositor.lose_gpu();
    story.commit(BLUE);
    for _ in 0..3 {
        advance(&mut story.compositor).expect("it tries");
    }
    // A capture asked meanwhile fails at once.
    story.capture().expect("a capture is taken");
    story.captured().expect_err("no GPU");
    story.compositor.have_renderers_open(Reopened::Sound);
    advance(&mut story.compositor).expect("it is back");
    story.settle();
    assert_eq!(story.shown_at(100, 100), BLUE_SHOWN);

    story.compositor.have_renderers_open(Reopened::Refused);
    story.compositor.lose_gpu();
    story.commit(RED);
    let tries = (1..30).find_map(|second| {
        let ended = advance(&mut story.compositor).err();
        ended.map(|error| (second, error.to_string()))
    });
    let (second, why) = tries.expect("it stops trying");
    assert!((9..=12).contains(&second), "{second}");
    assert!(why.contains("the GPU was lost"), "{why}");
}

/// A GPU that opens again but draws nothing: one try a second at most, then the end.
#[test]
fn a_gpu_lost_again_and_again_ends_yuna() {
    let mut story = Story::new(ClockMode::Manual);
    story.compositor.have_renderers_open(Reopened::Lost);
    story.compositor.lose_gpu();
    story.commit(BLUE);
    let started = story.compositor.now();
    let why = loop {
        let at = story.compositor.next_deadline().expect("it tries");
        let wait = at.saturating_sub(story.compositor.now());
        if let Err(error) = story.compositor.advance(wait) {
            break error;
        }
    };
    let took = story.compositor.now() - started;
    assert!((9..=11).contains(&took.as_secs()), "{took:?}: {why}");
}

/// A GPU that hangs, on the real clock: the task that waits for its frame says that it is overdue, the
/// refresh fails and its capture with it, and the window is called back. Once the GPU goes on, the
/// output is drawn again, with the causes of the frame that failed among its own.
#[test]
fn a_frame_the_gpu_hangs_with_is_overdue_then_drawn_again() {
    let mut story = Story::new(ClockMode::Real);
    story
        .compositor
        .bound_frames(Duration::from_millis(50))
        .expect("the task starts again");
    story.compositor.fail_renderer(Fault::Hang(true));
    let drawn = story.drawn();
    story.commit(BLUE);
    let until = Instant::now() + PATIENCE;
    while !story.outcomes().ends_with(&[FrameOutcome::Failed]) {
        assert!(Instant::now() < until, "it is never overdue");
        story
            .compositor
            .dispatch(Some(Duration::from_millis(5)))
            .expect("the compositor dispatches");
    }
    assert!(story.compositor.is_drawing());
    let failed = story.frames().pop().expect("the frame");

    story.compositor.fail_renderer(Fault::Hang(false));
    while story.drawn() == drawn {
        assert!(Instant::now() < until, "it is never drawn again");
        story
            .compositor
            .dispatch(Some(Duration::from_millis(5)))
            .expect("the compositor dispatches");
    }
    story.settle();
    assert_eq!(story.shown_at(100, 100), BLUE_SHOWN);
    let last = story.frames().pop().expect("the frame drawn again");
    assert_eq!(last.outcome, FrameOutcome::Drawn);
    assert!(last.causes == failed.causes, "{failed:?}, then {last:?}");
    story.settle();
}

/// Whatever stage an agent's capture is at when the GPU is lost, it says to ask again: its frame being
/// drawn, or its pixels copied, on the real clock too.
#[test]
fn a_capture_lost_says_to_ask_again() {
    let mut story = Story::new(ClockMode::Manual);
    story.compositor.hold_frames(HeldFrames::InFlight);
    story.commit(BLUE);
    run_armed_deadlines(&mut story.compositor);
    assert_eq!(story.compositor.frames_out(), 1);
    story.capture().expect("a capture is taken");
    story.compositor.lose_gpu();
    story.compositor.hold_frames(HeldFrames::Free);
    let drawn = story.captured().expect_err("lost");

    let mut story = Story::new(ClockMode::Real);
    story.compositor.hold_captures(true);
    story.capture().expect("a capture is taken");
    let until = Instant::now() + PATIENCE;
    while story.compositor.captures_copied() == 0 {
        assert!(Instant::now() < until, "it is never copied");
        story
            .compositor
            .dispatch(Some(Duration::from_millis(1)))
            .expect("the compositor dispatches");
    }
    story.compositor.lose_gpu();
    story.compositor.hold_captures(false);
    let copied = story.captured().expect_err("lost");
    for why in [drawn, copied] {
        assert!(why.contains("capture again"), "{why}");
    }
}

/// On an output at rest, the first call to meet a loss may be the one that takes memory for a capture:
/// Yuna learns it there too, and the next capture is right.
#[test]
fn a_loss_told_by_an_allocation_is_learned() {
    let mut story = Story::new(ClockMode::Manual);
    story.compositor.fail_renderer(Fault::LostAtAllocation);
    story.capture().expect("a capture is taken");
    let why = story.captured().expect_err("the GPU was lost");
    assert!(why.contains("capture again"), "{why}");
    story.settle();
    story.capture().expect("a capture is taken");
    let capture = story.captured().expect("an image");
    assert_eq!(colour_of(&capture), [255, 0, 0]);
    story.assert_over();
}

/// What a client says of its video's coding holds after the loss.
#[test]
fn a_video_is_drawn_as_its_client_said_after_the_loss() {
    let mut story = Story::new(ClockMode::Real);
    if story.compositor.dmabuf_format_count() == 0 {
        return;
    }
    let surface = story.client.window(0).surface.clone();
    let manager = story.client.bind_colour_representation();
    let said = story.client.colour_representation_of(&manager, &surface);
    said.set_coefficients_and_range(Coefficients::Bt601, Range::Full);
    let video = video_of(&mut story.client, GREEN_CHROMA);
    let side = SHARED_SIDE;
    story.client.attach_buffer(0, &video, side, side);
    story.client.commit(0);
    story.client.roundtrip(&mut story.compositor);
    story.settle_once_shown(is_jpegs);

    story.compositor.lose_gpu();
    story.capture().expect("a capture is taken");
    story.captured().expect_err("the GPU was lost");
    let until = Instant::now() + PATIENCE;
    while !story.compositor.is_ready_for_videos() {
        assert!(Instant::now() < until, "no pipelines");
        let round = story.compositor.dispatch(Some(Duration::from_millis(1)));
        round.expect("it runs");
    }
    story.settle_once_shown(is_jpegs);
}
