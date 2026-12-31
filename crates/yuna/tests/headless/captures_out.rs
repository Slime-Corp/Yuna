//! What happens while a capture is copied, off the loop (`yuna-core/src/drawing/captures_out.rs`): the output is drawn
//! again, its size changes, it goes, or whoever asked stops waiting. The copies are held where the
//! moment matters ([`Compositor::hold_captures`]).
//!
//! The compositor is `screencopy.rs`'s: one output of 640 × 360 pixels at 60 Hz and scale 1, a window
//! in its first column, 296 wide at (16, 16).

use std::fs::File;
use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use rustix::event::{EventfdFlags, eventfd};
use rustix::fs::{SealFlags, fcntl_add_seals};
use wayland_client::protocol::wl_buffer::WlBuffer;

use yuna_clock::ClockMode;
use yuna_core::{
    CaptureSize, CaptureTarget, CaptureTicket, CapturedFrame, Compositor, Config,
    MAX_CAPTURE_SESSIONS_PER_CLIENT, OutputMode,
};
use yuna_types::{OutputId, PixelRect, WindowId};

use crate::capture_client::{CaptureClient, FailureReason, Format};
use crate::client::Client;
use crate::client::memory_file_sealed_with;
use crate::dmabuf::LINEAR;
use crate::wlr_capture_client::WlrCaptureClient;
use crate::{BLUE, RED, assert_rests, run_armed_deadlines};

pub(crate) const PATIENCE: Duration = Duration::from_secs(60);
pub(crate) const WHOLE: (u32, u32) = (640, 360);
/// XRGB8888's fourcc.
pub(crate) const XRGB8888: u32 = u32::from_le_bytes(*b"XR24");
/// Colours as a buffer holds them: B, G, R, and an opaque alpha.
pub(crate) const RED_IN_MEMORY: [u8; 4] = [0, 0, 255, 255];
const BLUE_IN_MEMORY: [u8; 4] = [255, 0, 0, 255];
/// The window, in its output's pixels.
const WINDOW: (u32, u32, u32, u32) = (16, 16, 296, 328);

/// An agent's seat of one small output, whose window is red.
pub(crate) struct Story {
    pub(crate) compositor: Compositor,
    pub(crate) output: OutputId,
    pub(crate) client: Client,
}

impl Story {
    pub(crate) fn new(clock: ClockMode) -> Story {
        Story::with(Config {
            clock,
            ..crate::of_an_agents_seat()
        })
    }

    pub(crate) fn with(config: Config) -> Story {
        let mut compositor = Compositor::new(config).expect("the compositor starts");
        let output = compositor
            .add_output(small_output())
            .expect("the seat's output");
        let mut client = Client::connect(&mut compositor);
        let window = client.open_window(&mut compositor);
        client.ack(window);
        let mut story = Story {
            compositor,
            output,
            client,
        };
        story.paint(RED);
        story
    }

    /// Draws the window filled with `colour`.
    pub(crate) fn paint(&mut self, colour: u32) {
        self.client.attach(0, 296, 328, colour);
        self.client.commit(0);
        self.settle();
    }

    /// Runs until nothing is asked, drawn nor due, the copies held apart.
    pub(crate) fn settle(&mut self) {
        let until = Instant::now() + PATIENCE;
        self.client.roundtrip(&mut self.compositor);
        loop {
            if self.compositor.clock_mode() == ClockMode::Manual {
                run_armed_deadlines(&mut self.compositor);
            }
            self.compositor
                .dispatch(Some(Duration::from_millis(1)))
                .expect("the compositor dispatches");
            if !self.compositor.is_drawing() && self.compositor.next_deadline().is_none() {
                break;
            }
            assert!(Instant::now() < until, "it never rests");
        }
        self.client.roundtrip(&mut self.compositor);
    }

    /// Asks an agent's capture of the whole output.
    pub(crate) fn capture(&mut self) -> Result<CaptureTicket, yuna_core::Error> {
        let target = CaptureTarget::Output {
            output: Some(self.output),
            region: None,
        };
        self.compositor.capture(target, CaptureSize::Physical, None)
    }

    /// The one capture answered, waited for.
    pub(crate) fn captured(&mut self) -> Result<CapturedFrame, String> {
        let until = Instant::now() + PATIENCE;
        loop {
            let mut captured = self.compositor.take_captures();
            if let Some((_, capture)) = captured.pop() {
                assert!(captured.is_empty(), "one alone");
                return capture;
            }
            assert!(Instant::now() < until, "no capture is answered");
            self.compositor
                .dispatch(Some(Duration::from_millis(1)))
                .expect("the compositor dispatches");
        }
    }

    pub(crate) fn name(&self) -> String {
        format!("HEADLESS-{}", self.output.0)
    }

    pub(crate) fn wlr(&mut self) -> WlrCaptureClient {
        WlrCaptureClient::connect(&mut self.compositor)
    }

    pub(crate) fn ext(&mut self) -> CaptureClient {
        CaptureClient::connect(&mut self.compositor)
    }

    /// `capture`'s requests read, and what they ask done.
    pub(crate) fn serve_wlr(&mut self, capture: &mut WlrCaptureClient) {
        capture.roundtrip(&mut self.compositor);
        self.settle();
        capture.roundtrip(&mut self.compositor);
    }

    pub(crate) fn serve_ext(&mut self, capture: &mut CaptureClient) {
        capture.roundtrip(&mut self.compositor);
        self.settle();
        capture.roundtrip(&mut self.compositor);
    }

    /// Nothing of a capture is left, and Yuna rests.
    pub(crate) fn assert_over(&mut self) {
        assert_eq!(self.compositor.pending_captures(), 0);
        assert_eq!(self.compositor.captures_copied(), 0);
        if self.compositor.clock_mode() == ClockMode::Manual {
            assert_rests(&mut self.compositor);
        }
    }
}

pub(crate) fn small_output() -> OutputMode {
    OutputMode::new(WHOLE.0, WHOLE.1, 60.0, 1.0).expect("a mode")
}

/// The red, green and blue of the pixel at (100, 100) of `capture`'s image, inside the window.
pub(crate) fn colour_of(capture: &CapturedFrame) -> [u8; 3] {
    let at = ((100 * capture.mapping.width + 100) * 3) as usize;
    let image = capture.image();
    [image[at], image[at + 1], image[at + 2]]
}

/// Whether Yuna, in this process, still maps the memory named `name`.
fn is_mapped(name: &str) -> bool {
    let maps = std::fs::read_to_string("/proc/self/maps").expect("this process's mappings");
    maps.contains(name)
}

