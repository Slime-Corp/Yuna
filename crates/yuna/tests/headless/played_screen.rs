//! What Yuna does when a screen does not do as it was asked, on screens that a test commands
//! (`yuna_headless::PlayedScreens`): a frame refused, busy or late, a plane taken, a mode refused, a
//! connector unplugged ([rules](../../../../docs/rules/outputs.md)).

use std::time::Duration;

use proptest::prelude::*;
use yuna_clock::ClockMode;
use yuna_core::{
    AGENT_SEAT, CaptureSize, CaptureTarget, Compositor, Config, Error, FrameOutcome, FrameRecord,
    HeldFrames, OutputMode, PageLimits,
};
use yuna_headless::{GIVES_UP_AFTER, PlayedScreens, Player};
use yuna_ipc::{Caller, Command, Done, OutputSettings, Refusal};
use yuna_motion::{Change, Motion};
use yuna_types::{Direction, OutputId, PixelRect, WindowId};

use crate::client::{Client, Feedback, Kind, State};
use crate::lock_client::Locker;
use crate::motion::{animations, full_hd, open_full_width_columns, operate_on_idle};
use crate::{
    BLUE, LEAD, OUTPUT, PERIOD, RED, advance_clock_to, advance_to, assert_rests, boundary,
    of_an_agents_seat, owner,
};

const RED_SHOWN: [u8; 4] = [255, 0, 0, 255];
const BLUE_SHOWN: [u8; 4] = [0, 0, 255, 255];
const OTHER: OutputId = OutputId(2);
const WINDOW: WindowId = WindowId(1);

/// An agent's seat with a red window on an output of 1920 × 1080 at 240 Hz, at rest.
struct Story {
    compositor: Compositor,
    player: Player,
    client: Client,
    window: usize,
    /// When the output was added: its refresh 0.
    start: Duration,
}

impl Story {
    fn new(clock: ClockMode) -> Story {
        let (screens, player) = PlayedScreens::new();
        let config = Config {
            clock,
            ..of_an_agents_seat()
        };
        let mut compositor =
            Compositor::on(Box::new(screens), config).expect("the compositor starts");
        let start = compositor.now();
        let output = compositor.add_output(full_hd());
        assert_eq!(output.expect("the seat's output"), OUTPUT);
        let mut client = Client::connect(&mut compositor);
        let window = client.open_window(&mut compositor);
        client.ack(window);
        let mut story = Story {
            compositor,
            player,
            client,
            window,
            start,
        };
        story.commit(RED);
        if clock == ClockMode::Manual {
            story.settle();
            assert_eq!(story.shown_on(OUTPUT), RED_SHOWN);
        }
        story
    }

    /// Commits the window filled with `colour`, asking for presentation feedback, and lets Yuna read
    /// it.
    fn commit(&mut self, colour: u32) {
        self.client.request_feedback(self.window);
        self.commit_silently(colour);
    }

    /// Commits the window filled with `colour`, not asking when it shows.
    fn commit_silently(&mut self, colour: u32) {
        self.client.attach(self.window, 1888, 1048, colour);
        self.client.commit(self.window);
        self.client.roundtrip(&mut self.compositor);
    }

    /// Lets a tenth of a second pass: far more than a sound screen takes to show what there is.
    fn settle(&mut self) {
        let end = self.compositor.now() + Duration::from_millis(100);
        advance_to(&mut self.compositor, &mut self.client, end);
        self.client.roundtrip(&mut self.compositor);
    }

    /// Moves the clock to the start of refresh `k` of an output at rest, and gives `k`.
    fn at_a_refresh(&mut self) -> u64 {
        let k = crate::first_boundary_at_or_after(self.start, self.compositor.now()) + 1;
        advance_clock_to(&mut self.compositor, boundary(self.start, k));
        k
    }

    /// The pixel in the middle of `output`: R, G, B, A.
    fn shown_on(&mut self, output: OutputId) -> [u8; 4] {
        let pixels = self
            .compositor
            .read_pixels(output, PixelRect::pixel(960, 540));
        pixels.expect("it holds a frame")[..4]
            .try_into()
            .expect("a pixel")
    }

    /// The feedback of the window's last commits, after the first.
    fn feedback(&self) -> &[Feedback] {
        &self.client.window(self.window).feedback[1..]
    }

    /// The output's frames, after its first ones at the story's start.
    fn frames_since(&self, after: u64) -> Vec<FrameRecord> {
        let limits = PageLimits {
            frames: 100,
            records: 100,
        };
        let page = self.compositor.frames(OUTPUT, after, limits);
        page.expect("the output's frames").frames
    }

    fn last_frame(&self) -> u64 {
        self.frames_since(0).last().map_or(0, |frame| frame.number)
    }

    fn outcomes_since(&self, after: u64) -> Vec<FrameOutcome> {
        let frames = self.frames_since(after);
        frames.iter().map(|frame| frame.outcome).collect()
    }

    fn drawn(&self) -> u64 {
        self.compositor.counters().frames_drawn
    }

    /// Where the layout places the story's window, on which output.
    fn placed_on(&self, output: OutputId) -> bool {
        let placed = self.compositor.layout().arrange(output);
        placed.is_ok_and(|placed| placed.iter().any(|place| place.window == WINDOW))
    }

