//! Yuna on a display whose kernel is played (`yuna_kms::played`): its outputs are the monitors plugged in, each at its
//! user's settings, and follow them as they come, leave or are refused
//! ([rules](../../../../docs/rules/monitors-as-outputs.md)).

use std::cell::{Cell, RefCell};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::rc::Rc;
use std::time::Duration;

use proptest::prelude::*;
use rustix::event::{EventfdFlags, eventfd};
use yuna_core::rest::Source;
use yuna_core::{
    AGENT_SEAT, Compositor, Config, FrameOutcome, MAX_OUTPUTS, MonitorMode, MonitorSettings,
    OutputMode, PageLimits,
};
use yuna_ipc::{Caller, Command, Done, OutputSettings, Refusal};
use yuna_kms::Display;
use yuna_kms::played::{PlayedBuffers, PlayedKernel, PlayedMonitor, Player};
use yuna_output::{
    Backend, Changed, Identity, Mode, Monitor, News, NotShown, RefreshAt, Refused, Screen, Show,
    Timing, Wanted,
};
use yuna_types::{OutputId, Scale, WindowId};

use crate::client::{Client, Feedback};
use crate::{BLUE, RED, advance_to, assert_rests, of_an_agents_seat};

const SECOND: Duration = Duration::from_secs(1);
const WINDOW: WindowId = WindowId(1);

/// What the story's side and Yuna's share of the display.
#[derive(Clone)]
struct Shared {
    /// The kernel's time, which follows Yuna's.
    time: Rc<Cell<Duration>>,
    /// The display's file, as a test makes it readable: the played kernel has none.
    file: Rc<OwnedFd>,
    /// How many times the monitors were looked at.
    looks: Rc<Cell<u32>>,
}

/// A display whose kernel's time is Yuna's, which every call of the contract tells.
#[derive(Debug)]
struct Timed<T> {
    it: T,
    time: Rc<Cell<Duration>>,
    file: Rc<OwnedFd>,
    looks: Rc<Cell<u32>>,
}

impl Backend for Timed<Display<PlayedKernel>> {
    fn start(&mut self, wake: Box<dyn Fn() + Send>) {
        self.it.start(wake);
    }

    fn open(
        &mut self,
        id: OutputId,
        mode: Mode,
        now: Duration,
    ) -> Result<Box<dyn Screen>, Refused> {
        self.it.open(id, mode, now)
    }

    fn file(&self) -> Option<BorrowedFd<'_>> {
        Some(self.file.as_fd())
    }

    fn has_monitors(&self) -> bool {
        self.it.has_monitors()
    }

    fn changed(&mut self) -> Option<Changed> {
        // Read, as the kernel's events are.
        let _ = rustix::io::read(&self.file, &mut [0; 8]);
        self.it.changed()
    }

    fn monitors(&mut self) -> Vec<Monitor> {
        self.looks.set(self.looks.get() + 1);
        self.it.monitors()
    }

    fn fitting(&mut self, wanted: Vec<Wanted>, leaving: &[OutputId]) -> Vec<Wanted> {
        self.it.fitting(wanted, leaving)
    }

    fn open_on(
        &mut self,
        id: OutputId,
        wanted: &Wanted,
        now: Duration,
    ) -> Result<Box<dyn Screen>, Refused> {
        self.time.set(now);
        let it = self.it.open_on(id, wanted, now)?;
        Ok(Box::new(Timed {
            it,
            time: Rc::clone(&self.time),
            file: Rc::clone(&self.file),
            looks: Rc::clone(&self.looks),
        }))
    }
}

impl Screen for Timed<Box<dyn Screen>> {
    fn identity(&self) -> &Identity {
        self.it.identity()
    }

    fn timing(&self) -> &Timing {
        self.it.timing()
    }

    fn is_dark(&self) -> bool {
        self.it.is_dark()
    }

    fn test(&self, mode: Mode) -> Result<(), Refused> {
        self.it.test(mode)
    }

    fn set_mode(&mut self, mode: Mode, now: Duration, last: RefreshAt) {
        self.time.set(now);
        self.it.set_mode(mode, now, last);
    }

    fn show(&mut self, frame: Show) -> Result<RefreshAt, NotShown> {
        self.time.set(frame.now);
        self.it.show(frame)
    }

    fn next_news(&self) -> Option<Duration> {
        self.it.next_news()
    }

    fn news(&mut self, now: Duration) -> Option<News> {
        self.time.set(now);
        self.it.news(now)
    }
}

/// A Yuna on a display, a client with a window there.
struct Story {
    compositor: Compositor,
    player: Player,
    /// The display that Yuna has: what the system tells of its monitors goes through it.
    display: RefCell<Display<PlayedKernel>>,
    shared: Shared,
    client: Client,
    window: usize,
}

fn monitor(rates: &[u32]) -> Option<PlayedMonitor> {
    Some(PlayedMonitor::new(1920, 1080, rates))
}

/// What a card that gives two monitors `rate` refreshes a second together gives, in thousands of pixels.
fn pixels(rate: u64) -> Option<u64> {
    Some(2_080 * 1_120 * rate / 1_000)
}

fn named(name: &str) -> MonitorSettings {
    MonitorSettings {
        name: name.to_owned(),
        ..MonitorSettings::default()
    }
}