/// Whether Yuna lets go of the memory named `name`, which it does on a thread of its own.
fn is_let_go(name: &str) -> bool {
    let until = Instant::now() + Duration::from_secs(10);
    while is_mapped(name) {
        if Instant::now() > until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    true
}

/// Captures that are copied hold the picture of their frame, whatever is drawn meanwhile: no frame
/// waits for them. A client's next one is told what changed since.
#[test]
fn an_output_is_drawn_again_while_its_captures_are_copied() {
    let mut story = Story::new(ClockMode::Manual);
    let name = story.name();
    let (mut wlr, mut ext) = (story.wlr(), story.ext());
    let session = ext.start_session(&name);
    story.compositor.hold_captures(true);
    story.capture().expect("a capture is taken");
    let of_wlr = wlr.frame(&name, None);
    wlr.copy(of_wlr, Format::Xrgb8888, WHOLE, true);
    let of_ext = ext.capture(session, Format::Argb8888, WHOLE.0, WHOLE.1);
    wlr.roundtrip(&mut story.compositor);
    story.serve_ext(&mut ext);
    assert_eq!(story.compositor.pending_captures(), 0);
    assert_eq!(
        story.compositor.captures_copied(),
        2,
        "an agent's, and one for both clients"
    );

    let drawn = story.compositor.counters().frames_drawn;
    story.paint(BLUE);
    assert_eq!(story.compositor.counters().frames_drawn, drawn + 1);
    assert!(story.compositor.take_captures().is_empty());
    wlr.roundtrip(&mut story.compositor);
    ext.roundtrip(&mut story.compositor);
    assert!(!wlr.events(of_wlr).ready() && !ext.frame(of_ext).ready);

    story.compositor.hold_captures(false);
    let capture = story.captured().expect("an image");
    assert_eq!(colour_of(&capture), [255, 0, 0]);
    wlr.roundtrip(&mut story.compositor);
    ext.roundtrip(&mut story.compositor);
    assert!(wlr.events(of_wlr).ready() && ext.frame(of_ext).ready);
    assert_eq!(wlr.pixel(of_wlr, 100, 100), RED_IN_MEMORY);
    assert_eq!(ext.pixel(of_ext, 100, 100), RED_IN_MEMORY);
    ext.destroy_frame(of_ext);

    // What was drawn while they were copied is new to both.
    let of_wlr = wlr.frame(&name, None);
    wlr.copy(of_wlr, Format::Xrgb8888, WHOLE, true);
    let of_ext = ext.capture(session, Format::Argb8888, WHOLE.0, WHOLE.1);
    story.serve_wlr(&mut wlr);
    story.serve_ext(&mut ext);
    assert_eq!(wlr.events(of_wlr).damage, [WINDOW]);
    let (x, y, width, height) = WINDOW;
    let window = (x as i32, y as i32, width as i32, height as i32);
    assert_eq!(ext.frame(of_ext).damage, [window]);
    assert_eq!(wlr.pixel(of_wlr, 100, 100), BLUE_IN_MEMORY);
    assert_eq!(ext.pixel(of_ext, 100, 100), BLUE_IN_MEMORY);
    story.assert_over();
}

/// A frame destroyed while it is copied: its buffer is its client's again, and nothing is written into
/// it. So is a frame of a client that leaves.
#[test]
fn a_frame_destroyed_while_it_is_copied_writes_nothing() {
    let mut story = Story::new(ClockMode::Manual);
    let name = story.name();
    let (mut wlr, mut ext) = (story.wlr(), story.ext());
    let session = ext.start_session(&name);
    story.compositor.hold_captures(true);
    let of_wlr = wlr.frame(&name, None);
    let memory = wlr.copy(of_wlr, Format::Xrgb8888, WHOLE, false);
    let of_ext = ext.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
    let mut leaving = story.wlr();
    let left = leaving.frame(&name, None);
    leaving.copy(left, Format::Xrgb8888, WHOLE, false);
    leaving.roundtrip(&mut story.compositor);
    wlr.roundtrip(&mut story.compositor);
    story.serve_ext(&mut ext);
    assert_eq!(story.compositor.captures_copied(), 1, "one for them all");

    wlr.destroy(of_wlr);
    wlr.destroy_buffer(of_wlr);
    ext.destroy_frame(of_ext);
    drop(leaving);
    wlr.roundtrip(&mut story.compositor);
    ext.roundtrip(&mut story.compositor);
    story.compositor.hold_captures(false);
    story.serve_wlr(&mut wlr);
    assert_eq!(wlr.pixel(of_wlr, 100, 100), [0; 4]);
    assert_eq!(ext.pixel(of_ext, 100, 100), [0; 4]);
    assert!(is_let_go(&memory), "its buffer is let go");
    story.assert_over();
}

/// An output removed while its captures are copied: the picture is what was asked, but for a session,
/// which stops and fails its frame, as the protocol says.
#[test]
fn an_output_removed_while_its_captures_are_copied_gives_their_picture() {
    let mut story = Story::new(ClockMode::Manual);
    story
        .compositor
        .add_output(small_output())
        .expect("another output");
    story.settle();
    let name = story.name();
    let (mut wlr, mut ext) = (story.wlr(), story.ext());
    let session = ext.start_session(&name);
    story.compositor.hold_captures(true);
    story.capture().expect("a capture is taken");
    let of_wlr = wlr.frame(&name, None);
    wlr.copy(of_wlr, Format::Xrgb8888, WHOLE, false);
    let of_ext = ext.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
    wlr.roundtrip(&mut story.compositor);
    story.serve_ext(&mut ext);

    story
        .compositor
        .remove_output(story.output)
        .expect("removed");
    ext.roundtrip(&mut story.compositor);
    assert!(ext.session(session).stopped);
    assert_eq!(ext.frame(of_ext).failed, Some(FailureReason::Stopped));
    story.compositor.hold_captures(false);
    let capture = story.captured().expect("an image");
    assert_eq!(colour_of(&capture), [255, 0, 0]);
    wlr.roundtrip(&mut story.compositor);
    assert_eq!(wlr.pixel(of_wlr, 100, 100), RED_IN_MEMORY);
    assert_eq!(ext.pixel(of_ext, 100, 100), [0; 4], "its client's again");
    ext.roundtrip(&mut story.compositor);
    assert!(!ext.frame(of_ext).ready);
    story.settle();
    story.assert_over();
}

/// A window waiting for its place can outgrow even the largest output it could have been on.
/// As for a capture of the resized output, the agent can ask again.
#[test]
fn a_window_that_outgrows_its_capture_can_be_asked_again() {
    let mut story = Story::new(ClockMode::Manual);
    story.compositor.rearrange();
    let target = CaptureTarget::Window(WindowId(1));
    story
        .compositor
        .capture(target, CaptureSize::Physical, None)
        .expect("a capture");
    let larger = OutputMode::new(1280, 720, 60.0, 2.0).expect("a mode");
    story
        .compositor
        .configure_output(story.output, larger)
        .expect("resized");
    story.settle();
    let why = story.captured().expect_err("the old memory no longer fits");
    assert!(why.contains("capture it again"), "{why}");
    story
        .compositor
        .capture(target, CaptureSize::Physical, None)
        .expect("a new capture");
    let frame = story.captured().expect("a larger image");
    assert_eq!(frame.mapping.width, WINDOW.2 * 2);
    story.assert_over();
}

/// An output given another size while its captures are copied: they end as they were asked, and a
/// client's next frame, of the new size, is damaged whole.
#[test]
fn an_output_resized_while_its_captures_are_copied_gives_their_picture() {
    let mut story = Story::new(ClockMode::Manual);
    let name = story.name();
    let mut wlr = story.wlr();
    story.compositor.hold_captures(true);
    story.capture().expect("a capture is taken");
    let frame = wlr.frame(&name, None);
    wlr.copy(frame, Format::Xrgb8888, WHOLE, true);
    story.serve_wlr(&mut wlr);
    let larger = OutputMode::new(800, 600, 60.0, 1.0).expect("a mode");
    story
        .compositor
        .configure_output(story.output, larger)
        .expect("the mode is taken");
    story.settle();
    story.compositor.hold_captures(false);
    let capture = story.captured().expect("an image");
    assert_eq!((capture.mapping.width, capture.mapping.height), WHOLE);
    assert_eq!(colour_of(&capture), [255, 0, 0]);
    wlr.roundtrip(&mut story.compositor);
    assert!(wlr.events(frame).ready());
    assert_eq!(wlr.pixel(frame, 100, 100), RED_IN_MEMORY);

    let next = wlr.frame(&name, None);
    wlr.copy(next, Format::Xrgb8888, (800, 600), true);
    story.serve_wlr(&mut wlr);
    assert!(wlr.events(next).ready(), "{:?}", wlr.events(next));
    assert_eq!(wlr.events(next).damage, [(0, 0, 800, 600)]);
    story.assert_over();
}

/// Frames destroyed while they are copied still count among their client's, and captures cancelled
/// among agents', until their copies are over: asking and forgetting is no way past the bounds.
#[test]
fn copies_nobody_waits_for_count_until_they_are_over() {
    let mut story = Story::new(ClockMode::Manual);
    let name = story.name();
    let (mut wlr, mut ext) = (story.wlr(), story.ext());
    let session = ext.start_session(&name);
    story.compositor.hold_captures(true);
    for round in 0..=MAX_CAPTURE_SESSIONS_PER_CLIENT {
        let within = round < MAX_CAPTURE_SESSIONS_PER_CLIENT;
        let of_wlr = wlr.frame(&name, None);
        wlr.copy(of_wlr, Format::Xrgb8888, WHOLE, false);
        let of_ext = ext.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
        story.serve_wlr(&mut wlr);
        story.serve_ext(&mut ext);
        assert_eq!(wlr.events(of_wlr).failed, !within, "{round}");
        let failed = ext.frame(of_ext).failed;
        assert_eq!(failed, (!within).then_some(FailureReason::Unknown));
        wlr.destroy(of_wlr);
        ext.destroy_frame(of_ext);
        wlr.roundtrip(&mut story.compositor);
        ext.roundtrip(&mut story.compositor);
        // Agents' are bounded at as many.
        match story.capture() {
            Ok(ticket) => {
                assert!(within, "{round}");
                story.compositor.cancel_capture(ticket);
            }
            Err(refused) => assert!(!within, "{round}: {refused}"),
        }
    }
    story.compositor.hold_captures(false);
    story.settle();
    story.compositor.take_captures();
    let of_wlr = wlr.frame(&name, None);
    wlr.copy(of_wlr, Format::Xrgb8888, WHOLE, false);
    story.serve_wlr(&mut wlr);
    assert!(wlr.events(of_wlr).ready());
    story.capture().expect("a capture is taken again");
    story.captured().expect("an image");
    story.assert_over();
}

/// The loop has not taken any of the task's answers yet. Each request already has a
/// place, including the ones for which no copy has reached the GPU.
#[test]
fn an_agents_captures_count_while_their_memory_is_made() {
    let mut story = Story::new(ClockMode::Real);
    let tickets = [(); 4].map(|()| story.capture().expect("within the bound"));
    assert!(story.capture().is_err());
    for ticket in tickets {
        story.compositor.cancel_capture(ticket);
    }
    let until = Instant::now() + PATIENCE;
    while story.compositor.pending_captures() > 0 {
        assert!(Instant::now() < until, "the cancelled captures never ended");
        story
            .compositor
            .dispatch(Some(Duration::from_millis(1)))
            .expect("dispatch");
    }
    story.capture().expect("room again");
    story.captured().expect("an image");
    story.assert_over();
}

/// An isolated capture leaves no spare. Two in quick succession leave one for the next:
/// a fault on the next allocation then reaches only the request after that one.
#[test]
fn an_agent_reuses_memory_only_when_it_captures_repeatedly() {
    for count in [1, 2] {
        let mut story = Story::new(ClockMode::Real);
        let mut frames = Vec::new();
        for _ in 0..count {
            story.capture().expect("a capture");
            frames.push(story.captured().expect("an image"));
        }
        // Return them together, without waiting for another drawing in between.
        for frame in frames {
            story.compositor.take_back_capture(frame);
        }
        story
            .compositor
            .fail_renderer(yuna_core::Fault::LostAtAllocation);
        if count == 2 {
            story.capture().expect("a capture");
            let frame = story.captured().expect("no allocation for the spare");
            assert_eq!(colour_of(&frame), [255, 0, 0]);
        }
        story.capture().expect("a capture");
        let why = story
            .captured()
            .expect_err("an allocation loses the device");
        assert!(why.contains("capture again"), "{why}");
    }
}

/// On the real clock, the captures' task makes their memory, waits for the GPU and writes: every kind
/// is right.
#[test]
fn captures_are_right_on_the_real_clock() {
    let mut story = Story::new(ClockMode::Real);
    let name = story.name();
    let (mut wlr, mut ext) = (story.wlr(), story.ext());
    let session = ext.start_session(&name);
    for (colour, memory) in [(BLUE, BLUE_IN_MEMORY), (RED, RED_IN_MEMORY)] {
        story.paint(colour);
        let [blue, green, red, _] = memory;
        for target in [
            CaptureTarget::Window(WindowId(1)),
            CaptureTarget::Output {
                output: None,
                region: None,
            },
        ] {
            story
                .compositor
                .capture(target, CaptureSize::Logical, None)
                .expect("a capture is taken");
            let capture = story.captured().expect("an image");
            assert_eq!(colour_of(&capture), [red, green, blue], "{target:?}");
        }
        let of_wlr = wlr.frame(&name, Some((90, 90, 20, 20)));
        wlr.copy(of_wlr, Format::Xrgb8888, (20, 20), true);
        let of_ext = ext.capture(session, Format::Argb8888, WHOLE.0, WHOLE.1);
        let until = Instant::now() + PATIENCE;
        while !wlr.events(of_wlr).ready() || !ext.frame(of_ext).ready {
            assert!(Instant::now() < until, "{:?}", wlr.events(of_wlr));
            wlr.roundtrip(&mut story.compositor);
            ext.roundtrip(&mut story.compositor);
        }
        assert_eq!(wlr.pixel(of_wlr, 10, 10), memory);
        assert_eq!(ext.pixel(of_ext, 100, 100), memory);
        ext.destroy_frame(of_ext);
    }
    story.settle();
    story.assert_over();
}

/// On the real clock, a capture cancelled, or whose output goes, while its memory is being made leaves
/// nothing behind; the second fails once.
#[test]
fn a_capture_dropped_while_its_memory_is_made_leaves_nothing() {
    let mut story = Story::new(ClockMode::Real);
    let spare = story
        .compositor
        .add_output(small_output())
        .expect("another output");
    story.settle();
    let ticket = story.capture().expect("a capture is taken");
    assert_eq!(story.compositor.pending_captures(), 1, "its memory is made");
    story.compositor.cancel_capture(ticket);
    assert_eq!(story.compositor.pending_captures(), 1, "it still counts");
    let target = CaptureTarget::Output {
        output: Some(spare),
        region: None,
    };
    let of_spare = story
        .compositor
        .capture(target, CaptureSize::Logical, None)
        .expect("a capture is taken");
    story.compositor.remove_output(spare).expect("removed");
    let captured = story.compositor.take_captures();
    let [(failed, Err(why))] = captured.as_slice() else {
        panic!("one capture failed: {captured:?}");
    };
    assert_eq!(*failed, of_spare);
    assert!(why.contains("removed"), "{why}");

    let mut wlr = story.wlr();
    let frame = wlr.frame(&story.name(), None);
    wlr.copy(frame, Format::Xrgb8888, WHOLE, false);
    wlr.destroy(frame);
    wlr.roundtrip(&mut story.compositor);
    let until = Instant::now() + PATIENCE;
    while story.compositor.pending_captures() > 0 {
        assert!(Instant::now() < until, "a capture is left");
        story.settle();
    }
    assert!(story.compositor.take_captures().is_empty());
    assert_eq!(wlr.pixel(frame, 100, 100), [0; 4]);
    story.assert_over();
}

/// A copy of a region with damage waits for the output's next frame that draws something, wherever it
/// draws, and is told what changed in that region alone: uwui's tools ask one pixel to know that a
/// frame came.
#[test]
fn a_region_is_told_its_own_damage() {
    let mut story = Story::new(ClockMode::Manual);
    let name = story.name();
    let mut wlr = story.wlr();
    let regions = [(100, 100, 20, 10), (306, 100, 20, 10), (400, 100, 20, 10)];
    let copies = |wlr: &mut WlrCaptureClient, story: &mut Story| {
        let frames = regions.map(|region| {
            let frame = wlr.frame(&name, Some(region));
            wlr.copy(frame, Format::Xrgb8888, (20, 10), true);
            frame
        });
        story.serve_wlr(wlr);
        frames
    };
    for frame in copies(&mut wlr, &mut story) {
        assert_eq!(wlr.events(frame).damage, [(0, 0, 20, 10)], "a first copy");
    }
    let frames = copies(&mut wlr, &mut story);
    assert!(frames.iter().all(|&frame| !wlr.events(frame).ready()));

    story.paint(BLUE);
    wlr.roundtrip(&mut story.compositor);
    let [inside, across, outside] = frames.map(|frame| wlr.events(frame).clone());
    assert_eq!(inside.damage, [(0, 0, 20, 10)]);
    assert_eq!(across.damage, [(0, 0, 6, 10)]);
    assert_eq!(outside.damage, []);
    assert!(inside.ready() && across.ready() && outside.ready());
    assert_eq!(wlr.pixel(frames[0], 5, 5), BLUE_IN_MEMORY);
    story.assert_over();
}

/// A frame Yuna refuses gives its buffer back: once its client destroys it, Yuna keeps none of its
/// memory.
#[test]
fn a_frame_refused_gives_its_buffer_back() {
    let mut story = Story::new(ClockMode::Manual);
    let name = story.name();
    let mut wlr = story.wlr();
    let first = wlr.frame(&name, None);
    wlr.copy(first, Format::Xrgb8888, WHOLE, true);
    story.serve_wlr(&mut wlr);
    let frames: Vec<(usize, String)> = (0..=MAX_CAPTURE_SESSIONS_PER_CLIENT)
        .map(|_| {
            let frame = wlr.frame(&name, None);
            (frame, wlr.copy(frame, Format::Xrgb8888, WHOLE, true))
        })
        .collect();
    story.serve_wlr(&mut wlr);
    let (refused, memory) = &frames[MAX_CAPTURE_SESSIONS_PER_CLIENT];
    assert!(wlr.events(*refused).failed, "past the bound");
    assert!(is_mapped(memory));
    wlr.destroy_buffer(*refused);
    wlr.roundtrip(&mut story.compositor);
    assert!(is_let_go(memory));

    // The others fail with their output's frames, which change size.
    let larger = OutputMode::new(800, 600, 60.0, 1.0).expect("a mode");
    story
        .compositor
        .configure_output(story.output, larger)
        .expect("the mode is taken");
    wlr.roundtrip(&mut story.compositor);
    for (frame, memory) in &frames[..MAX_CAPTURE_SESSIONS_PER_CLIENT] {
        assert!(wlr.events(*frame).failed);
        wlr.destroy_buffer(*frame);
        wlr.roundtrip(&mut story.compositor);
        assert!(is_let_go(memory));
    }
    story.settle();
    story.assert_over();
}

/// A buffer of `size` in `file`, sealed against shrinking, as a dmabuf of `format`.
pub(crate) fn shared(
    client: &mut WlrCaptureClient,
    file: &File,
    (width, height): (u32, u32),
    format: u32,
) -> WlBuffer {
    let params = client.client.create_dmabuf_params();
    params.add(
        file.as_fd(),
        0,
        0,
        width * 4,
        (LINEAR >> 32) as u32,
        LINEAR as u32,
    );
    let size = (width as i32, height as i32);
    client
        .client
        .create_dmabuf_buffer_at_once(&params, size, format)
}

/// A frame copied into a dmabuf, where Yuna's renderer copies into one: named after its size, written
/// by the renderer alone, with the same damage. One of another size or format is a protocol error; one
/// its client sealed against writing fails its frame, and Yuna lets it go.
#[test]
fn a_frame_is_copied_into_a_dmabuf() {
    let mut story = Story::new(ClockMode::Manual);
    let name = story.name();
    let mut wlr = story.wlr();
    let first = wlr.frame(&name, None);
    wlr.roundtrip(&mut story.compositor);
    let Some(told) = wlr.events(first).dmabuf else {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI lets lavapipe import dmabufs, through /dev/udmabuf (ci.yml)"
        );
        eprintln!("the renderer copies into no dmabuf: clients use wl_shm");
        return;
    };
    assert_eq!(told, (XRGB8888, WHOLE.0, WHOLE.1));
    let blank = vec![0; (WHOLE.0 * WHOLE.1) as usize];
    let memory = || memory_file_sealed_with(&blank, SealFlags::SHRINK);
    let copy = |wlr: &mut WlrCaptureClient, frame: usize, file: &File| {
        let buffer = shared(wlr, file, WHOLE, XRGB8888);
        let file = file.try_clone().expect("the descriptor copies");
        wlr.copy_into(frame, &buffer, (file, WHOLE.0 * 4), true);
    };
    copy(&mut wlr, first, &memory());
    story.serve_wlr(&mut wlr);
    assert!(wlr.events(first).ready(), "{:?}", wlr.events(first));
    assert_eq!(wlr.events(first).damage, [(0, 0, 640, 360)]);
    assert_eq!(wlr.pixel(first, 100, 100)[..3], RED_IN_MEMORY[..3]);
    let corner = story
        .compositor
        .read_pixels(story.output, PixelRect::pixel(639, 359))
        .expect("drawn");
    let [blue, green, red, _] = wlr.pixel(first, 639, 359);
    assert_eq!([red, green, blue], corner[..3]);

    let next = wlr.frame(&name, None);
    copy(&mut wlr, next, &memory());
    story.serve_wlr(&mut wlr);
    assert!(!wlr.events(next).ready(), "nothing is new");
    story.paint(BLUE);
    wlr.roundtrip(&mut story.compositor);
    assert_eq!(wlr.events(next).damage, [WINDOW]);
    assert_eq!(wlr.pixel(next, 100, 100)[..3], BLUE_IN_MEMORY[..3]);

    // Sealed once Yuna took it: the renderer can write it no more.
    let sealed = wlr.frame(&name, None);
    let file = memory();
    let buffer = shared(&mut wlr, &file, WHOLE, XRGB8888);
    wlr.roundtrip(&mut story.compositor);
    fcntl_add_seals(&file, SealFlags::FUTURE_WRITE).expect("the memfd takes a seal");
    let same = file.try_clone().expect("the descriptor copies");
    wlr.copy_into(sealed, &buffer, (same, WHOLE.0 * 4), false);
    story.serve_wlr(&mut wlr);
    assert!(wlr.events(sealed).failed);
    story.assert_over();

    for (size, format) in [
        ((320, 360), XRGB8888),
        (WHOLE, u32::from_le_bytes(*b"AR24")),
    ] {
        let mut wrong = story.wlr();
        let frame = wrong.frame(&name, None);
        let file = memory();
        let buffer = shared(&mut wrong, &file, size, format);
        wrong.copy_into(frame, &buffer, (file, size.0 * 4), false);
        let ended = wrong.client.try_roundtrip(&mut story.compositor);
        assert!(ended.is_err(), "{size:?} of {format:#x}");
    }
    story.settle();
    story.assert_over();
}