    /// Focuses the window, which shows its workspace: one that came from an output gone is hidden behind
    /// the other output's own.
    fn show_the_window(&mut self) {
        let focused = self
            .compositor
            .command(Caller::on_seat(AGENT_SEAT), Command::FocusWindow(WINDOW));
        assert_eq!(focused, Ok(Done::Applied));
        self.settle();
    }

    /// One round of the loop, which hears what woke it.
    fn round(&mut self) {
        self.compositor
            .dispatch(Some(Duration::ZERO))
            .expect("the compositor dispatches");
    }
}

/// A feedback told presented at refresh `k` of an output at 240 Hz from `start`.
fn presented_at(start: Duration, k: u64) -> Feedback {
    Feedback::Presented {
        time: boundary(start, k),
        refresh: PERIOD,
        seq: k,
        flags: Kind::Vsync,
    }
}

/// A frame its screen refuses is not presented; it is drawn again, whole, a second later, though
/// nothing changed and its client drew nothing.
#[test]
fn a_frame_refused_is_drawn_again_a_second_later() {
    let mut story = Story::new(ClockMode::Manual);
    let (before, taken) = (story.last_frame(), story.player.shown(OUTPUT).len());
    story.player.refuse(OUTPUT, 1);
    story.commit(BLUE);
    story.settle();
    assert_eq!(story.feedback(), [Feedback::Discarded]);
    assert_eq!(story.outcomes_since(before), [FrameOutcome::Failed]);
    assert_eq!(story.player.shown(OUTPUT).len(), taken);

    let later = story.compositor.now() + Duration::from_secs(1);
    advance_to(&mut story.compositor, &mut story.client, later);
    story.settle();
    assert_eq!(
        story.outcomes_since(before),
        [FrameOutcome::Failed, FrameOutcome::Drawn]
    );
    assert_eq!(story.player.shown(OUTPUT).len(), taken + 1);
    assert_eq!(story.shown_on(OUTPUT), BLUE_SHOWN);
    assert_rests(&mut story.compositor);
}

/// A frame that its screen takes and never shows has failed once the screen says so: its client is told that it did not
/// show, its record follows, and the output is drawn again, whole, a second later.
#[test]
fn a_frame_that_never_shows_is_drawn_again() {
    let mut story = Story::new(ClockMode::Manual);
    let before = story.last_frame();
    story.player.lose(OUTPUT, 1);
    story.commit(BLUE);
    story.settle();
    assert_eq!(story.feedback(), [], "its screen may show it still");
    let later = story.compositor.now() + GIVES_UP_AFTER;
    advance_to(&mut story.compositor, &mut story.client, later);
    story.client.roundtrip(&mut story.compositor);
    assert_eq!(story.feedback(), [Feedback::Discarded]);
    let failed = &story.frames_since(before)[0];
    assert_eq!(
        (failed.outcome, failed.presented),
        (FrameOutcome::Failed, None)
    );

    let later = story.compositor.now() + Duration::from_secs(1);
    advance_to(&mut story.compositor, &mut story.client, later);
    story.settle();
    assert_eq!(
        story.outcomes_since(before),
        [FrameOutcome::Failed, FrameOutcome::Drawn]
    );
    assert_eq!(story.shown_on(OUTPUT), BLUE_SHOWN);
    assert_rests(&mut story.compositor);
}

/// A screen that takes every frame and shows none has its output drawn ten times more, then rests, though nobody asks
/// when those showed; the next change is drawn.
#[test]
fn a_screen_that_never_shows_is_tried_ten_times_then_rests() {
    let mut story = Story::new(ClockMode::Manual);
    let before = story.last_frame();
    story.player.lose(OUTPUT, u32::MAX);
    story.commit(BLUE);
    let later = story.compositor.now() + Duration::from_secs(60);
    advance_to(&mut story.compositor, &mut story.client, later);
    assert_eq!(story.outcomes_since(before), [FrameOutcome::Failed; 11]);
    assert_rests(&mut story.compositor);

    story.player.lose(OUTPUT, 0);
    story.commit(RED);
    story.settle();
    assert_eq!(
        story.outcomes_since(before).last(),
        Some(&FrameOutcome::Drawn)
    );
    assert_eq!(story.shown_on(OUTPUT), RED_SHOWN);
    assert_rests(&mut story.compositor);

    // One that showed has the tries counted from the start.
    let before = story.last_frame();
    story.player.lose(OUTPUT, u32::MAX);
    story.commit(BLUE);
    let later = story.compositor.now() + Duration::from_secs(60);
    advance_to(&mut story.compositor, &mut story.client, later);
    assert_eq!(story.outcomes_since(before), [FrameOutcome::Failed; 11]);
}

