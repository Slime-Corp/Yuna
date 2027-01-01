//! What `yuna_output`'s contract asks of any screen, held by both backends of this crate and by the monitors' one on a
//! played kernel; then what this crate's played one does when it is told to. A backend made later is added to
//! [`benches`].

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use yuna_headless::{PlayedScreens, Player, VirtualScreens};
use yuna_kms::Display;
use yuna_kms::played::{PlayedBuffers, PlayedKernel, PlayedMonitor};
use yuna_output::{Backend, Mode, News, NotShown, RefreshAt, Refused, Screen, Show, Wanted, later};
use yuna_types::{FrameId, OutputId};

const ID: OutputId = OutputId(3);
const START: Duration = Duration::from_secs(100);
const MS: Duration = Duration::from_millis(1);
const CREATION: RefreshAt = RefreshAt { seq: 0, at: START };
/// What a kernel's time may be wrong by: it tells microseconds, the rest cut off, and the rate that it says is rounded to
/// the thousandth of a hertz.
const ROUNDING: Duration = Duration::from_micros(3);

fn mode(rate: f64) -> Mode {
    Mode::new(1920, 1080, rate).expect("a mode")
}

/// A backend to hold to the contract.
struct Bench {
    name: &'static str,
    backend: Box<dyn Backend>,
    /// The time, for a backend that reads it.
    clock: Rc<Cell<Duration>>,
}

/// Every backend.
fn benches() -> [Bench; 3] {
    let clock = Rc::new(Cell::new(START));
    let time = Rc::clone(&clock);
    let monitor = PlayedMonitor::new(1920, 1080, &[60, 240]);
    let (kernel, _) = PlayedKernel::new(1, vec![Some(monitor)], move || time.get());
    let display = Display::on(kernel, Box::new(PlayedBuffers)).expect("a sound card");
    let bench = |name, backend| Bench {
        name,
        backend,
        clock: Rc::clone(&clock),
    };
    [
        bench("virtual", Box::new(VirtualScreens)),
        bench("played", Box::new(PlayedScreens::new().0)),
        bench("monitor", Box::new(display)),
    ]
}

impl Bench {
    /// The core's side of a screen opened at `asked`, or at the nearest mode of the monitor for a backend that has one;
    /// none when it has none such.
    fn open(&mut self, asked: Mode) -> Option<Core> {
        self.clock.set(START);
        let screen = match self.backend.monitors().into_iter().next() {
            None => self.backend.open(ID, asked, START),
            Some(monitor) => {
                let near = |mode: &&Mode| (mode.rate() - asked.rate()).abs() < 1.0;
                let mode = *monitor.modes.iter().find(near)?;
                let wanted = Wanted {
                    monitor: monitor.identity.name,
                    mode,
                };
                asked.vrr_min().is_none().then_some(())?;
                self.backend.open_on(ID, &wanted, START)
            }
        };
        let mut core = Core::new(screen.expect("the screen opens"));
        core.clock = Rc::clone(&self.clock);
        Some(core)
    }
}

fn opened(backend: &mut dyn Backend, mode: Mode) -> Box<dyn Screen> {
    backend.open(ID, mode, START).expect("the screen opens")
}

/// The core's side of a screen: it gives each frame for the soonest refresh it can reach.
struct Core {
    screen: Box<dyn Screen>,
    last: RefreshAt,
    frames: Cell<u64>,
    clock: Rc<Cell<Duration>>,
}

impl Core {
    fn new(screen: Box<dyn Screen>) -> Core {
        Core {
            screen,
            last: CREATION,
            frames: Cell::new(0),
            clock: Rc::default(),
        }
    }

    fn next(&self, now: Duration, tell: bool) -> Show {
        self.frames.set(self.frames.get() + 1);
        Show {
            frame: FrameId(self.frames.get()),
            now,
            ready: now,
            aimed: self.screen.timing().reachable(now, self.last, false),
            last: self.last,
            tell,
        }
    }

    fn show(&mut self, frame: Show) -> Result<RefreshAt, NotShown> {
        self.clock.set(frame.now);
        let promised = self.screen.show(frame)?;
        assert!(promised.seq > self.last.seq, "refreshes never count back");
        assert!(promised.seq >= frame.aimed.seq && promised.at >= frame.ready);
        self.last = promised;
        Ok(promised)
    }