/// A frame asked with damage waits as long as nothing changes. Its dmabuf is not imported meanwhile,
/// or a driver would have the frames of every output wait for what its client does in it (ADR-0210).
#[test]
fn a_dmabuf_that_waits_is_not_imported() {
    let mut story = Story::new(ClockMode::Manual);
    let still = story
        .compositor
        .add_output(small_output())
        .expect("another output");
    story.settle();
    let name = format!("HEADLESS-{}", still.0);
    let mut wlr = story.wlr();
    let first = wlr.frame(&name, None);
    wlr.copy(first, Format::Xrgb8888, WHOLE, false);
    story.serve_wlr(&mut wlr);
    assert!(wlr.events(first).ready());
    if wlr.events(first).dmabuf.is_none() {
        return;
    }
    let next = wlr.frame(&name, None);
    copy_into_a_dmabuf(&mut wlr, next, true);
    story.serve_wlr(&mut wlr);
    for colour in [BLUE, RED] {
        let drawn = story.compositor.counters().frames_drawn;
        story.paint(colour);
        assert_eq!(story.compositor.counters().frames_drawn, drawn + 1);
        assert_eq!(story.compositor.imported_bytes(), 0);
    }
    assert_eq!(story.compositor.pending_captures(), 1);
}

/// A dmabuf that a GPU still uses, as an encoder does the frame before, is copied into once that is
/// done; no frame waits for it. Its frame destroyed meanwhile, nothing is waited for.
#[test]
fn a_dmabuf_still_used_is_copied_into_once_it_is_not() {
    let mut story = Story::new(ClockMode::Manual);
    let name = story.name();
    let mut wlr = story.wlr();
    let first = wlr.frame(&name, None);
    wlr.roundtrip(&mut story.compositor);
    if wlr.events(first).dmabuf.is_none() {
        return;
    }
    let used = eventfd(0, EventfdFlags::CLOEXEC).expect("an eventfd");
    let fence = used.try_clone().expect("a copy");
    story
        .compositor
        .set_fence_of_buffer(move |_| fence.try_clone().ok());
    let forgotten = wlr.frame(&name, None);
    copy_into_a_dmabuf(&mut wlr, first, false);
    copy_into_a_dmabuf(&mut wlr, forgotten, false);
    story.serve_wlr(&mut wlr);
    // Both copies have their fences. The window's own drawing is ready.
    story.compositor.set_fence_of_buffer(|_| None);
    let drawn = story.compositor.counters().frames_drawn;
    story.paint(BLUE);
    assert_eq!(story.compositor.counters().frames_drawn, drawn + 1);
    assert_eq!(story.compositor.pending_captures(), 2);
    assert!(!wlr.events(first).ready());
    wlr.destroy(forgotten);
    story.serve_wlr(&mut wlr);
    assert_eq!(story.compositor.pending_captures(), 1);
    rustix::io::write(&used, &1u64.to_ne_bytes()).expect("the fence signalled");
    story.serve_wlr(&mut wlr);
    assert!(wlr.events(first).ready(), "{:?}", wlr.events(first));
    assert_eq!(wlr.pixel(first, 100, 100)[..3], BLUE_IN_MEMORY[..3]);
    story.assert_over();
}