fn off(name: &str) -> MonitorSettings {
    MonitorSettings {
        off: true,
        ..named(name)
    }
}

fn at(name: &str, x: i32, y: i32) -> MonitorSettings {
    MonitorSettings {
        position: Some((x, y)),
        ..named(name)
    }
}

/// The first block of a monitor's EDID, which says its maker, `ABC`, and its model.
fn edid() -> Vec<u8> {
    let mut edid = vec![0; 128];
    edid[1..7].fill(0xff);
    edid[8..12].copy_from_slice(&[0x04, 0x43, 7, 0]);
    edid[18..20].copy_from_slice(&[1, 4]);
    let sum = edid.iter().fold(0_u8, |sum, byte| sum.wrapping_add(*byte));
    edid[127] = sum.wrapping_neg();
    edid
}

impl Story {
    /// On a card of as many CRTCs as `plugged` has connectors, a monitor in those that hold one.
    fn new(plugged: Vec<Option<PlayedMonitor>>, settings: Vec<MonitorSettings>) -> Story {
        Story::prepared(plugged, settings, |_| {})
    }

    /// As [`Story::new`], the card as `prepare` makes it before Yuna starts.
    fn prepared(
        plugged: Vec<Option<PlayedMonitor>>,
        settings: Vec<MonitorSettings>,
        prepare: impl FnOnce(&Player),
    ) -> Story {
        let file = eventfd(0, EventfdFlags::NONBLOCK | EventfdFlags::CLOEXEC);
        let shared = Shared {
            time: Rc::new(Cell::new(Duration::ZERO)),
            file: Rc::new(file.expect("an eventfd")),
            looks: Rc::default(),
        };
        let time = Rc::clone(&shared.time);
        let (kernel, player) = PlayedKernel::new(plugged.len(), plugged, move || time.get());
        prepare(&player);
        let display = Display::on(kernel, Box::new(PlayedBuffers)).expect("a sound card");
        let backend = Timed {
            it: display.clone(),
            time: Rc::clone(&shared.time),
            file: Rc::clone(&shared.file),
            looks: Rc::clone(&shared.looks),
        };
        let config = Config {
            monitors: settings,
            ..of_an_agents_seat()
        };
        let started = Compositor::on(Box::new(backend), config);
        let mut compositor = started.expect("the compositor starts");
        let mut client = Client::connect(&mut compositor);
        let window = client.open_window(&mut compositor);
        client.ack(window);
        let mut story = Story {
            compositor,
            player,
            display: RefCell::new(display),
            shared,
            client,
            window,
        };
        story.commit(RED);
        story.settle();
        story
    }

    /// Commits the window filled with `colour`, asking when it shows.
    fn commit(&mut self, colour: u32) {
        self.client.request_feedback(self.window);
        self.client.attach(self.window, 1888, 1048, colour);
        self.client.commit(self.window);
        self.client.roundtrip(&mut self.compositor);
    }

    fn wait(&mut self, time: Duration) {
        let end = self.compositor.now() + time;
        advance_to(&mut self.compositor, &mut self.client, end);
        self.client.roundtrip(&mut self.compositor);
    }

    /// Lets a fifth of a second pass: more than a change of mode and the frames after it take.
    fn settle(&mut self) {
        self.wait(SECOND / 5);
    }

    /// The system tells that a connector changed.
    fn look_again(&mut self) {
        self.shared.time.set(self.compositor.now());
        self.display.borrow_mut().look_again();
        self.client.roundtrip(&mut self.compositor);
    }

    fn plug(&mut self, connector: &str, monitor: Option<PlayedMonitor>) {
        self.player.plug(connector, monitor.expect("a monitor"));
        self.look_again();
    }

    fn unplug(&mut self, connector: &str) {
        self.player.unplug(connector);
        self.look_again();
    }

    /// The link of `connector` fails, and the card gives no more than `most` from now on.
    fn weaken(&mut self, connector: &str, most: Option<u64>) {
        self.player.give_at_most(most);
        self.player.break_link(connector);
        self.look_again();
    }

    /// Another program has the display, then gives it back.
    fn come_back(&mut self) {
        self.player.take_back(false);
        self.shared.time.set(self.compositor.now());
        self.display.borrow_mut().come_back();
        self.client.roundtrip(&mut self.compositor);
    }

    /// Each output: its monitor, its rate to the hertz, its scale, its corner.
    fn outputs(&self) -> Vec<(String, f64, f64, (f64, f64))> {
        let outputs = self.compositor.output_descriptions().into_iter();
        let outputs = outputs.map(|output| {
            let (mode, corner) = (output.mode, (output.rect.x, output.rect.y));
            (output.name, mode.rate().round(), mode.scale().get(), corner)
        });
        outputs.collect()
    }

    /// The monitors lit, each with its rate.
    fn lit(&self) -> Vec<(String, f64)> {
        let outputs = self.outputs().into_iter();
        outputs.map(|(name, rate, ..)| (name, rate)).collect()
    }

    /// The monitor that the window is on.
    fn is_on(&self) -> Option<String> {
        let info = self.compositor.layout().window(WINDOW);
        let on = info?.output?;
        let mut outputs = self.compositor.output_descriptions().into_iter();
        let found = outputs.find(|output| output.id == on);
        found.map(|output| output.name)
    }