    /// Has a frame shown, given at `now` and again at each refresh while the screen is busy, as it may be for a second.
    fn give(&mut self, now: Duration, tell: bool) -> (Show, RefreshAt) {
        let mut frame = self.next(now, tell);
        loop {
            match self.show(frame) {
                Ok(promised) => return (frame, promised),
                Err(NotShown::Busy) if frame.now < now + 1_000 * MS => {
                    frame.now += self.screen.timing().period();
                    frame.ready = frame.now;
                }
                Err(why) => panic!("a sound screen shows it: {why:?}"),
            }
        }
    }

    fn news(&mut self, now: Duration) -> Option<News> {
        self.clock.set(now);
        let news = self.screen.news(now);
        if let Some(News::Shown { at, .. }) = news {
            self.last = later(self.last, at);
        }
        news
    }
}

/// Each screen says what it is, by a name that is its own, and takes back the mode it was opened at.
#[test]
fn a_screen_says_what_it_is() {
    for mut bench in benches() {
        let monitors = bench.backend.monitors();
        let core = bench.open(mode(60.0)).expect("each has this mode");
        let (identity, name) = (core.screen.identity(), bench.name);
        let mut driven = mode(60.0);
        if let [monitor] = &monitors[..] {
            assert_eq!(
                (identity.name.as_str(), identity),
                ("DP-1", &monitor.identity)
            );
            driven = monitor.modes[0];
        } else {
            assert_eq!(identity.name, "HEADLESS-3", "{name}");
            assert_eq!(identity.serial, "3", "{name}");
        }
        assert_eq!(core.screen.test(driven), Ok(()), "{name}");
        assert_eq!(
            core.screen.next_news(),
            None,
            "{name}: at rest, nothing comes"
        );
    }
}

/// At a fixed rate and under VRR, a screen given a frame each time it can take one promises increasing
/// refreshes, then tells each asked, once, at the refresh promised and not before.
#[test]
fn a_promise_is_kept_and_told_once_to_who_asked() {
    let vrr = mode(240.0).with_vrr(48.0).expect("a range");
    for driven in [mode(240.0), mode(59.94), vrr] {
        for mut bench in benches() {
            let name = bench.name;
            let Some(mut core) = bench.open(driven) else {
                continue;
            };
            let mut now = START;
            for turn in 0..50 {
                let (asked, promised) = core.give(now, true);
                let due = core.screen.next_news().expect("it will tell");
                assert_eq!(core.news(due - Duration::from_nanos(1)), None, "{name}");
                let told = core.news(due);
                let Some(News::Shown { frame, at }) = told else {
                    panic!("{name}: {told:?} instead of a frame shown");
                };
                assert_eq!(frame, asked.frame, "{name}");
                assert!(at.seq >= promised.seq && at.at <= due, "{name}");
                // Only a monitor just lit may show one later: when its first refresh is, the kernel says by a frame.
                if name != "monitor" {
                    assert_eq!((at, due), (promised, promised.at), "{name}");
                } else if turn > 0 {
                    assert_eq!(at.seq, promised.seq);
                    assert!(
                        at.at.abs_diff(promised.at) <= ROUNDING,
                        "{at:?} {promised:?}"
                    );
                }
                assert_eq!(core.news(due), None, "{name}");
                now = due + MS;
                now = core.give(now, false).1.at;
                assert_eq!(core.screen.next_news(), None, "{name}: nobody asked");
            }
        }
    }
}

/// A change of rate keeps what was promised, then counts on from it at the new rate.
#[test]
fn a_change_of_mode_keeps_what_was_promised() {
    for mut bench in benches() {
        let name = bench.name;
        let fast = match bench.backend.monitors().first() {
            Some(monitor) => monitor.modes[1],
            None => mode(240.0),
        };
        let mut core = bench.open(mode(60.0)).expect("each has this mode");
        // One that the kernel tells, so that the next is at a time well known.
        let (_, first) = core.give(START + MS, true);
        core.news(first.at + 100 * MS).expect("it is told");
        let now = first.at + 101 * MS;
        let (asked, promised) = core.give(now, true);
        core.screen.set_mode(fast, now, core.last);
        let due = core.screen.next_news().expect("it is told still");
        assert!(due.abs_diff(promised.at) <= ROUNDING, "{name}");
        let Some(News::Shown { frame, at }) = core.news(due) else {
            panic!("{name}: the frame showed");
        };
        assert_eq!((frame, at.seq), (asked.frame, promised.seq), "{name}");
        let after = core.next(promised.at, false);
        assert_eq!(after.aimed.seq, promised.seq + 1, "{name}");
        assert_eq!(after.aimed.at, promised.at + fast.period(), "{name}");
        let (_, shown) = core.give(promised.at, false);
        assert!(shown.seq > promised.seq, "{name}");
    }
}