pub(crate) fn copy_into_a_dmabuf(wlr: &mut WlrCaptureClient, frame: usize, with_damage: bool) {
    let blank = vec![0; (WHOLE.0 * WHOLE.1) as usize];
    let file = memory_file_sealed_with(&blank, SealFlags::SHRINK);
    let buffer = shared(wlr, &file, WHOLE, XRGB8888);
    wlr.copy_into(frame, &buffer, (file, WHOLE.0 * 4), with_damage);
}

/// A second frame asked with damage while the first is copied: it has nothing new to show.
#[test]
fn a_frame_with_damage_waits_past_the_one_being_copied() {
    let mut story = Story::new(ClockMode::Manual);
    let name = story.name();
    let mut wlr = story.wlr();
    story.compositor.hold_captures(true);
    let frames = [(); 2].map(|()| {
        let frame = wlr.frame(&name, None);
        wlr.copy(frame, Format::Xrgb8888, WHOLE, true);
        story.serve_wlr(&mut wlr);
        frame
    });
    story.compositor.hold_captures(false);
    story.serve_wlr(&mut wlr);
    assert!(wlr.events(frames[0]).ready());
    assert!(!wlr.events(frames[1]).ready(), "the same picture");
    story.paint(BLUE);
    wlr.roundtrip(&mut story.compositor);
    assert_eq!(wlr.events(frames[1]).damage, [WINDOW]);
}