/// While another program has the display, a frame is lost and nothing is tried again: Yuna rests. Once it is back, the
/// output is drawn whole at once, though nothing changed since.
#[test]
fn a_display_taken_back_is_no_failure() {
    let mut story = Story::new(ClockMode::Manual);
    let before = story.last_frame();
    // One that failed just before waits to be drawn again: it is not either.
    story.player.refuse(OUTPUT, 1);
    story.commit(BLUE);
    story.settle();
    story.player.take_back(OUTPUT, true);
    story.commit(RED);
    story.settle();
    assert_eq!(story.feedback(), [Feedback::Discarded, Feedback::Discarded]);
    let lost = [FrameOutcome::Failed, FrameOutcome::Failed];
    assert_eq!(story.outcomes_since(before), lost);
    assert_rests(&mut story.compositor);

    let taken = story.player.shown(OUTPUT).len();
    story.player.take_back(OUTPUT, false);
    story.round();
    story.settle();
    assert_eq!(story.player.shown(OUTPUT).len(), taken + 1);
    assert_eq!(
        story.outcomes_since(before)[2..],
        [FrameOutcome::Drawn],
        "drawn once"
    );
    // Nor does it matter that no frame was given meanwhile.
    story.player.take_back(OUTPUT, true);
    story.player.take_back(OUTPUT, false);
    story.round();
    story.settle();
    assert_eq!(story.player.shown(OUTPUT).len(), taken + 2);
    assert_eq!(story.shown_on(OUTPUT), RED_SHOWN);
    assert_rests(&mut story.compositor);
}

/// A frame that a screen refuses was drawn all the same: its record says when, and a capture that waited
/// for it says who refused it.
#[test]
fn a_frame_refused_was_drawn() {
    let mut story = Story::new(ClockMode::Manual);
    let before = story.last_frame();
    story.player.refuse(OUTPUT, 1);
    story.compositor.hold_frames(HeldFrames::InFlight);
    story.commit(BLUE);
    let ticket = story
        .compositor
        .capture(
            CaptureTarget::Output {
                output: Some(OUTPUT),
                region: None,
            },
            CaptureSize::Physical,
            None,
        )
        .expect("a capture");
    let drawn = story.compositor.now();
    story.compositor.hold_frames(HeldFrames::Free);
    story.settle();
    let frames = story.frames_since(before);
    assert_eq!(
        (frames.len(), frames[0].outcome, frames[0].drawn),
        (1, FrameOutcome::Failed, Some(drawn))
    );
    let failed = story.compositor.take_captures();
    let (answered, result) = &failed[0];
    assert_eq!((failed.len(), *answered), (1, ticket));
    let told = result.as_ref().expect_err("its frame did not show");
    assert!(told.contains("its screen refused its frame"), "{told}");
}

/// An output removed while its failed frame waits to be drawn again leaves nothing waiting.
#[test]
fn an_output_that_failed_goes_with_its_next_try() {
    let mut story = Story::new(ClockMode::Manual);
    story.player.take_plane(OUTPUT, true);
    story.commit(BLUE);
    story.settle();
    assert!(
        story.compositor.next_deadline().is_some(),
        "it is tried again"
    );
    story.player.unplug(OUTPUT);
    story.round();
    // The window left is hidden: called back once, then nothing.
    story.settle();
    assert_rests(&mut story.compositor);
}

/// What a screen does with the unchanged image it is given while a motion runs under VRR.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Unchanged {
    Refused,
    Busy,
    Late,
}

/// Under VRR, a refresh of a motion that finds nothing to draw gives the screen its image again. What the
/// screen does with it is told as for any frame: refused, nobody is told that it showed, and the output
/// is drawn again; busy or late, it showed when the screen says.
#[test]
fn an_image_shown_again_is_a_frame_like_any() {
    for does in [Unchanged::Refused, Unchanged::Busy, Unchanged::Late] {
        let (screens, player) = PlayedScreens::new();
        let config = Config {
            outputs: vec![full_hd().with_vrr(48.0).expect("a range")],
            clock: ClockMode::Manual,
            listen: false,
            animations: animations(),
            ..crate::checked()
        };
        let mut compositor = Compositor::on(Box::new(screens), config).expect("it starts");
        let mut client = Client::connect(&mut compositor);
        let start = compositor.now();
        let windows = open_full_width_columns(&mut compositor, &mut client, &[RED, BLUE, RED]);
        let mut reference = Motion::new(animations());
        reference.update(compositor.layout(), compositor.now(), Change::Instant);
        let scroll = |compositor: &mut Compositor| {
            let left = compositor.command(owner(), Command::Focus(Direction::Left));
            left.expect("left");
        };
        operate_on_idle(&mut compositor, &mut client, &mut reference, start, scroll);
        // To the first refresh that draws what shows already.
        let due = loop {
            let due = compositor.next_deadline().expect("the motion runs");
            let next = reference.frame(OUTPUT, due + LEAD).windows;
            if compositor.counters().frames_drawn > 0 && compositor.drawn(OUTPUT) == next.as_slice()
            {
                break due;
            }
            advance_to(&mut compositor, &mut client, due);
        };
        let told = client.window(windows[1]).feedback.len();
        client.request_feedback(windows[1]);
        client.commit(windows[1]);
        client.roundtrip(&mut compositor);
        match does {
            Unchanged::Refused => player.refuse(OUTPUT, 1),
            Unchanged::Busy => player.be_busy(OUTPUT, 1),
            Unchanged::Late => player.be_late(OUTPUT, 1),
        }
        let drawn = compositor.counters().frames_drawn;
        advance_to(&mut compositor, &mut client, due);
        assert_eq!(compositor.counters().frames_drawn, drawn, "nothing to draw");
        let calm = due + Duration::from_secs(3);
        advance_to(&mut compositor, &mut client, calm);
        client.roundtrip(&mut compositor);
        let told = &client.window(windows[1]).feedback[told..];
        if does == Unchanged::Refused {
            assert_eq!(told, [Feedback::Discarded]);
            assert!(compositor.counters().frames_drawn > drawn, "drawn again");
        } else {
            let [Feedback::Presented { seq, time, .. }] = *told else {
                panic!("{does:?}: {told:?}");
            };
            let shown = player.shown(OUTPUT);
            assert!(
                shown.iter().any(|(_, at)| (at.seq, at.at) == (seq, time)),
                "{does:?}: told {seq} at {time:?}, shown {shown:?}"
            );
        }
        assert_rests(&mut compositor);
    }
}

