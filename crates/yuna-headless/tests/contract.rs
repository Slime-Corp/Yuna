//! What `yuna_output`'s contract asks of any screen, held by both backends of this crate; then what the
//! played one does when it is told to. A backend made later is added to [`backends`].

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use yuna_headless::{PlayedScreens, Player, VirtualScreens};
use yuna_output::{Backend, Mode, News, NotShown, RefreshAt, Refused, Screen, Show};
use yuna_types::{FrameId, OutputId};

const ID: OutputId = OutputId(3);
const START: Duration = Duration::from_secs(100);
const MS: Duration = Duration::from_millis(1);
const CREATION: RefreshAt = RefreshAt { seq: 0, at: START };

fn mode(rate: f64) -> Mode {
    Mode::new(1920, 1080, rate).expect("a mode")
}

/// Every backend, by its name.
fn backends() -> [(&'static str, Box<dyn Backend>); 2] {
    [
        ("virtual", Box::new(VirtualScreens)),
        ("played", Box::new(PlayedScreens::new().0)),
    ]
}

fn opened(backend: &mut dyn Backend, mode: Mode) -> Box<dyn Screen> {
    backend.open(ID, mode, START).expect("the screen opens")
}

/// The core's side of a screen: it gives each frame for the soonest refresh it can reach.
struct Core {
    screen: Box<dyn Screen>,
    last: RefreshAt,
    frames: Cell<u64>,
}

impl Core {
    fn new(screen: Box<dyn Screen>) -> Core {
        Core {
            screen,
            last: CREATION,
            frames: Cell::new(0),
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
        let promised = self.screen.show(frame)?;
        assert!(promised.seq > self.last.seq, "refreshes never count back");
        assert!(promised.seq >= frame.aimed.seq && promised.at >= frame.ready);
        self.last = promised;
        Ok(promised)
    }
}

/// Each screen says what it is, named after its output, and takes back the mode it was opened at.
#[test]
fn a_screen_says_what_it_is() {
    for (name, mut backend) in backends() {
        let screen = opened(&mut *backend, mode(60.0));
        let identity = screen.identity();
        assert_eq!(identity.name, "HEADLESS-3", "{name}");
        assert_eq!(identity.serial, "3", "{name}");
        assert_eq!(screen.test(mode(60.0)), Ok(()), "{name}");
        assert_eq!(screen.next_news(), None, "{name}: at rest, nothing comes");
    }
}

/// At a fixed rate and under VRR, a screen given a frame each time it can take one promises increasing
/// refreshes, then tells each asked, once, at the refresh promised and not before.
#[test]
fn a_promise_is_kept_and_told_once_to_who_asked() {
    let vrr = mode(240.0).with_vrr(48.0).expect("a range");
    for driven in [mode(240.0), mode(59.94), vrr] {
        for (name, mut backend) in backends() {
            let mut core = Core::new(opened(&mut *backend, driven));
            let mut now = START;
            for _ in 0..50 {
                let asked = core.next(now, true);
                let promised = core.show(asked).expect("a sound screen shows it");
                assert_eq!(core.screen.next_news(), Some(promised.at), "{name}");
                let just_before = promised.at - Duration::from_nanos(1);
                assert_eq!(core.screen.news(just_before), None, "{name}");
                let shown = News::Shown {
                    frame: asked.frame,
                    at: promised,
                };
                assert_eq!(core.screen.news(promised.at), Some(shown), "{name}");
                assert_eq!(core.screen.news(promised.at), None, "{name}");
                now = promised.at + MS;
                let unasked = core.next(now, false);
                now = core.show(unasked).expect("it shows").at;
                assert_eq!(core.screen.next_news(), None, "{name}: nobody asked");
            }
        }
    }
}

/// A change of rate keeps what was promised, then counts on from it at the new rate.
#[test]
fn a_change_of_mode_keeps_what_was_promised() {
    for (name, mut backend) in backends() {
        let mut core = Core::new(opened(&mut *backend, mode(60.0)));
        let asked = core.next(START + MS, true);
        let promised = core.show(asked).expect("it shows");
        let now = START + 2 * MS;
        core.screen.set_mode(mode(240.0), now, core.last);
        assert_eq!(core.screen.next_news(), Some(promised.at), "{name}");
        let after = core.next(promised.at, false);
        assert_eq!(after.aimed.seq, promised.seq + 1, "{name}");
        assert_eq!(after.aimed.at, promised.at + mode(240.0).period(), "{name}");
        assert_eq!(core.show(after), Ok(after.aimed), "{name}");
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