    /// Goes to the window: one whose monitor left is on a workspace that its new one does not show at once.
    fn go_to_the_window(&mut self) {
        let caller = Caller::on_seat(AGENT_SEAT);
        let done = self
            .compositor
            .command(caller, Command::FocusWindow(WINDOW));
        assert_eq!(done, Ok(Done::Applied));
        self.settle();
    }

    /// How many times `source` woke Yuna.
    fn wakes(&self, source: Source) -> u64 {
        self.compositor.rest_counts().whole.wakes_by(source)
    }

    fn feedback(&self) -> &[Feedback] {
        &self.client.window(self.window).feedback
    }

    /// How many pictures `connector`'s monitor was given.
    fn shown(&self, connector: &str) -> usize {
        self.player.shown(connector).len()
    }

    fn outcomes(&self, output: OutputId) -> Vec<FrameOutcome> {
        let limits = PageLimits {
            frames: 200,
            records: 200,
        };
        let page = self.compositor.frames(output, 0, limits);
        let frames = page.expect("the output's frames").frames;
        frames.iter().map(|frame| frame.outcome).collect()
    }
}

fn lit(monitors: &[(&str, f64)]) -> Vec<(String, f64)> {
    let monitors = monitors.iter();
    monitors
        .map(|(name, rate)| ((*name).to_owned(), *rate))
        .collect()
}

/// An output for each monitor, at the user's settings, or else at the monitor's own mode and at the scale that its size
/// gives; and no other, whoever asks.
#[test]
fn yuna_starts_on_the_monitors_plugged_in() {
    let settings = MonitorSettings {
        mode: Some(MonitorMode {
            width: 1920,
            height: 1080,
            rate: Some(144.0),
        }),
        scale: Scale::nearest(1.5),
        ..named("DP-3")
    };
    let plugged = vec![
        monitor(&[60, 240]),
        None,
        monitor(&[240, 143, 60]),
        Some(PlayedMonitor::new(3840, 2160, &[60])),
    ];
    let mut story = Story::new(plugged, vec![settings]);
    let name = |name: &str| name.to_owned();
    assert_eq!(
        story.outputs(),
        [
            (name("DP-3"), 143.0, 1.5, (0.0, 0.0)),
            (name("DP-1"), 60.0, 1.0, (1280.0, 0.0)),
            (name("DP-4"), 60.0, 1.5, (3200.0, 0.0)),
        ]
    );
    assert_eq!(story.is_on(), Some(name("DP-3")));
    assert!(matches!(story.feedback(), [Feedback::Presented { .. }]));

    let caller = Caller::on_seat(AGENT_SEAT);
    let asked = OutputSettings::default();
    let first = story.compositor.outputs()[0];
    for command in [Command::AddOutput(asked), Command::RemoveOutput(first)] {
        let refused = story.compositor.command(caller, command);
        assert_eq!(refused, Err(Refusal::OutputsAreMonitors));
    }
    assert_eq!(story.compositor.outputs().len(), 3);
    let hdr: OutputMode = "1920x1080@143,1.5,hdr".parse().expect("a mode");
    let refused = story.compositor.configure_output(first, hdr);
    let why = refused.expect_err("no monitor is driven so").to_string();
    assert!(
        why.ends_with("its monitor is not driven in HDR yet"),
        "{why}"
    );
    assert_rests(&mut story.compositor);
}

/// A monitor plugged in is lit, and gives its windows to another when it leaves, Yuna having woken once for each.
#[test]
fn a_monitor_plugged_in_is_lit_and_one_unplugged_gives_its_windows_back() {
    let mut story = Story::new(vec![monitor(&[240]), None], vec![]);
    let wakes = story.wakes(Source::Screen);
    story.plug("DP-2", monitor(&[60]));
    story.settle();
    assert_eq!(story.wakes(Source::Screen), wakes + 1);
    assert_eq!(story.lit(), lit(&[("DP-1", 240.0), ("DP-2", 60.0)]));
    assert!(story.shown("DP-2") > 1, "it shows its desktop");
    assert_rests(&mut story.compositor);

    story.unplug("DP-1");
    story.settle();
    assert_eq!(story.wakes(Source::Screen), wakes + 2);
    assert_eq!(story.lit(), lit(&[("DP-2", 60.0)]));
    assert_eq!(story.is_on().as_deref(), Some("DP-2"));
    story.go_to_the_window();
    let shown = story.shown("DP-2");
    story.commit(BLUE);
    story.settle();
    assert!(story.shown("DP-2") > shown);
    assert_rests(&mut story.compositor);

    // None left: the window waits for the next.
    story.unplug("DP-2");
    story.settle();
    assert_eq!(story.lit(), []);
    assert_rests(&mut story.compositor);
    story.plug("DP-1", monitor(&[240]));
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-1", 240.0)]));
    assert_eq!(story.is_on().as_deref(), Some("DP-1"));
    assert_rests(&mut story.compositor);
}

/// Another monitor in the place of one, before anything was heard of it, is another: its modes are not the first one's.
#[test]
fn a_monitor_replaced_by_another_is_another() {
    let mut story = Story::new(vec![monitor(&[240])], vec![]);
    let first = story.compositor.outputs()[0];
    let other = PlayedMonitor::new(1280, 720, &[60]).with_edid(edid());
    story.plug("DP-1", Some(other));
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-1", 60.0)]));
    assert_ne!(story.compositor.outputs()[0], first);
    assert_eq!(story.is_on().as_deref(), Some("DP-1"));
    assert_rests(&mut story.compositor);
}