/// While something else has its plane, an output is drawn ten times more, a second apart, then rests;
/// once it has its plane back, the next change is drawn.
#[test]
fn an_output_whose_plane_is_taken_is_tried_ten_times_then_rests() {
    let mut story = Story::new(ClockMode::Manual);
    let before = story.last_frame();
    story.player.take_plane(OUTPUT, true);
    story.commit(BLUE);
    let later = story.compositor.now() + Duration::from_secs(20);
    advance_to(&mut story.compositor, &mut story.client, later);
    assert_eq!(story.outcomes_since(before), [FrameOutcome::Failed; 11]);
    assert_rests(&mut story.compositor);

    story.player.take_plane(OUTPUT, false);
    story.commit(BLUE);
    story.settle();
    let outcomes = story.outcomes_since(before);
    assert_eq!(outcomes.last(), Some(&FrameOutcome::Drawn));
    assert!(matches!(
        story.feedback(),
        [Feedback::Discarded, Feedback::Presented { .. }]
    ));
    assert_eq!(story.shown_on(OUTPUT), BLUE_SHOWN);
    assert_rests(&mut story.compositor);
}

/// A screen busy twice is given the same frame at each refresh, and shows it at the second. Nothing is
/// drawn over it meanwhile: what comes waits for its turn.
#[test]
fn a_frame_a_busy_screen_did_not_take_is_given_again() {
    let mut story = Story::new(ClockMode::Manual);
    let start = story.start;
    let k = story.at_a_refresh();
    let (before, drawn) = (story.last_frame(), story.drawn());
    story.player.be_busy(OUTPUT, 2);
    // The output is idle: drawn at once, for this very refresh.
    story.commit(BLUE);
    advance_to(
        &mut story.compositor,
        &mut story.client,
        boundary(start, k) + LEAD,
    );
    assert_eq!(story.drawn(), drawn + 1);
    assert!(
        story.frames_since(before).is_empty(),
        "its refresh goes on until the screen takes it"
    );
    story.commit(RED);
    advance_to(
        &mut story.compositor,
        &mut story.client,
        boundary(start, k + 2) - Duration::from_nanos(1),
    );
    assert_eq!(story.drawn(), drawn + 1, "its image is the frame's");
    assert!(story.feedback().is_empty());

    story.settle();
    assert_eq!(
        story.feedback(),
        [presented_at(start, k + 2), presented_at(start, k + 3)]
    );
    let frames = story.frames_since(before);
    assert_eq!(
        story.outcomes_since(before),
        [FrameOutcome::Drawn, FrameOutcome::Drawn]
    );
    assert!(frames[0].is_late());
    assert_eq!(frames[0].drawn, Some(boundary(start, k)));
    assert_eq!(story.shown_on(OUTPUT), RED_SHOWN);
    assert_rests(&mut story.compositor);
}

/// A frame of the session that waits for a busy screen as the session locks is never given to it: its
/// client is told that it did not show, and the next frame is the lock's. Nor is a frame of the lock
/// that waits as the session is unlocked.
#[test]
fn a_frame_a_busy_screen_did_not_take_before_the_lock_never_shows() {
    let mut story = Story::new(ClockMode::Manual);
    let mut locker = Locker::connect(&mut story.compositor);
    story.settle();
    story.at_a_refresh();
    let (before, drawn) = (story.last_frame(), story.drawn());
    story.player.be_busy(OUTPUT, 10);
    story.commit(BLUE);
    story.round();
    assert_eq!(story.drawn(), drawn + 1, "it waits for its screen");
    let lock = locker.lock();
    locker.roundtrip(&mut story.compositor);
    story.settle();
    locker.roundtrip(&mut story.compositor);
    assert!(locker.is_told(lock));
    assert_eq!(story.feedback(), [Feedback::Discarded]);
    assert_eq!(
        story.outcomes_since(before),
        [FrameOutcome::Failed, FrameOutcome::Drawn]
    );
    assert_eq!(story.shown_on(OUTPUT), [0, 0, 0, 255]);
    assert_rests(&mut story.compositor);

    let surface = locker.add_surface(lock, "HEADLESS-1");
    locker.roundtrip(&mut story.compositor);
    let (before, drawn) = (story.last_frame(), story.drawn());
    story.player.be_busy(OUTPUT, 10);
    locker.show(surface, RED);
    locker.roundtrip(&mut story.compositor);
    story.round();
    assert_eq!(story.drawn(), drawn + 1, "it waits for its screen");
    locker.unlock(lock);
    locker.roundtrip(&mut story.compositor);
    story.settle();
    locker.roundtrip(&mut story.compositor);
    assert_eq!(locker.surface(surface).shown, [false]);
    assert_eq!(
        story.outcomes_since(before),
        [FrameOutcome::Failed, FrameOutcome::Drawn]
    );
    assert_eq!(story.shown_on(OUTPUT), BLUE_SHOWN);
    assert_rests(&mut story.compositor);
}