/// A manager gets a picture once, even if it asks twice in one round. If the first copy
/// never reaches it, the second takes its place without waiting for the output to change.
#[test]
fn only_a_delivered_picture_makes_the_next_copy_wait() {
    for (together, destroy, fail) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let mut story = Story::new(ClockMode::Manual);
        let name = story.name();
        let mut wlr = story.wlr();
        story.compositor.hold_captures(true);
        let [first, next] = [(); 2].map(|()| {
            let frame = wlr.frame(&name, None);
            wlr.copy(frame, Format::Xrgb8888, WHOLE, true);
            if !together {
                story.serve_wlr(&mut wlr);
            }
            frame
        });
        story.serve_wlr(&mut wlr);
        if destroy {
            wlr.destroy(first);
        } else if fail {
            wlr.destroy_buffer(first);
        }
        story.serve_wlr(&mut wlr);
        story.compositor.hold_captures(false);
        story.serve_wlr(&mut wlr);
        if together {
            assert!(wlr.events(first).ready());
            assert!(!wlr.events(next).ready());
            story.paint(BLUE);
            story.serve_wlr(&mut wlr);
            assert_eq!(wlr.events(next).damage, [WINDOW]);
        } else {
            assert_eq!(wlr.events(first).failed, fail);
            assert_eq!(wlr.events(next).damage, [(0, 0, WHOLE.0, WHOLE.1)]);
        }
        assert!(wlr.events(next).ready());
        story.assert_over();
    }
}