/// A monitor set off is as if it were unplugged, unless no other can be lit: nobody is left without a screen.
#[test]
fn a_monitor_set_off_is_dark_unless_it_is_alone() {
    let plugged = vec![monitor(&[240]), monitor(&[60])];
    let mut story = Story::new(plugged, vec![off("DP-1")]);
    assert_eq!(story.lit(), lit(&[("DP-2", 60.0)]));
    assert_eq!(story.shown("DP-1"), 0);

    story.unplug("DP-2");
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-1", 240.0)]));
    assert_eq!(story.is_on().as_deref(), Some("DP-1"));
    assert_rests(&mut story.compositor);

    story.plug("DP-2", monitor(&[60]));
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-2", 60.0)]));
    assert_eq!(story.is_on().as_deref(), Some("DP-2"));
    assert_rests(&mut story.compositor);
}

/// Each monitor is where its user puts it, whichever was plugged in first; the others are on the right of those.
#[test]
fn monitors_stand_where_their_user_puts_them() {
    let settings = vec![
        at("DP-2", 0, 0),
        at("DP-3", -1920, 200),
        at("DP-4", 100, 100),
    ];
    let plugged = vec![monitor(&[240]), None, None, None];
    let mut story = Story::new(plugged, settings);
    let places = |story: &Story| -> Vec<(String, (f64, f64))> {
        let outputs = story.outputs().into_iter();
        outputs.map(|(name, _, _, at)| (name, at)).collect()
    };
    let place = |name: &str, x, y| (name.to_owned(), (x, y));
    assert_eq!(places(&story), [place("DP-1", 0.0, 0.0)]);

    story.plug("DP-2", monitor(&[60]));
    let two = [place("DP-1", 1920.0, 0.0), place("DP-2", 0.0, 0.0)];
    assert_eq!(places(&story), two);

    story.plug("DP-3", monitor(&[60]));
    let three = [
        place("DP-1", 1920.0, 0.0),
        place("DP-2", 0.0, 0.0),
        place("DP-3", -1920.0, 200.0),
    ];
    assert_eq!(places(&story), three);

    // Put over another: it goes on the right, before those that have no place.
    story.plug("DP-4", monitor(&[60]));
    let four = [
        place("DP-1", 3840.0, 0.0),
        place("DP-2", 0.0, 0.0),
        place("DP-3", -1920.0, 200.0),
        place("DP-4", 1920.0, 0.0),
    ];
    assert_eq!(places(&story), four);
    story.settle();
    assert_rests(&mut story.compositor);
}

/// Two monitors that the card cannot drive at once as they are asked both run slower, from the first frame on.
#[test]
fn monitors_refused_together_at_login_run_slower() {
    let plugged = vec![monitor(&[240, 60]), monitor(&[240, 60])];
    let weak = |player: &Player| player.give_at_most(pixels(300));
    let mut story = Story::prepared(plugged, vec![], weak);
    assert_eq!(story.lit(), lit(&[("DP-1", 60.0), ("DP-2", 60.0)]));
    assert_rests(&mut story.compositor);
}

/// A monitor that the card refuses as it runs gets less, its output the same; one that gets nothing gives its windows to
/// the others, and comes back once there is room.
#[test]
fn a_monitor_refused_as_it_runs_gets_less_then_leaves() {
    let plugged = vec![monitor(&[240, 60]), monitor(&[240, 60])];
    let mut story = Story::new(plugged, vec![]);
    let both = story.compositor.outputs();
    story.weaken("DP-1", pixels(300));
    assert_eq!(story.lit(), lit(&[("DP-1", 240.0), ("DP-2", 60.0)]));
    assert_eq!(story.compositor.outputs(), both);
    let shown = story.shown("DP-2");
    story.settle();
    assert!(story.shown("DP-2") > shown, "its desktop is on it");
    assert_eq!(story.is_on().as_deref(), Some("DP-1"));
    assert_rests(&mut story.compositor);

    // Of the two, only the slow one is taken as it is, and the other beside it at no rate.
    story.weaken("DP-2", pixels(100));
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-2", 60.0)]));
    assert_eq!(story.is_on().as_deref(), Some("DP-2"));
    assert_rests(&mut story.compositor);

    story.player.give_at_most(None);
    story.look_again();
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-2", 60.0), ("DP-1", 240.0)]));
    assert_rests(&mut story.compositor);
}