/// A screen that stays busy for a second has refused the frame: it is drawn again as any that failed.
#[test]
fn a_screen_busy_for_a_second_has_refused_the_frame() {
    let mut story = Story::new(ClockMode::Manual);
    let before = story.last_frame();
    story.player.be_busy(OUTPUT, u32::MAX);
    story.commit(BLUE);
    let soon = story.compositor.now() + Duration::from_millis(990);
    advance_to(&mut story.compositor, &mut story.client, soon);
    assert!(story.feedback().is_empty());
    story.settle();
    assert_eq!(story.feedback(), [Feedback::Discarded]);
    assert_eq!(story.outcomes_since(before), [FrameOutcome::Failed]);

    story.player.be_busy(OUTPUT, 0);
    let later = story.compositor.now() + Duration::from_secs(1);
    advance_to(&mut story.compositor, &mut story.client, later);
    story.settle();
    assert_eq!(story.shown_on(OUTPUT), BLUE_SHOWN);
    assert_rests(&mut story.compositor);
}

/// A frame shown a refresh after the one promised is told at the refresh it showed at, to its client
/// and in the record of frames.
#[test]
fn a_frame_shown_late_is_told_when_it_showed() {
    let mut story = Story::new(ClockMode::Manual);
    let start = story.start;
    let k = story.at_a_refresh();
    let before = story.last_frame();
    story.player.be_late(OUTPUT, 1);
    story.commit(BLUE);
    advance_to(
        &mut story.compositor,
        &mut story.client,
        boundary(start, k + 1) - Duration::from_nanos(1),
    );
    assert!(story.feedback().is_empty());
    story.settle();
    assert_eq!(story.feedback(), [presented_at(start, k + 1)]);
    let frames = story.frames_since(before);
    let presented = frames[0].presented.expect("it showed");
    assert_eq!((frames.len(), presented.seq), (1, k + 1));
    assert!(frames[0].is_late());
    assert_rests(&mut story.compositor);
}

/// A screen that tells sooner than it said it might, as one whose kernel wakes Yuna, leaves nothing to wake for.
#[test]
fn a_screen_that_tells_before_it_said_is_heard_once() {
    let mut story = Story::new(ClockMode::Manual);
    let start = story.start;
    let k = story.at_a_refresh();
    story.player.say_late_when_it_tells(OUTPUT, true);
    story.commit(BLUE);
    advance_to(
        &mut story.compositor,
        &mut story.client,
        boundary(start, k + 1),
    );
    assert_eq!(story.feedback(), []);
    story.player.wake();
    story.round();
    story.client.roundtrip(&mut story.compositor);
    assert_eq!(story.feedback(), [presented_at(start, k)]);
    assert_rests(&mut story.compositor);
}

/// An output unplugged goes as one removed: its window is shown on the seat's other output, and the
/// feedback of a frame it had not shown yet says so.
#[test]
fn an_output_unplugged_gives_its_windows_to_the_other() {
    let mut story = Story::new(ClockMode::Manual);
    let other = story.compositor.add_output(full_hd());
    assert_eq!(other.expect("another output"), OTHER);
    story.settle();
    assert!(story.placed_on(OUTPUT));

    story.at_a_refresh();
    story.player.be_late(OUTPUT, 1);
    story.commit(BLUE);
    assert_eq!(story.feedback(), [], "its frame waits for its refresh");
    story.player.unplug(OUTPUT);
    story.round();
    assert_eq!(story.compositor.outputs(), [OTHER]);
    story.show_the_window();
    assert_eq!(story.feedback(), [Feedback::Discarded]);
    assert!(story.placed_on(OTHER));
    assert_eq!(story.shown_on(OTHER), BLUE_SHOWN);
    assert_rests(&mut story.compositor);
}

/// The seat's last output unplugged leaves it without any, its windows hidden, its pointer nowhere;
/// they show on the next one plugged in, with their picture.
#[test]
fn the_last_output_unplugged_leaves_its_windows_for_the_next() {
    let mut story = Story::new(ClockMode::Manual);
    story
        .compositor
        .pointer_move(None, 960.0, 540.0)
        .expect("a place on the output");
    story.player.unplug(OUTPUT);
    story.round();
    assert!(story.compositor.outputs().is_empty());
    story.settle();
    assert_eq!(story.compositor.windows()[0].output, None);
    let nowhere = story.compositor.pointer_move(None, 1.0, 1.0);
    assert!(nowhere.is_err(), "no output to move on");
    // Nothing waits for an output that may never come.
    assert!(!story.compositor.arrangement_pending());
    assert_eq!(story.compositor.pointer().window, None);
    assert_eq!(story.compositor.keyboard_window(), None);
    let told = story.client.window(story.window).configures.last();
    assert!(
        told.expect("a configure")
            .states
            .contains(&State::Suspended)
    );
    let (window, size) = (CaptureTarget::Window(WINDOW), CaptureSize::Physical);
    let capture = story.compositor.capture(window, size, None);
    assert!(matches!(capture, Err(Error::Refused(_))), "{capture:?}");
    assert_rests(&mut story.compositor);

    let next = story.compositor.add_output(full_hd());
    assert_eq!(next.expect("the next output"), OTHER, "no id comes back");
    story.settle();
    assert!(story.placed_on(OTHER));
    assert_eq!(story.shown_on(OTHER), RED_SHOWN);
    story
        .compositor
        .pointer_move(None, 960.0, 540.0)
        .expect("a place on the next output");
    story.settle();
    assert_rests(&mut story.compositor);
}