/// Asks for `parts` of the output with damage, in one round, each into a dmabuf if `dmabuf`: the
/// frames, and the dmabufs' files. None where Yuna copies into no dmabuf.
fn ask_together(
    story: &mut Story,
    wlr: &mut WlrCaptureClient,
    parts: [(i32, i32, i32, i32); 2],
    dmabuf: bool,
) -> Option<([usize; 2], Vec<File>)> {
    let name = story.name();
    let sizes = parts.map(|(_, _, width, height)| (width as u32, height as u32));
    let frames = parts.map(|part| wlr.frame(&name, Some(part)));
    wlr.roundtrip(&mut story.compositor);
    if !dmabuf {
        for (frame, size) in frames.into_iter().zip(sizes) {
            wlr.copy(frame, Format::Xrgb8888, size, true);
        }
        return Some((frames, Vec::new()));
    }
    wlr.events(frames[0]).dmabuf?;
    let mut files = Vec::new();
    let buffers = sizes.map(|size| {
        let blank = vec![0; (size.0 * size.1) as usize];
        let file = memory_file_sealed_with(&blank, SealFlags::SHRINK);
        files.push(file.try_clone().expect("a copy"));
        (shared(wlr, &file, size, XRGB8888), file)
    });
    wlr.roundtrip(&mut story.compositor);
    for ((frame, size), (buffer, file)) in frames.into_iter().zip(sizes).zip(buffers) {
        wlr.copy_into(frame, &buffer, (file, size.0 * 4), true);
    }
    Some((frames, files))
}

/// Two regions asked in one round are two pictures: neither waits for the other, whatever they are
/// copied into. The same region asked twice is one picture: the second frame waits for a change.
#[test]
fn only_the_same_region_asked_again_waits() {
    let left = (0, 0, 320, 360);
    let right = (320, 0, 320, 360);
    for dmabuf in [false, true] {
        for (parts, at_once) in [([left, right], true), ([left, left], false)] {
            let mut story = Story::new(ClockMode::Manual);
            let mut wlr = story.wlr();
            let Some((frames, _)) = ask_together(&mut story, &mut wlr, parts, dmabuf) else {
                return;
            };
            story.serve_wlr(&mut wlr);
            let ready = frames.map(|frame| wlr.events(frame).ready());
            assert_eq!(ready, [true, at_once], "dmabuf: {dmabuf}, {parts:?}");
            for frame in frames
                .into_iter()
                .filter(|&frame| wlr.events(frame).ready())
            {
                assert_eq!(wlr.events(frame).damage, [(0, 0, 320, 360)]);
            }
            story.paint(BLUE);
            story.serve_wlr(&mut wlr);
            assert!(wlr.events(frames[1]).ready());
            story.assert_over();
        }
    }
}

/// Finishing the right half inline must not wake the duplicate of the left half
/// while the first copy of the left half is still waiting for submission.
#[test]
fn a_duplicate_region_arms_no_second_refresh() {
    let mut story = Story::new(ClockMode::Manual);
    let mut wlr = story.wlr();
    let name = story.name();
    let [right, left, again] = [320, 0, 0].map(|x| {
        let frame = wlr.frame(&name, Some((x, 0, 320, 360)));
        wlr.copy(frame, Format::Xrgb8888, (320, 360), true);
        frame
    });
    let compositor = &mut story.compositor;
    wlr.roundtrip(compositor);
    let at = compositor.next_deadline().expect("one refresh");
    compositor
        .advance(at.saturating_sub(compositor.now()))
        .expect("the refresh");
    wlr.roundtrip(compositor);
    assert!(wlr.events(right).ready() && wlr.events(left).ready());
    assert!(!wlr.events(again).ready());
    assert_rests(compositor);
    story.paint(BLUE);
    story.serve_wlr(&mut wlr);
    assert!(wlr.events(again).ready());
    story.assert_over();
}

/// One copy has already gone to the GPU before the next region is ready. Neither
/// consumes the other's first damage, even when the first is still being copied.
#[test]
fn a_region_has_its_own_history_across_submissions() {
    for hold in [true, false] {
        let mut story = Story::new(ClockMode::Manual);
        let name = story.name();
        let mut wlr = story.wlr();
        story.compositor.hold_captures(hold);
        let frames = [0, 320].map(|x| {
            let frame = wlr.frame(&name, Some((x, 0, 320, 360)));
            wlr.copy(frame, Format::Xrgb8888, (320, 360), true);
            story.serve_wlr(&mut wlr);
            frame
        });
        story.compositor.hold_captures(false);
        story.serve_wlr(&mut wlr);
        for frame in frames {
            assert!(wlr.events(frame).ready());
            assert_eq!(wlr.events(frame).damage, [(0, 0, 320, 360)]);
        }
        story.assert_over();
    }
}