/// Two monitors that run slower for want of room: the one that stays gets its rate back when the other leaves, and keeps it
/// when one comes, which gets what is left.
#[test]
fn a_monitor_slowed_gets_its_rate_back_once_another_leaves() {
    let plugged = vec![monitor(&[240, 60]), monitor(&[240, 60])];
    let weak = |player: &Player| player.give_at_most(pixels(300));
    let mut story = Story::prepared(plugged, vec![], weak);
    story.look_again();
    assert_eq!(story.lit(), lit(&[("DP-1", 60.0), ("DP-2", 60.0)]));
    story.unplug("DP-1");
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-2", 240.0)]));
    story.plug("DP-1", monitor(&[240, 60]));
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-2", 240.0), ("DP-1", 60.0)]));
    assert_rests(&mut story.compositor);

    // Another monitor in the place of one counts as one that left; another scale changes nothing of it.
    let second = story.compositor.outputs()[1];
    let scaled = OutputMode::new(1920, 1080, 60.0, 1.5).expect("a mode");
    let configured = story.compositor.configure_output(second, scaled);
    configured.expect("the monitor has it");
    let other = PlayedMonitor::new(1920, 1080, &[60]).with_edid(edid());
    story.plug("DP-2", Some(other));
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-1", 240.0), ("DP-2", 60.0)]));
    story.unplug("DP-1");
    story.plug("DP-2", monitor(&[240, 60]));
    story.plug("DP-1", monitor(&[240, 60]));
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-2", 240.0), ("DP-1", 60.0)]));

    // One refused as it ran counts too; one that its user asked to be slow does not.
    story.weaken("DP-2", pixels(150));
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-2", 60.0), ("DP-1", 60.0)]));
    let first = story.compositor.outputs()[1];
    let slow = OutputMode::new(1920, 1080, 60.0, 1.0).expect("a mode");
    let configured = story.compositor.configure_output(first, slow);
    configured.expect("it runs so already");
    story.player.give_at_most(None);
    story.unplug("DP-2");
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-1", 60.0)]));
    story.plug("DP-2", monitor(&[240, 60]));
    story.weaken("DP-2", pixels(150));
    story.settle();
    story.player.give_at_most(None);
    story.unplug("DP-1");
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-2", 240.0)]));
    assert_rests(&mut story.compositor);
}

/// When there is room for fewer, those that the user names are lit, in the user's order.
#[test]
fn the_monitors_that_the_user_names_come_first() {
    let plugged = vec![monitor(&[60]), monitor(&[60]), monitor(&[60])];
    let weak = |player: &Player| player.give_at_most(pixels(150));
    let settings = vec![named("DP-3"), named("DP-2")];
    let story = Story::prepared(plugged, settings, weak);
    assert_eq!(story.lit(), lit(&[("DP-3", 60.0), ("DP-2", 60.0)]));
}

/// A monitor set off takes nothing of the card from the one wanted, lit at the first one's place.
#[test]
fn a_monitor_set_off_leaves_all_its_room() {
    for room in [300, 250] {
        let plugged = vec![monitor(&[240, 60]), monitor(&[240, 60])];
        let weak = |player: &Player| player.give_at_most(pixels(room));
        let mut story = Story::prepared(plugged, vec![off("DP-1")], weak);
        story.unplug("DP-2");
        story.settle();
        assert_eq!(story.lit(), lit(&[("DP-1", 240.0)]));
        story.plug("DP-2", monitor(&[240, 60]));
        story.settle();
        assert_eq!(story.lit(), lit(&[("DP-2", 240.0)]));
        assert_eq!(story.is_on().as_deref(), Some("DP-2"));
        assert_rests(&mut story.compositor);
    }
}

/// A monitor set off is lit when the only other one is plugged in but refused, and leaves when that one is taken.
#[test]
fn a_monitor_set_off_replaces_one_that_is_refused() {
    let plugged = vec![monitor(&[60]), monitor(&[240])];
    let mut story = Story::new(plugged, vec![off("DP-1")]);
    story.weaken("DP-2", pixels(100));
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-1", 60.0)]));
    assert_eq!(story.is_on().as_deref(), Some("DP-1"));
    story.look_again();
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-1", 60.0)]));
    assert_rests(&mut story.compositor);
    story.player.give_at_most(None);
    story.look_again();
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-2", 240.0)]));
    assert_rests(&mut story.compositor);
}

/// Of two monitors dark together, the one that the card takes again gets the windows of the other.
#[test]
fn a_monitor_that_stays_dark_keeps_no_window() {
    let plugged = vec![monitor(&[60]), monitor(&[60])];
    let mut story = Story::new(plugged, vec![named("DP-2"), named("DP-1")]);
    assert_eq!(story.is_on().as_deref(), Some("DP-2"));
    story.weaken("DP-1", pixels(10));
    story.weaken("DP-2", pixels(10));
    story.wait(20 * SECOND);
    assert_eq!(story.compositor.outputs().len(), 2, "nothing is lit");
    assert_rests(&mut story.compositor);
    story.player.give_at_most(pixels(100));
    story.look_again();
    story.settle();
    let on = story.is_on().expect("a monitor has the window");
    assert_eq!(story.lit(), lit(&[(&on, 60.0)]));
    assert!(story.player.is_lit(&on));
    assert_rests(&mut story.compositor);
}

/// A monitor that the kernel refuses as it opens, though its test passes, is left dark, and asked for at the next change.
#[test]
fn a_monitor_refused_as_it_opens_is_not_asked_for_ever() {
    let mut story = Story::new(vec![monitor(&[240]), None], vec![]);
    let looks = story.shared.looks.get();
    story.player.refuse(u32::MAX);
    story.plug("DP-2", monitor(&[60]));
    for _ in 0..10 {
        story.client.roundtrip(&mut story.compositor);
    }
    assert_eq!(story.shared.looks.get(), looks + 1);
    assert_eq!(story.lit(), lit(&[("DP-1", 240.0)]));
    story.player.refuse(0);
    story.look_again();
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-1", 240.0), ("DP-2", 60.0)]));
    assert_rests(&mut story.compositor);
}