/// A connector unplugged wakes a Yuna at rest, which no deadline would.
#[test]
fn an_output_unplugged_wakes_yuna_at_rest() {
    let mut story = Story::new(ClockMode::Real);
    let patience = std::time::Instant::now() + Duration::from_secs(60);
    while story.feedback_of_the_first().is_empty() {
        assert!(std::time::Instant::now() < patience, "the frame shows");
        story
            .compositor
            .dispatch(Some(Duration::from_millis(10)))
            .expect("the compositor dispatches");
        story.client.roundtrip(&mut story.compositor);
    }
    story.player.unplug(OUTPUT);
    story
        .compositor
        .dispatch(Some(Duration::from_secs(60)))
        .expect("the compositor dispatches");
    assert!(std::time::Instant::now() < patience, "it did not sleep");
    assert!(story.compositor.outputs().is_empty());
}

impl Story {
    fn feedback_of_the_first(&self) -> &[Feedback] {
        &self.client.window(self.window).feedback
    }
}

/// A mode the monitor does not have is refused, with nothing changed and no id spent.
#[test]
fn a_mode_the_screen_refuses_changes_nothing() {
    let mut story = Story::new(ClockMode::Manual);
    let before = story.compositor.output_descriptions();
    story.player.refuse_modes(true);
    let faster = OutputMode::new(1920, 1080, 144.0, 1.0).expect("a mode");
    for refused in [
        story.compositor.configure_output(OUTPUT, faster),
        story.compositor.add_output(faster).map(|_| ()),
    ] {
        let error = refused.expect_err("the monitor has no such mode");
        assert!(matches!(error, Error::InvalidOutput(_)), "{error:?}");
        assert_eq!(
            error.to_string(),
            "invalid output: its screen refuses it: the monitor has no such mode"
        );
    }
    let mut settings = OutputSettings::default();
    settings.rate = Some(144.0);
    let asked = Command::ConfigureOutput {
        output: OUTPUT,
        settings,
    };
    let refusal = story
        .compositor
        .command(Caller::on_seat(AGENT_SEAT), asked)
        .expect_err("the monitor has no such mode");
    assert_eq!(
        refusal,
        Refusal::OutputRefusedByScreen("the monitor has no such mode".to_owned())
    );
    assert_eq!(story.compositor.output_descriptions(), before);
    assert_rests(&mut story.compositor);

    story.player.refuse_modes(false);
    let added = story.compositor.command(
        Caller::on_seat(AGENT_SEAT),
        Command::AddOutput(OutputSettings::default()),
    );
    assert_eq!(added, Ok(Done::OutputAdded(OTHER)));
}

/// A connector unplugged as the other output changes mode, a frame of each waiting for its refresh:
/// one output is left, at its new mode, with the window.
#[test]
fn an_output_unplugged_while_the_other_changes_mode() {
    let mut story = Story::new(ClockMode::Manual);
    let other = story.compositor.add_output(full_hd());
    assert_eq!(other.expect("another output"), OTHER);
    story.settle();
    story.player.be_busy(OUTPUT, u32::MAX);
    story.commit(BLUE);
    let larger = OutputMode::new(2560, 1440, 144.0, 1.0).expect("a mode");
    story
        .compositor
        .configure_output(OTHER, larger)
        .expect("the monitor has it");
    story.player.unplug(OUTPUT);
    story.round();
    story.show_the_window();
    let left = story.compositor.output_descriptions();
    assert_eq!(left.len(), 1);
    assert_eq!((left[0].id, left[0].mode), (OTHER, larger));
    assert_eq!(story.feedback(), [Feedback::Discarded]);
    assert!(story.placed_on(OTHER));
    assert_eq!(story.shown_on(OTHER), BLUE_SHOWN);
    assert_rests(&mut story.compositor);
}

/// A frame shown late takes the refresh that the next one aimed at: each is told one of its own, whether
/// or not the rate changes between them, or Yuna asked when the first showed.
#[test]
fn two_frames_never_show_at_one_refresh() {
    for (asked, retimed) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut story = Story::new(ClockMode::Manual);
        let start = story.start;
        let k = story.at_a_refresh();
        story.player.be_late(OUTPUT, 1);
        if asked {
            story.commit(BLUE);
        } else {
            story.commit_silently(BLUE);
        }
        let soon = boundary(start, k) + Duration::from_micros(1);
        advance_to(&mut story.compositor, &mut story.client, soon);
        story.commit(RED);
        if retimed {
            let soon = boundary(start, k + 1) - Duration::from_micros(1);
            advance_to(&mut story.compositor, &mut story.client, soon);
            let slower = OutputMode::new(1920, 1080, 144.0, 1.0).expect("a mode");
            let configured = story.compositor.configure_output(OUTPUT, slower);
            configured.expect("the monitor has it");
        }
        story.settle();
        let shown = story.player.shown(OUTPUT);
        let [.., (_, first), (_, second)] = shown[..] else {
            panic!("two frames: {shown:?}");
        };
        let story_is = format!("asked {asked}, retimed {retimed}: {shown:?}");
        assert!(second.seq > first.seq && second.at > first.at, "{story_is}");
        let told = story.feedback().last();
        let Some(&Feedback::Presented { time, seq, .. }) = told else {
            panic!("{story_is}, told {told:?}");
        };
        assert_eq!((seq, time), (second.seq, second.at), "{story_is}");
        assert_rests(&mut story.compositor);
    }
}