fn played(rate: f64) -> (Core, Player) {
    let (mut backend, player) = PlayedScreens::new();
    let core = Core::new(opened(&mut backend, mode(rate)));
    (core, player)
}

/// As the kernel's displays, one frame waits at a time: another is taken once it has shown.
#[test]
fn a_played_screen_is_busy_until_its_frame_shows() {
    let (mut core, _) = played(60.0);
    let asked = core.next(START + MS, false);
    let promised = core.show(asked).expect("it shows");
    let too_soon = core.next(START + 2 * MS, false);
    assert_eq!(core.screen.show(too_soon), Err(NotShown::Busy));
    let in_time = core.next(promised.at, false);
    assert!(core.show(in_time).is_ok());
}

/// What the player asks is done as many times as it asked, and a frame not taken is not told.
#[test]
fn a_played_screen_does_as_it_is_told() {
    let (mut core, player) = played(60.0);
    let refused = |why: &str| Err(NotShown::Refused(Refused(why.to_owned())));
    let now = START + MS;
    let asked = core.next(now, true);
    player.be_busy(ID, 1);
    assert_eq!(core.screen.show(asked), Err(NotShown::Busy));
    player.refuse(ID, 1);
    assert_eq!(
        core.screen.show(asked),
        refused("the kernel refuses the frame")
    );
    player.take_plane(ID, true);
    assert_eq!(core.screen.show(asked), refused("its plane is taken"));
    player.take_plane(ID, false);
    assert_eq!(core.screen.next_news(), None);

    player.be_late(ID, 1);
    let promised = core.show(asked).expect("it shows");
    assert_eq!(core.screen.news(promised.at), None, "it is late");
    let told = core.screen.next_news().expect("it is to be told");
    let Some(News::Shown { frame, at }) = core.screen.news(told) else {
        panic!("a frame showed");
    };
    assert_eq!((frame, at.seq), (asked.frame, promised.seq + 1));
    assert_eq!(player.shown(ID), [(asked.frame, at)]);
}

/// After a frame shown late, of which nobody asked, the next shows at a later refresh, a whole one after it,
/// though the core may give it for the one that the first took.
#[test]
fn a_frame_after_a_late_one_has_a_refresh_of_its_own() {
    let vrr = mode(240.0).with_vrr(48.0).expect("a range");
    for driven in [mode(240.0), vrr] {
        let (mut backend, player) = PlayedScreens::new();
        let mut core = Core::new(opened(&mut backend, driven));
        player.be_late(ID, 1);
        let promised = core.show(core.next(START + MS, false)).expect("it shows");
        let [(_, late)] = player.shown(ID)[..] else {
            panic!("one frame");
        };
        assert_eq!(late.seq, promised.seq + 1);
        let next = core.next(late.at, false);
        let next = core.show(next).expect("it shows");
        assert!(next.seq > late.seq, "{next:?} after {late:?}");
        assert!(
            next.at >= late.at + driven.period(),
            "{next:?} after {late:?}"
        );
    }
}

/// A mode the monitor does not have is refused, for a screen open or not.
#[test]
fn a_played_monitor_refuses_modes() {
    let (mut backend, player) = PlayedScreens::new();
    let screen = opened(&mut backend, mode(60.0));
    player.refuse_modes(true);
    assert!(screen.test(mode(144.0)).is_err());
    assert!(backend.open(OutputId(4), mode(60.0), START).is_err());
    player.refuse_modes(false);
    assert_eq!(screen.test(mode(144.0)), Ok(()));
}

/// Unplugged, a screen wakes the core, says so once, and takes nothing more; another goes on.
#[test]
fn an_unplugged_screen_wakes_the_core_and_says_so_once() {
    let (mut backend, player) = PlayedScreens::new();
    let woken = Arc::new(AtomicU32::new(0));
    let wakes = Arc::clone(&woken);
    backend.start(Box::new(move || {
        wakes.fetch_add(1, Ordering::Relaxed);
    }));
    let mut core = Core::new(opened(&mut backend, mode(60.0)));
    let mut other = backend
        .open(OutputId(4), mode(60.0), START)
        .expect("one more");
    let asked = core.next(START + MS, true);
    core.show(asked).expect("it shows");
    player.unplug(ID);
    assert_eq!(woken.load(Ordering::Relaxed), 1);
    assert_eq!(core.screen.news(START + 2 * MS), Some(News::Lost));
    assert_eq!(core.screen.news(START + 100 * MS), None, "nor its frame");
    let more = core.next(START + 100 * MS, false);
    assert!(matches!(core.screen.show(more), Err(NotShown::Refused(_))));
    assert_eq!(other.news(START + 100 * MS), None);
}