/// The kernel refuses every monitor as it is opened, though its test passes: they are asked again each second, ten times,
/// and when the system tells of anything.
#[test]
fn no_monitor_opened_is_asked_again() {
    let plugged = || vec![monitor(&[60]), monitor(&[60])];
    for refused in [5, u32::MAX] {
        let mut story = Story::new(plugged(), vec![off("DP-1")]);
        story.unplug("DP-2");
        story.settle();
        assert_eq!(story.lit(), lit(&[("DP-1", 60.0)]));
        let looks = story.shared.looks.get();
        story.player.refuse(refused);
        story.plug("DP-2", monitor(&[60]));
        story.wait(20 * SECOND);
        if refused == u32::MAX {
            assert_eq!(story.lit(), []);
            let looks = story.shared.looks.get() - looks;
            assert!((10..15).contains(&looks), "{looks} looks");
            assert_rests(&mut story.compositor);
            story.player.refuse(0);
            story.look_again();
            story.settle();
        }
        assert_eq!(story.lit(), lit(&[("DP-2", 60.0)]));
        assert_eq!(story.is_on().as_deref(), Some("DP-2"));
        assert_rests(&mut story.compositor);
    }
    let refuse = |player: &Player| player.refuse(2);
    let mut story = Story::prepared(plugged(), vec![], refuse);
    story.wait(2 * SECOND);
    assert!(!story.lit().is_empty());
}

/// A monitor whose flips never came is tried anew once the system tells of anything.
#[test]
fn a_monitor_whose_flips_never_came_is_tried_anew() {
    let mut story = Story::new(vec![monitor(&[240])], vec![]);
    story.player.lose("DP-1", u32::MAX);
    story.commit(BLUE);
    story.wait(60 * SECOND);
    assert_rests(&mut story.compositor);
    story.player.lose("DP-1", 0);
    let shown = story.shown("DP-1");
    story.look_again();
    story.settle();
    assert!(story.shown("DP-1") > shown);
    assert_rests(&mut story.compositor);
}

/// The display back with room for less: what fits no more as it was gets less, and no frame was counted as failed
/// meanwhile.
#[test]
fn a_display_that_is_back_with_room_for_less_drives_all_slower() {
    let plugged = vec![monitor(&[240, 60]), monitor(&[240, 60])];
    let mut story = Story::new(plugged, vec![]);
    story.player.take_back(true);
    story.commit(BLUE);
    story.look_again();
    story.settle();
    let both = lit(&[("DP-1", 240.0), ("DP-2", 240.0)]);
    assert_eq!(story.lit(), both, "nothing is done on another's display");
    story.player.leave_behind();
    story.player.give_at_most(pixels(300));
    story.come_back();
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-1", 240.0), ("DP-2", 60.0)]));
    assert_rests(&mut story.compositor);
}

/// The bar's scenario: a monitor is unplugged while another changes mode, before anything was heard of it.
#[test]
fn a_monitor_unplugged_while_another_changes_mode() {
    let plugged = vec![monitor(&[240]), monitor(&[240, 60])];
    let mut story = Story::new(plugged, vec![]);
    let second = story.compositor.outputs()[1];
    story.player.unplug("DP-1");
    let slow = OutputMode::new(1920, 1080, 60.0, 1.0).expect("a mode");
    story
        .compositor
        .configure_output(second, slow)
        .expect("the monitor has it");
    story.look_again();
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-2", 60.0)]));
    assert_eq!(story.is_on().as_deref(), Some("DP-2"));
    story.go_to_the_window();
    story.commit(BLUE);
    story.settle();
    let last = story.feedback().last();
    assert!(matches!(last, Some(Feedback::Presented { .. })), "{last:?}");
    assert_rests(&mut story.compositor);
}

/// The bar's scenario: the kernel refuses a mode that it took when it was tested. The monitor is asked again, no more often
/// than any frame that fails.
#[test]
fn a_mode_that_the_kernel_refuses_is_asked_again() {
    let mut story = Story::new(vec![monitor(&[240, 60])], vec![]);
    let only = story.compositor.outputs()[0];
    let slow = OutputMode::new(1920, 1080, 60.0, 1.0).expect("a mode");
    // The change, the whole state that follows it, and the next frame's two.
    story.player.refuse(4);
    let configured = story.compositor.configure_output(only, slow);
    configured.expect("its test passes");
    story.settle();
    assert_eq!(story.lit(), lit(&[("DP-1", 60.0)]));
    let (shown, looks) = (story.shown("DP-1"), story.shared.looks.get());
    assert!(looks < 10, "{looks} looks");
    story.wait(3 * SECOND);
    assert!(story.shown("DP-1") > shown, "it is lit");
    assert_eq!(story.compositor.outputs(), [only]);
    assert_rests(&mut story.compositor);
}

