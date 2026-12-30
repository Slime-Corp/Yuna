//! What Yuna does when a screen does not do as it was asked, on screens that a test commands
//! (`yuna_headless::PlayedScreens`): a frame refused, busy or late, a plane taken, a mode refused, a
//! connector unplugged ([rules](../../../../docs/rules/outputs.md)).

use std::time::Duration;

use yuna::{
    AGENT_SEAT, Compositor, Config, Error, FrameOutcome, FrameRecord, OutputMode, PageLimits,
};
use yuna_clock::ClockMode;
use yuna_headless::{PlayedScreens, Player};
use yuna_ipc::{Caller, Command, Done, OutputSettings, Refusal};
use yuna_types::{OutputId, PixelRect, WindowId};

use crate::client::{Client, Feedback, Kind};
use crate::motion::full_hd;
use crate::{
    BLUE, LEAD, OUTPUT, PERIOD, RED, advance_clock_to, advance_to, assert_rests, boundary,
    of_an_agents_seat,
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
        let output = compositor.add_output(AGENT_SEAT, full_hd());
        assert_eq!(output.expect("the seat's output"), OUTPUT);
        let mut client = Client::connect_to(&mut compositor, AGENT_SEAT);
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
        self.client.attach(self.window, 1888, 1048, colour);
        self.client.request_feedback(self.window);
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
        let page = self.compositor.frames(AGENT_SEAT, OUTPUT, after, limits);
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

/// An output unplugged goes as one removed: its window is shown on the seat's other output, and the
/// feedback of a frame it had not shown yet says so.
#[test]
fn an_output_unplugged_gives_its_windows_to_the_other() {
    let mut story = Story::new(ClockMode::Manual);
    let other = story.compositor.add_output(AGENT_SEAT, full_hd());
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
        .pointer_move(AGENT_SEAT, None, 960.0, 540.0)
        .expect("a place on the output");
    story.player.unplug(OUTPUT);
    story.round();
    assert!(story.compositor.outputs().is_empty());
    story.settle();
    assert_eq!(story.compositor.windows()[0].output, None);
    let nowhere = story.compositor.pointer_move(AGENT_SEAT, None, 1.0, 1.0);
    assert!(nowhere.is_err(), "no output to move on");
    assert_rests(&mut story.compositor);

    let next = story.compositor.add_output(AGENT_SEAT, full_hd());
    assert_eq!(next.expect("the next output"), OTHER, "no id comes back");
    story.settle();
    assert!(story.placed_on(OTHER));
    assert_eq!(story.shown_on(OTHER), RED_SHOWN);
    story
        .compositor
        .pointer_move(AGENT_SEAT, None, 960.0, 540.0)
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
        story.compositor.add_output(AGENT_SEAT, faster).map(|_| ()),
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
    let other = story.compositor.add_output(AGENT_SEAT, full_hd());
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

/// The GPU lost while a frame it drew waits for a busy screen: that frame fails with the others, and the
/// output is drawn again.
#[test]
fn a_frame_that_waits_for_its_screen_goes_with_the_gpu() {
    let mut story = Story::new(ClockMode::Manual);
    let other = story.compositor.add_output(AGENT_SEAT, full_hd());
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