/// A frame keeps the refresh it aims at through any number of changes of rate, a slow one among them.
#[test]
fn a_frame_keeps_its_refresh_through_changes_of_rate() {
    let mut story = Story::new(ClockMode::Manual);
    let start = story.start;
    let k = story.at_a_refresh();
    let before = story.last_frame();
    story.compositor.hold_frames(HeldFrames::InFlight);
    story.commit(BLUE);
    for rate in [1.0, 144.0, 1.0, 240.0] {
        let mode = OutputMode::new(1920, 1080, rate, 1.0).expect("a mode");
        let configured = story.compositor.configure_output(OUTPUT, mode);
        configured.expect("the monitor has it");
    }
    story.compositor.hold_frames(HeldFrames::Free);
    story.settle();
    let presented = story.frames_since(before)[0].presented.expect("it showed");
    assert_eq!((presented.seq, presented.at), (k, boundary(start, k)));
    assert_rests(&mut story.compositor);
}

/// A window's capture asked just before its last output goes fails, instead of waiting for an arrangement
/// on none.
#[test]
fn a_capture_that_waits_for_its_window_goes_with_the_last_output() {
    let mut story = Story::new(ClockMode::Manual);
    let floated = Command::SetFloating {
        window: Some(WINDOW),
        on: true,
    };
    let floated = story
        .compositor
        .command(Caller::on_seat(AGENT_SEAT), floated);
    assert_eq!(floated, Ok(Done::Applied));
    assert!(story.compositor.arrangement_pending());
    let (window, size) = (CaptureTarget::Window(WINDOW), CaptureSize::Physical);
    let ticket = story
        .compositor
        .capture(window, size, None)
        .expect("it waits for the arrangement");
    story.player.unplug(OUTPUT);
    story.round();
    let answered = story.compositor.take_captures();
    let [(answer, Err(why))] = &answered[..] else {
        panic!("one failure: {answered:?}");
    };
    assert_eq!((*answer, &**why), (ticket, "no output is left to show it"));
    story.settle();
    assert_rests(&mut story.compositor);
}

/// A busy screen is given its frame again once a refresh, not once a vertical blank, under VRR too.
#[test]
fn a_busy_vrr_screen_is_asked_once_a_refresh() {
    let mut story = Story::new(ClockMode::Manual);
    let vrr = full_hd().with_vrr(48.0).expect("a range");
    let configured = story.compositor.configure_output(OUTPUT, vrr);
    configured.expect("the monitor has it");
    story.settle();
    let taken = story.player.shown(OUTPUT).len();
    story.player.be_busy(OUTPUT, 100);
    let began = story.compositor.now();
    story.commit(BLUE);
    while story.player.shown(OUTPUT).len() == taken {
        let at = story.compositor.next_deadline().expect("it is asked again");
        advance_clock_to(&mut story.compositor, at);
    }
    let lasted = story.compositor.now() - began;
    assert!(lasted >= PERIOD * 99, "{lasted:?}");
    story.settle();
    assert_rests(&mut story.compositor);
}

/// The GPU lost while a frame it drew waits for a busy screen: that frame fails with the others, and the
/// output is drawn again.
#[test]
fn a_frame_that_waits_for_its_screen_goes_with_the_gpu() {
    let mut story = Story::new(ClockMode::Manual);
    let other = story.compositor.add_output(full_hd());
    assert_eq!(other.expect("another output"), OTHER);
    story.settle();
    let before = story.last_frame();
    story.player.be_busy(OUTPUT, u32::MAX);
    story.commit(BLUE);
    assert!(
        story.frames_since(before).is_empty(),
        "its frame waits for the screen"
    );
    story.compositor.lose_gpu();
    // Yuna learns the loss from the first call that fails: here, for the other output's new image.
    let smaller = OutputMode::new(1280, 720, 240.0, 1.0).expect("a mode");
    let refused = story.compositor.configure_output(OTHER, smaller);
    assert!(matches!(refused, Err(Error::Renderer(_))), "{refused:?}");
    story.round();
    story.player.be_busy(OUTPUT, 0);
    story.settle();
    assert_eq!(story.feedback(), [Feedback::Discarded]);
    assert_eq!(
        story.outcomes_since(before),
        [FrameOutcome::Failed, FrameOutcome::Drawn]
    );
    assert_eq!(story.shown_on(OUTPUT), BLUE_SHOWN);
    assert_rests(&mut story.compositor);
}

/// What happens to an output in a random story.
#[derive(Debug, Clone)]
enum Step {
    Commit {
        blue: bool,
    },
    Busy(u32),
    Late(u32),
    Lost(u32),
    Refuse,
    PlaneTaken(bool),
    DisplayTaken(bool),
    Mode {
        rate: f64,
        small: bool,
        vrr: bool,
    },
    /// Unplugged, and another plugged in.
    Replug,
    LoseGpu,
    Wait(Duration),
}