/// A monitor alone that the kernel refuses whatever is asked keeps its output, is tried as any frame that fails, and then
/// nothing runs; it is lit once the kernel takes it.
#[test]
fn a_monitor_refused_for_good_is_not_asked_for_ever() {
    let mut story = Story::new(vec![monitor(&[240, 60])], vec![]);
    let only = story.compositor.outputs();
    story.player.refuse(u32::MAX);
    story.player.break_link("DP-1");
    story.look_again();
    story.commit(BLUE);
    story.wait(20 * SECOND);
    assert_eq!(story.compositor.outputs(), only);
    let looks = story.shared.looks.get();
    assert!(looks < 50, "{looks} looks");
    assert_rests(&mut story.compositor);
    let shown = story.shown("DP-1");
    story.player.refuse(0);
    story.look_again();
    story.settle();
    assert!(story.shown("DP-1") > shown, "what waited shows");

    // The same, its link sound: the system telling of anything is enough.
    story.weaken("DP-1", pixels(10));
    story.commit(BLUE);
    story.wait(20 * SECOND);
    assert!(!story.player.is_lit("DP-1"));
    assert_rests(&mut story.compositor);
    story.player.give_at_most(None);
    story.look_again();
    story.settle();
    assert!(story.player.is_lit("DP-1"));
    // At rest as it is refused, it is tried still.
    story.weaken("DP-1", pixels(10));
    story.wait(3 * SECOND);
    story.player.give_at_most(None);
    story.wait(3 * SECOND);
    assert!(story.player.is_lit("DP-1"));
    let shown = story.shown("DP-1");
    story.commit(RED);
    story.settle();
    assert!(story.shown("DP-1") > shown);
    let last = story.feedback().last();
    assert!(matches!(last, Some(Feedback::Presented { .. })), "{last:?}");
    assert_rests(&mut story.compositor);
}

/// A flip that never comes is a frame that failed, drawn again within a second, on the monitor's own backend.
#[test]
fn a_flip_that_never_comes_is_drawn_again() {
    let mut story = Story::new(vec![monitor(&[240])], vec![]);
    let only = story.compositor.outputs()[0];
    let before = story.outcomes(only).len();
    story.player.lose("DP-1", 1);
    story.commit(BLUE);
    story.wait(4 * SECOND);
    let outcomes = story.outcomes(only)[before..].to_vec();
    assert_eq!(outcomes.first(), Some(&FrameOutcome::Failed));
    assert_eq!(outcomes.last(), Some(&FrameOutcome::Drawn));
    assert_eq!(story.feedback().last(), Some(&Feedback::Discarded));
    assert_rests(&mut story.compositor);
}

/// A commit that changes nothing shows with the frame before it: never at an earlier refresh, however late that one is.
#[test]
fn a_commit_that_changes_nothing_shows_after_the_frame_before_it() {
    let mut story = Story::new(vec![monitor(&[240])], vec![]);
    for late in [0, 1] {
        story.player.be_late("DP-1", late);
        let before = story.feedback().len();
        story.commit(BLUE);
        story.wait(Duration::from_micros(4_300));
        story.client.request_feedback(story.window);
        story.client.commit(story.window);
        story.client.roundtrip(&mut story.compositor);
        story.settle();
        let told = &story.feedback()[before..];
        let [
            Feedback::Presented { seq: first, .. },
            Feedback::Presented { seq: second, .. },
        ] = told
        else {
            panic!("both show: {told:?}");
        };
        assert!(second > first, "late by {late}: {told:?}");
        assert_rests(&mut story.compositor);
    }
}

/// The auditor names what the display's file wakes Yuna for, and a file that became readable for nothing is read: it wakes
/// nobody twice.
#[test]
fn the_auditor_names_the_wakes_of_the_display() {
    let mut story = Story::new(vec![monitor(&[240])], vec![]);
    let named = |story: &Story| story.wakes(Source::Display);
    let (before, looks) = (named(&story), story.shared.looks.get());
    rustix::io::write(&story.shared.file, &1_u64.to_ne_bytes()).expect("it is written");
    for _ in 0..3 {
        story.client.roundtrip(&mut story.compositor);
    }
    assert_eq!(named(&story), before + 1);
    assert_eq!(story.shared.looks.get(), looks, "no monitor changed");
    assert_rests(&mut story.compositor);
}

/// As many monitors as there are connectors, more than Yuna has outputs: the others stay dark.
#[test]
fn more_monitors_than_outputs() {
    let plugged = vec![monitor(&[60]); MAX_OUTPUTS + 2];
    let mut story = Story::new(plugged, vec![]);
    assert_eq!(story.compositor.outputs().len(), MAX_OUTPUTS);
    story.look_again();
    story.settle();
    assert_rests(&mut story.compositor);
}

/// What happens to a display in a random story.
#[derive(Debug, Clone)]
enum Step {
    Commit(bool),
    Plug(usize, usize),
    Unplug(usize),
    /// Whether the system tells of what changed.
    Look,
    BreakLink(usize),
    GiveAtMost(Option<u64>),
    Refuse(u32),
    Lose(usize, u32),
    Late(usize, u32),
    Taken(bool),
    Mode(usize, usize),
    Wait(u64),
}

const CONNECTORS: [&str; 3] = ["DP-1", "DP-2", "DP-3"];
const RATES: [&[u32]; 3] = [&[240, 60], &[60], &[144, 240, 60]];