/// A successful copy of the right half cannot consume a failed copy of the left.
#[test]
fn a_failed_region_can_be_retried_beside_another_region() {
    let mut story = Story::new(ClockMode::Manual);
    let mut wlr = story.wlr();
    let name = story.name();
    let left = (0, 0, 320, 360);
    let Some(([first, next], files)) = ask_together(&mut story, &mut wlr, [left; 2], true) else {
        return;
    };
    fcntl_add_seals(&files[0], SealFlags::FUTURE_WRITE).expect("the memfd takes a seal");
    let right = wlr.frame(&name, Some((320, 0, 320, 360)));
    wlr.copy(right, Format::Xrgb8888, (320, 360), true);
    story.serve_wlr(&mut wlr);
    assert!(wlr.events(first).failed);
    for frame in [right, next] {
        assert!(wlr.events(frame).ready());
        assert_eq!(wlr.events(frame).damage, [(0, 0, 320, 360)]);
    }
    story.assert_over();
}

/// The first of two frames of one region cannot be copied: the second has the picture at once,
/// though nothing changes.
#[test]
fn a_frame_refused_leaves_its_picture_to_the_next() {
    let mut story = Story::new(ClockMode::Manual);
    let mut wlr = story.wlr();
    let whole = (0, 0, WHOLE.0 as i32, WHOLE.1 as i32);
    let Some((frames, files)) = ask_together(&mut story, &mut wlr, [whole; 2], true) else {
        return;
    };
    fcntl_add_seals(&files[0], SealFlags::FUTURE_WRITE).expect("the memfd takes a seal");
    story.serve_wlr(&mut wlr);
    assert!(wlr.events(frames[0]).failed);
    assert!(wlr.events(frames[1]).ready());
    story.assert_over();
}

/// A client that leaves while the memory of its captures is made takes none of the agents' places.
#[test]
fn a_client_that_left_is_no_agent() {
    let mut story = Story::new(ClockMode::Real);
    let name = story.name();
    let mut wlr = story.wlr();
    for _ in 0..MAX_CAPTURE_SESSIONS_PER_CLIENT {
        let frame = wlr.frame(&name, None);
        wlr.copy(frame, Format::Xrgb8888, WHOLE, false);
    }
    wlr.client.connection().flush().expect("sent");
    drop(wlr);
    let until = Instant::now() + PATIENCE;
    let mut waited = false;
    while !waited || story.compositor.pending_captures() > 0 {
        assert!(Instant::now() < until, "its frames were never read");
        story
            .compositor
            .dispatch(Some(Duration::ZERO))
            .expect("the compositor dispatches");
        if !waited && story.compositor.pending_captures() == MAX_CAPTURE_SESSIONS_PER_CLIENT {
            // Only here do all four belong to the client. After cancellation the same
            // count can mean four agents still waiting for their allocations.
            waited = true;
            let tickets = [(); 4].map(|()| story.capture().expect("an agent has its place"));
            assert!(story.capture().is_err());
            for ticket in tickets {
                story.compositor.cancel_capture(ticket);
            }
        }
    }
}

/// Destroying only the buffers ends both waits for damage, even on an idle output.
#[test]
fn a_destroyed_buffer_ends_the_wait_for_damage() {
    let mut story = Story::new(ClockMode::Manual);
    let name = story.name();
    let (mut wlr, mut ext) = (story.wlr(), story.ext());
    let session = ext.start_session(&name);
    let first = wlr.frame(&name, None);
    wlr.copy(first, Format::Xrgb8888, WHOLE, true);
    let initial = ext.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
    story.serve_wlr(&mut wlr);
    story.serve_ext(&mut ext);
    assert!(wlr.events(first).ready() && ext.frame(initial).ready);
    ext.destroy_frame(initial);
    let next = wlr.frame(&name, None);
    wlr.copy(next, Format::Xrgb8888, WHOLE, true);
    let another = ext.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
    story.serve_wlr(&mut wlr);
    story.serve_ext(&mut ext);
    assert_eq!(story.compositor.pending_captures(), 2);
    let drawn = story.compositor.counters().frames_drawn;
    wlr.destroy_buffer(next);
    ext.destroy_buffer(another);
    wlr.roundtrip(&mut story.compositor);
    ext.roundtrip(&mut story.compositor);
    assert!(wlr.events(next).failed);
    assert_eq!(
        ext.frame(another).failed,
        Some(FailureReason::BufferConstraints)
    );
    // The buffer can also disappear between attach_buffer and capture, before
    // Yuna has any pending request to withdraw.
    ext.destroy_frame(another);
    let late = ext.attach(session, Format::Xrgb8888, WHOLE, WHOLE.0 * 4, 0);
    ext.destroy_buffer(late);
    ext.request_capture(late);
    ext.roundtrip(&mut story.compositor);
    assert_eq!(
        ext.frame(late).failed,
        Some(FailureReason::BufferConstraints)
    );
    assert_eq!(story.compositor.counters().frames_drawn, drawn);
    story.assert_over();
}

/// A client destroys the buffer of a frame that it still waits for, its memory kept: nothing is
/// written there, and the frame fails. One into a dmabuf not given to the GPU yet, too.
#[test]
fn a_buffer_destroyed_before_its_frame_is_not_written() {
    let mut story = Story::new(ClockMode::Manual);
    let name = story.name();
    let mut wlr = story.wlr();
    story.compositor.hold_captures(true);
    let frame = wlr.frame(&name, None);
    wlr.copy(frame, Format::Xrgb8888, WHOLE, true);
    story.serve_wlr(&mut wlr);
    assert_eq!(story.compositor.captures_copied(), 1);
    wlr.destroy_buffer(frame);
    wlr.roundtrip(&mut story.compositor);
    assert!(wlr.events(frame).failed);
    story.compositor.hold_captures(false);
    story.serve_wlr(&mut wlr);
    assert_eq!(wlr.pixel(frame, 100, 100), [0; 4]);
    assert!(wlr.events(frame).failed, "{:?}", wlr.events(frame));

    if wlr.events(frame).dmabuf.is_some() {
        let into = wlr.frame(&name, None);
        copy_into_a_dmabuf(&mut wlr, into, false);
        wlr.destroy_buffer(into);
        story.serve_wlr(&mut wlr);
        assert_eq!(wlr.pixel(into, 100, 100), [0; 4]);
        assert!(wlr.events(into).failed, "{:?}", wlr.events(into));
    }
    story.assert_over();
}