fn step() -> impl Strategy<Value = Step> {
    let rates = prop::sample::select(vec![59.94, 60.0, 144.0, 240.0]);
    prop_oneof![
        5 => any::<bool>().prop_map(|blue| Step::Commit { blue }),
        1 => (1..5u32).prop_map(Step::Busy),
        1 => (1..3u32).prop_map(Step::Late),
        1 => (1..3u32).prop_map(Step::Lost),
        1 => Just(Step::Refuse),
        1 => any::<bool>().prop_map(Step::PlaneTaken),
        1 => any::<bool>().prop_map(Step::DisplayTaken),
        2 => (rates, any::<bool>(), any::<bool>())
            .prop_map(|(rate, small, vrr)| Step::Mode { rate, small, vrr }),
        1 => Just(Step::Replug),
        1 => Just(Step::LoseGpu),
        6 => (0..12_000u64).prop_map(|micros| Step::Wait(Duration::from_micros(micros))),
    ]
}

/// Whatever its screens do, and whenever, Yuna tells each commit's fate once, never two of an output at
/// one refresh nor a later one before; once they are sound again, the last picture shows and all rests.
fn whatever_the_screens_do(steps: &[Step]) {
    let mut story = Story::new(ClockMode::Manual);
    let mut output = OUTPUT;
    // The first is the story's own.
    let (mut commits, mut told_before) = (1, 0);
    let mut blue_last = false;
    for step in steps {
        match *step {
            Step::Commit { blue } => {
                story.commit(if blue { BLUE } else { RED });
                commits += 1;
                blue_last = blue;
            }
            Step::Busy(times) => story.player.be_busy(output, times),
            Step::Late(frames) => story.player.be_late(output, frames),
            Step::Lost(frames) => story.player.lose(output, frames),
            Step::Refuse => story.player.refuse(output, 1),
            Step::PlaneTaken(taken) => story.player.take_plane(output, taken),
            Step::DisplayTaken(taken) => {
                story.player.take_back(output, taken);
                story.round();
            }
            Step::Mode { rate, small, vrr } => {
                let (width, height) = if small { (1280, 720) } else { (1920, 1080) };
                let mode = OutputMode::new(width, height, rate, 1.0).expect("a mode");
                let ranged = mode.with_vrr(rate / 5.0).expect("a range");
                // A lost GPU refuses it.
                let _ = story
                    .compositor
                    .configure_output(output, if vrr { ranged } else { mode });
            }
            Step::Replug => {
                story.player.unplug(output);
                story.round();
                assert!(story.compositor.outputs().is_empty());
                // A lost GPU is back within a second.
                let back = story.compositor.now() + Duration::from_secs(2);
                advance_to(&mut story.compositor, &mut story.client, back);
                told_before = story.client.window(story.window).feedback.len();
                output = story
                    .compositor
                    .add_output(full_hd())
                    .expect("another output");
            }
            Step::LoseGpu => story.compositor.lose_gpu(),
            Step::Wait(time) => {
                let until = story.compositor.now() + time;
                advance_to(&mut story.compositor, &mut story.client, until);
            }
        }
    }
    story.player.be_busy(output, 0);
    story.player.be_late(output, 0);
    story.player.refuse(output, 0);
    story.player.lose(output, 0);
    story.player.take_plane(output, false);
    story.player.take_back(output, false);
    story.round();
    // An output that failed ten times waits for its next change.
    story.commit(if blue_last { BLUE } else { RED });
    commits += 1;
    let calm = story.compositor.now() + Duration::from_secs(15);
    advance_to(&mut story.compositor, &mut story.client, calm);
    story.settle();

    let told = &story.client.window(story.window).feedback;
    assert_eq!(told.len(), commits, "each commit is told once: {told:?}");
    let shown = told[told_before..].iter().filter_map(|told| match told {
        Feedback::Presented { seq, time, .. } => Some((*seq, *time)),
        Feedback::Discarded => None,
    });
    let shown: Vec<(u64, Duration)> = shown.collect();
    for pair in shown.windows(2) {
        assert!(pair[1].0 > pair[0].0 && pair[1].1 > pair[0].1, "{shown:?}");
    }
    let colour = if blue_last { BLUE_SHOWN } else { RED_SHOWN };
    let pixels = story
        .compositor
        .read_pixels(output, PixelRect::pixel(600, 300));
    assert_eq!(pixels.expect("it holds a frame")[..4], colour);
    assert_rests(&mut story.compositor);
}

/// Few, since each may lose the GPU several times: `PROPTEST_CASES=<n>` runs more.
fn cases() -> ProptestConfig {
    let asked = std::env::var("PROPTEST_CASES").ok();
    ProptestConfig {
        cases: asked.and_then(|cases| cases.parse().ok()).unwrap_or(16),
        ..ProptestConfig::default()
    }
}

proptest! {
    #![proptest_config(cases())]

    #[test]
    fn whatever_the_screens_do_each_frame_is_told_once_and_yuna_rests(
        steps in prop::collection::vec(step(), 1..40),
    ) {
        whatever_the_screens_do(&steps);
    }
}