fn step() -> impl Strategy<Value = Step> {
    let which = 0..CONNECTORS.len();
    let most = prop::option::of(prop::sample::select(vec![10, 100, 200, 300, 500]));
    prop_oneof![
        4 => any::<bool>().prop_map(Step::Commit),
        2 => (which.clone(), 0..RATES.len()).prop_map(|(at, rates)| Step::Plug(at, rates)),
        2 => which.clone().prop_map(Step::Unplug),
        3 => Just(Step::Look),
        1 => which.clone().prop_map(Step::BreakLink),
        1 => most.prop_map(|rate| Step::GiveAtMost(rate.and_then(pixels))),
        1 => (1..6u32).prop_map(Step::Refuse),
        1 => (which.clone(), 1..3u32).prop_map(|(at, flips)| Step::Lose(at, flips)),
        1 => (which.clone(), 1..3u32).prop_map(|(at, flips)| Step::Late(at, flips)),
        2 => any::<bool>().prop_map(Step::Taken),
        1 => (which, 0..3usize).prop_map(|(at, rate)| Step::Mode(at, rate)),
        6 => (0..40_000u64).prop_map(Step::Wait),
    ]
}

/// Whatever happens to the display, and whenever, Yuna goes on; once all is sound and the system told it, each monitor that
/// is not set off is lit and shows the desktop, each commit's fate was told once, and all rests.
fn whatever_happens_to_the_display(steps: &[Step]) {
    let plugged = vec![monitor(RATES[0]), monitor(RATES[1]), None];
    let settings = vec![at("DP-2", -1920, 0), off("DP-3")];
    let mut story = Story::new(plugged, settings);
    let (mut there, mut commits, mut is_taken) = ([true, true, false], 1, false);
    for step in steps {
        match *step {
            Step::Commit(blue) => {
                story.commit(if blue { BLUE } else { RED });
                commits += 1;
            }
            Step::Plug(at, rates) => {
                let monitor = PlayedMonitor::new(1920, 1080, RATES[rates]);
                story.player.plug(CONNECTORS[at], monitor);
                there[at] = true;
            }
            Step::Unplug(at) => {
                story.player.unplug(CONNECTORS[at]);
                there[at] = false;
            }
            Step::Look => story.look_again(),
            Step::BreakLink(at) => story.player.break_link(CONNECTORS[at]),
            Step::GiveAtMost(most) => story.player.give_at_most(most),
            Step::Refuse(commits) => story.player.refuse(commits),
            Step::Lose(at, flips) => story.player.lose(CONNECTORS[at], flips),
            Step::Late(at, flips) => story.player.be_late(CONNECTORS[at], flips),
            Step::Taken(true) => {
                story.player.take_back(true);
                is_taken = true;
            }
            Step::Taken(false) => {
                story.come_back();
                is_taken = false;
            }
            Step::Mode(at, rate) => {
                let mut outputs = story.compositor.output_descriptions().into_iter();
                let output = outputs.find(|output| output.name == CONNECTORS[at]);
                let rate = [60.0, 144.0, 240.0][rate];
                let mode = OutputMode::new(1920, 1080, rate, 1.0).expect("a mode");
                if let Some(output) = output {
                    // Refused when its monitor has no such mode, or no display.
                    let _ = story.compositor.configure_output(output.id, mode);
                }
            }
            Step::Wait(micros) => story.wait(Duration::from_micros(micros)),
        }
    }
    story.player.give_at_most(None);
    story.player.refuse(0);
    story.player.flip_in_time();
    if is_taken {
        story.come_back();
    }
    story.look_again();
    // A flip lost just before is given up after a second, if its frame was to be told, and a frame that failed is drawn again after one.
    story.wait(5 * SECOND);
    let mut expected: Vec<&str> = Vec::new();
    for at in [0, 1] {
        expected.extend(there[at].then_some(CONNECTORS[at]));
    }
    if expected.is_empty() && there[2] {
        expected.push(CONNECTORS[2]);
    }
    let mut lit: Vec<String> = story.lit().into_iter().map(|(name, _)| name).collect();
    lit.sort();
    assert_eq!(lit, expected);
    for connector in &expected {
        assert!(story.player.is_lit(connector), "{connector} is dark");
    }

    if !expected.is_empty() {
        story.go_to_the_window();
    }
    let before: Vec<usize> = expected.iter().map(|it| story.shown(it)).collect();
    story.commit(BLUE);
    story.commit(RED);
    commits += 2;
    story.settle();
    if let Some(on) = story.is_on() {
        let at = expected.iter().position(|it| *it == on);
        let at = at.expect("the window is on a monitor lit");
        assert!(story.shown(&on) > before[at], "{on} shows the window");
    } else {
        // Plugged in again, it is for the window that waited.
        assert!(expected.is_empty());
        story.plug("DP-1", monitor(RATES[0]));
        story.settle();
    }
    let told = story.feedback();
    assert_eq!(told.len(), commits, "each commit is told once: {told:?}");
    assert_rests(&mut story.compositor);
}

/// A flip that was to be lost is none once the card is sound, though no monitor was on its CRTC any more by then.
#[test]
fn a_monitor_lit_where_flips_were_to_be_lost() {
    whatever_happens_to_the_display(&[
        Step::Unplug(0),
        Step::Unplug(1),
        Step::Lose(1, 2),
        Step::Taken(false),
        Step::Plug(0, 0),
    ]);
}

/// Few, since each story draws: `PROPTEST_CASES=<n>` runs more.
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
    fn whatever_happens_to_the_display_its_monitors_are_lit_in_the_end(
        steps in prop::collection::vec(step(), 1..40),
    ) {
        whatever_happens_to_the_display(&steps);
    }
}