/// The protocol leaves a frame alive once its session is destroyed: it counts for its client as the
/// session did.
#[test]
fn a_frame_whose_session_is_destroyed_counts_for_its_client() {
    let mut story = Story::new(ClockMode::Manual);
    let name = story.name();
    let mut ext = story.ext();
    story.compositor.hold_captures(true);
    let frames: Vec<usize> = (0..=MAX_CAPTURE_SESSIONS_PER_CLIENT)
        .map(|_| {
            let session = ext.start_session(&name);
            let frame = ext.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
            ext.destroy_session(session);
            story.serve_ext(&mut ext);
            frame
        })
        .collect();
    assert_eq!(
        story.compositor.captures_copied(),
        MAX_CAPTURE_SESSIONS_PER_CLIENT
    );
    story.compositor.hold_captures(false);
    story.serve_ext(&mut ext);
    for frame in frames {
        ext.destroy_frame(frame);
    }
    ext.roundtrip(&mut story.compositor);
    story.assert_over();
}

/// Abandoned copies and new frames on other live sessions count together.
#[test]
fn a_client_cannot_reuse_a_place_while_its_copy_runs() {
    let mut story = Story::new(ClockMode::Manual);
    let name = story.name();
    let mut ext = story.ext();
    let sessions = [(); MAX_CAPTURE_SESSIONS_PER_CLIENT].map(|()| ext.start_session(&name));
    story.compositor.hold_captures(true);
    let first = ext.capture(sessions[0], Format::Xrgb8888, WHOLE.0, WHOLE.1);
    story.serve_ext(&mut ext);
    ext.destroy_frame(first);
    let frames = sessions.map(|session| ext.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1));
    story.serve_ext(&mut ext);
    let last = frames[MAX_CAPTURE_SESSIONS_PER_CLIENT - 1];
    assert_eq!(ext.frame(last).failed, Some(FailureReason::Unknown));
    story.compositor.hold_captures(false);
    story.serve_ext(&mut ext);
    for frame in &frames[..frames.len() - 1] {
        assert!(ext.frame(*frame).ready);
    }
    story.assert_over();
}

/// Sessions already open when other clients reach the limit cannot start more copies.
#[test]
fn open_sessions_cannot_bypass_the_copy_limits() {
    let mut story = Story::new(ClockMode::Manual);
    let name = story.name();
    story.compositor.hold_captures(true);
    let mut clients: Vec<_> = (0..=yuna_core::MAX_CAPTURE_SESSIONS
        / MAX_CAPTURE_SESSIONS_PER_CLIENT)
        .map(|_| {
            let mut ext = story.ext();
            let session = ext.start_session(&name);
            story.serve_ext(&mut ext);
            assert!(!ext.session(session).stopped);
            (ext, session)
        })
        .collect();
    for (index, (ext, session)) in clients.iter_mut().enumerate() {
        for _ in 0..MAX_CAPTURE_SESSIONS_PER_CLIENT {
            let frame = ext.capture(*session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
            story.serve_ext(ext);
            ext.destroy_frame(frame);
            story.serve_ext(ext);
        }
        assert_eq!(
            story.compositor.captures_copied(),
            ((index + 1) * MAX_CAPTURE_SESSIONS_PER_CLIENT).min(yuna_core::MAX_CAPTURE_SESSIONS)
        );
    }
    story.compositor.hold_captures(false);
    let (ext, session) = clients.last_mut().expect("a waiting client");
    let frame = ext.capture(*session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
    story.serve_ext(ext);
    assert!(ext.frame(frame).ready);
    story.assert_over();
}

/// Frames destroyed while their memory is made count for their client until it is: one that asks and
/// destroys them again and again has no more made than one that waits.
#[test]
fn frames_destroyed_while_their_memory_is_made_are_bounded() {
    let mut story = Story::new(ClockMode::Real);
    let name = story.name();
    let mut wlr = story.wlr();
    for _ in 0..10 * MAX_CAPTURE_SESSIONS_PER_CLIENT {
        let frame = wlr.frame(&name, None);
        wlr.copy(frame, Format::Xrgb8888, WHOLE, false);
        wlr.destroy(frame);
    }
    wlr.client.connection().flush().expect("sent");
    let until = Instant::now() + PATIENCE;
    let mut most = 0;
    while most == 0 || story.compositor.pending_captures() > 0 {
        assert!(Instant::now() < until, "its frames were never read");
        story
            .compositor
            .dispatch(Some(Duration::ZERO))
            .expect("the compositor dispatches");
        most = most.max(story.compositor.pending_captures());
    }
    assert!(most <= MAX_CAPTURE_SESSIONS_PER_CLIENT, "{most} at once");
}

/// When a program that draws `after` an output at `mode` was at rest is shown, from its commit; if
/// `copied`, a client asked a copy of the picture at rest before.
fn shown_after_a_rest(mode: OutputMode, after: Duration, copied: bool) -> Duration {
    let mut story = Story::new(ClockMode::Manual);
    let output = story.output;
    let changed = story.compositor.configure_output(output, mode);
    changed.expect("the output changes its mode");
    story.settle();
    let name = story.name();
    let mut capture = story.wlr();
    let ask = |capture: &mut WlrCaptureClient, with_damage| {
        let frame = capture.frame(&name, None);
        capture.copy(frame, Format::Xrgb8888, WHOLE, with_damage);
        frame
    };
    let known = ask(&mut capture, true);
    story.serve_wlr(&mut capture);
    assert!(capture.events(known).ready());
    let rest = Duration::from_millis(1_003);
    story.compositor.advance(rest).expect("the clock moves");
    let mut next = ask(&mut capture, !copied);
    capture.roundtrip(&mut story.compositor);
    for by in [Duration::ZERO, after, Duration::ZERO] {
        story.compositor.advance(by).expect("the clock moves");
    }
    capture.roundtrip(&mut story.compositor);
    if capture.events(next).ready() {
        // The picture at rest, before the program drew.
        assert_eq!(capture.pixel(next, 100, 100), RED_IN_MEMORY);
        next = ask(&mut capture, true);
        capture.roundtrip(&mut story.compositor);
    } else {
        // 60 Hz is the slowest rate asked.
        assert!(!copied || after < Duration::from_millis(17), "{after:?}");
    }
    let committed = story.compositor.now();
    story.commit(BLUE);
    story.serve_wlr(&mut capture);
    assert_eq!(capture.pixel(next, 100, 100), BLUE_IN_MEMORY, "{after:?}");
    capture.events(next).presented.expect("a time") - committed
}

/// A program that draws after a client asked a copy of the picture that an output at rest shows is
/// shown when it would be without that copy, whenever it draws, at a fixed rate and a variable one.
#[test]
fn a_copy_of_an_output_at_rest_delays_no_frame() {
    let fast = OutputMode::new(WHOLE.0, WHOLE.1, 240.0, 1.0).expect("a mode");
    let variable = fast.with_vrr(48.0).expect("a range");
    for mode in [small_output(), variable] {
        for after in (0..36).step_by(3).map(Duration::from_millis) {
            let alone = shown_after_a_rest(mode, after, false);
            let with_a_copy = shown_after_a_rest(mode, after, true);
            assert_eq!(with_a_copy, alone, "{mode:?}, {after:?}");
        }
    }
}
