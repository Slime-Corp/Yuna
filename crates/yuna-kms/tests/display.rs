//! What [`Display`] does of a card, on the played kernel: what goes wrong with a monitor, and what stays afterwards.
//!
//! What any screen owes the core is in `crates/yuna-headless/tests/contract.rs`, which runs on it too.

use std::cell::Cell;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use yuna_kms::played::{PlayedBuffers, PlayedKernel, PlayedMonitor, Player, Unreadable};
use yuna_kms::uapi::DRM_MODE_FLAG_INTERLACE;
use yuna_kms::{Buffer, Buffers, Crtcs, Display, Hotplugs};
use yuna_output::{
    Backend, Changed, Mode, News, NotShown, RefreshAt, Refused, Screen, Show, Wanted, later,
};
use yuna_types::{FrameId, OutputId};

const MS: Duration = Duration::from_millis(1);
const SECOND: Duration = Duration::from_secs(1);

/// A card, its display and the core's side of it.
struct Bench {
    display: Display<PlayedKernel>,
    player: Player,
    clock: Rc<Cell<Duration>>,
    woken: Arc<AtomicU32>,
    /// Whether no buffer can be made.
    is_out_of_memory: Rc<Cell<bool>>,
}

/// The played buffers, while there is memory.
#[derive(Debug)]
struct Memory {
    is_out: Rc<Cell<bool>>,
}

impl Buffers for Memory {
    fn make(&mut self, size: (u32, u32)) -> Result<Buffer, Refused> {
        if self.is_out.get() {
            return Err(Refused("no memory is left".to_owned()));
        }
        PlayedBuffers.make(size)
    }
}

/// A screen opened, as the core holds it.
struct Opened {
    screen: Box<dyn Screen>,
    last: RefreshAt,
    frame: u64,
}

fn monitor(rates: &[u32]) -> Option<PlayedMonitor> {
    Some(PlayedMonitor::new(1920, 1080, rates))
}

impl Bench {
    /// A card of as many CRTCs as `plugged` has connectors.
    fn new(plugged: Vec<Option<PlayedMonitor>>) -> Bench {
        Bench::with_crtcs(plugged.len(), plugged)
    }

    fn with_crtcs(crtcs: usize, plugged: Vec<Option<PlayedMonitor>>) -> Bench {
        let clock = Rc::new(Cell::new(100 * SECOND));
        let time = Rc::clone(&clock);
        let (kernel, player) = PlayedKernel::new(crtcs, plugged, move || time.get());
        let is_out_of_memory = Rc::new(Cell::new(false));
        let memory = Memory {
            is_out: Rc::clone(&is_out_of_memory),
        };
        let mut display = Display::on(kernel, Box::new(memory)).expect("a sound card");
        let woken = Arc::new(AtomicU32::new(0));
        let wakes = Arc::clone(&woken);
        display.start(Box::new(move || {
            wakes.fetch_add(1, Ordering::Relaxed);
        }));
        Bench {
            display,
            player,
            clock,
            woken,
            is_out_of_memory,
        }
    }

    fn now(&self) -> Duration {
        self.clock.get()
    }

    fn pass(&self, time: Duration) {
        self.clock.set(self.clock.get() + time);
    }

    /// How many times the core was woken since the last call.
    fn woken(&self) -> u32 {
        self.woken.swap(0, Ordering::Relaxed)
    }

    /// Every monitor, each at the mode of its list at `place`.
    fn wanted(&mut self, place: usize) -> Vec<Wanted> {
        let monitors = self.display.monitors().into_iter();
        let wanted = monitors.map(|monitor| Wanted {
            mode: monitor.modes[place.min(monitor.modes.len() - 1)],
            monitor: monitor.identity.name,
        });
        wanted.collect()
    }

    fn try_open(&mut self, id: u64, wanted: &Wanted) -> Result<Opened, String> {
        let now = self.now();
        let screen = self.display.open_on(OutputId(id), wanted, now);
        let screen = screen.map_err(|why| why.0)?;
        Ok(Opened {
            screen,
            last: RefreshAt { seq: 0, at: now },
            frame: 0,
        })
    }

    /// Opens every monitor at its preferred mode, and has each show a frame.
    fn open_all(&mut self) -> Vec<Opened> {
        let wanted = self.wanted(0);
        let mut all: Vec<Opened> = (1..)
            .zip(&wanted)
            .map(|(id, wanted)| self.try_open(id, wanted).expect("it opens"))
            .collect();
        for opened in &mut all {
            self.show(opened);
        }
        self.woken();
        all
    }

    /// Gives `opened` a frame, again at each refresh while it is busy, and hears that it showed.
    fn show(&self, opened: &mut Opened) -> RefreshAt {
        let asked = self.give(opened, true).expect("it takes the frame");
        let due = opened.screen.next_news().expect("it will tell");
        self.clock.set(due.max(self.now()));
        let Some(News::Shown { frame, at }) = opened.screen.news(self.now()) else {
            panic!("the frame showed");
        };
        assert_eq!(frame, FrameId(opened.frame));
        assert!(at.seq >= asked.seq);
        opened.last = later(opened.last, at);
        at
    }

    /// Gives `opened` a frame, again at each refresh while it is busy, for a second at most, as the core does.
    fn give(&self, opened: &mut Opened, tell: bool) -> Result<RefreshAt, NotShown> {
        opened.frame += 1;
        let since = self.now();
        loop {
            let now = self.now();
            let given = opened.screen.show(Show {
                frame: FrameId(opened.frame),
                now,
                ready: now,
                aimed: opened.screen.timing().reachable(now, opened.last, false),
                last: opened.last,
                tell,
            });
            if given == Err(NotShown::Busy) && now < since + SECOND {
                self.pass(opened.screen.timing().period());
                continue;
            }
            if let Ok(promised) = &given {
                assert!(promised.seq > opened.last.seq && promised.at > now);
                opened.last = *promised;
            }
            return given;
        }
    }
}

fn is_refused(given: Result<RefreshAt, NotShown>) -> bool {
    matches!(given, Err(NotShown::Refused(_)))
}

/// What another program left, on the objects that Yuna uses and on the others, is gone at the first commit.
#[test]
fn what_another_program_left_is_gone_at_the_first_commit() {
    let plugged = || vec![monitor(&[240, 60]), None, monitor(&[60])];
    let (mut fresh, mut messed) = (Bench::new(plugged()), Bench::new(plugged()));
    let untouched = messed.player.state();
    messed.player.leave_behind();
    let left = messed.player.state();
    let same = untouched.iter().filter(|(key, value)| left[key] == **value);
    let same: Vec<&str> = same.map(|((_, name), _)| name.as_str()).collect();
    let set = [
        "rotation",
        "alpha",
        "GAMMA_LUT",
        "COLOR_PIPELINE",
        "VRR_ENABLED",
        "color format",
    ];
    assert!(set.iter().all(|name| !same.contains(name)), "{same:?}");

    let wanted = fresh.wanted(0);
    assert_eq!(messed.wanted(0), wanted);
    let _on = fresh.try_open(1, &wanted[0]).expect("it opens");
    let _on_too = messed.try_open(1, &wanted[0]).expect("it opens");
    assert_eq!(messed.player.state(), fresh.player.state());
}

/// So is what one left that had the display for a while; a monitor says once that it is back, and no frame failed.
#[test]
fn a_display_taken_back_then_given_again() {
    let mut bench = Bench::new(vec![monitor(&[60]), monitor(&[240])]);
    let mut all = bench.open_all();
    let ours = bench.player.state();
    bench.player.take_back(true);
    for opened in &mut all {
        assert_eq!(bench.give(opened, true), Err(NotShown::Away));
        assert_eq!(opened.screen.next_news(), None, "nothing wakes meanwhile");
    }
    bench.player.leave_behind();
    bench.pass(5 * SECOND);
    bench.player.take_back(false);
    assert_eq!(bench.give(&mut all[0], false), Err(NotShown::Away));
    assert_eq!(bench.woken(), 0);
    assert_eq!(bench.display.changed(), None);
    bench.display.come_back();
    assert!(bench.woken() > 0);
    assert_eq!(
        bench.display.changed(),
        Some(Changed::Anew),
        "one may have been refused meanwhile"
    );
    assert_eq!(bench.player.state(), ours);
    for opened in &mut all {
        let now = bench.now();
        assert_eq!(opened.screen.news(now), Some(News::Back));
        assert_eq!(opened.screen.news(now), None);
        bench.show(opened);
    }
}

/// A monitor lit again refreshes at other times than before: they are learnt by its first frame, whoever asks.
#[test]
fn a_monitor_lit_again_has_its_refreshes_learnt_again() {
    let mut bench = Bench::new(vec![monitor(&[60])]);
    let mut all = bench.open_all();
    bench.player.take_back(true);
    assert_eq!(bench.give(&mut all[0], false), Err(NotShown::Away));
    bench.player.leave_behind();
    bench.player.take_back(false);
    bench.display.come_back();
    assert_eq!(all[0].screen.news(bench.now()), Some(News::Back));
    bench.give(&mut all[0], false).expect("it takes the frame");
    bench.pass(100 * MS);
    let promised = bench.give(&mut all[0], false).expect("it takes the frame");
    let shown = bench.player.shown("DP-1");
    let (at, _) = shown.last().expect("a frame showed");
    assert!(at.abs_diff(promised.at) < Duration::from_micros(15));
}

/// A frame given before the display was taken, whose flip never comes, is told as failed, and the monitor goes on.
#[test]
fn a_display_taken_with_a_frame_under_way() {
    let mut bench = Bench::new(vec![monitor(&[60])]);
    let mut all = bench.open_all();
    bench.player.lose("DP-1", 1);
    bench.give(&mut all[0], true).expect("it takes the frame");
    bench.player.take_back(true);
    assert_eq!(bench.give(&mut all[0], false), Err(NotShown::Away));
    bench.player.take_back(false);
    bench.display.come_back();
    bench.pass(SECOND);
    let frame = FrameId(2);
    let now = bench.now();
    assert_eq!(all[0].screen.news(now), Some(News::Failed { frame }));
    assert_eq!(all[0].screen.news(now), Some(News::Back));
    bench.show(&mut all[0]);
}

/// Back, the display may drive less than before: what fits is lit, and the others have their frames refused until it takes
/// them too.
#[test]
fn a_display_that_is_back_with_room_for_less() {
    let mut bench = Bench::new(vec![monitor(&[240]), monitor(&[240]), monitor(&[60])]);
    let wanted = bench.wanted(0);
    let mut all = bench.open_all();
    bench.player.take_back(true);
    assert_eq!(bench.give(&mut all[0], false), Err(NotShown::Away));
    bench.player.leave_behind();
    let pixels = |rate: u64| 2_080 * 1_120 * rate / 1_000;
    bench.player.give_at_most(Some(pixels(300)));
    bench.player.take_back(false);
    bench.display.come_back();
    for opened in &mut all {
        assert_eq!(opened.screen.news(bench.now()), Some(News::Back));
    }
    bench.show(&mut all[0]);
    assert!(is_refused(bench.give(&mut all[1], false)));
    bench.show(&mut all[2]);
    // The one left dark counts for nothing beside the others, open or to come.
    assert_eq!(all[2].screen.test(wanted[2].mode), Ok(()));
    drop(all.remove(2));
    assert_eq!(
        bench.display.fitting(wanted[2..].to_vec(), &[]),
        wanted[2..]
    );
    bench.player.give_at_most(None);
    bench.show(&mut all[1]);
}

/// The bar's scenario: a monitor is unplugged, and another changes mode before anything was heard of it.
#[test]
fn a_monitor_unplugged_while_another_changes_mode() {
    let mut bench = Bench::new(vec![monitor(&[60]), monitor(&[240, 60])]);
    let mut all = bench.open_all();
    let mode = bench.wanted(1)[1].mode;
    bench.player.unplug("DP-1");
    assert_eq!(all[1].screen.test(mode), Ok(()));
    let (now, last) = (bench.now(), all[1].last);
    all[1].screen.set_mode(mode, now, last);
    bench.show(&mut all[1]);
    assert_eq!(all[1].screen.timing().period(), mode.period());

    bench.display.look_again();
    assert!(bench.woken() > 0);
    assert_eq!(all[0].screen.news(bench.now()), Some(News::Lost));
    assert_eq!(all[0].screen.news(bench.now()), None);
    assert!(is_refused(bench.give(&mut all[0], false)));
    drop(all.remove(0));
    bench.show(&mut all[0]);
    assert_eq!(bench.player.held(), (0, 0, 1));
    // Plugged in again, it is driven as any other.
    bench.player.plug("DP-1", monitor(&[60]).expect("one"));
    let wanted = bench.wanted(0);
    let mut again = bench.try_open(3, &wanted[0]).expect("it opens");
    bench.show(&mut again);
    bench.show(&mut all[0]);
}

/// A monitor that left while another program had the display does not keep the others dark.
#[test]
fn a_monitor_gone_while_the_display_was_another_s() {
    let mut bench = Bench::new(vec![monitor(&[60]), monitor(&[60])]);
    let mut all = bench.open_all();
    bench.player.take_back(true);
    assert_eq!(bench.give(&mut all[1], false), Err(NotShown::Away));
    bench.player.unplug("DP-1");
    bench.player.leave_behind();
    bench.player.take_back(false);
    bench.display.come_back();
    assert_eq!(all[0].screen.news(bench.now()), Some(News::Lost));
    assert_eq!(all[1].screen.news(bench.now()), Some(News::Back));
    bench.show(&mut all[1]);
}

/// A mode that the monitor lacks, or that the kernel refuses, is refused when it is asked; one refused once it is set
/// has the frames refused, until the kernel takes it.
#[test]
fn a_mode_that_the_kernel_refuses() {
    let mut bench = Bench::new(vec![monitor(&[60, 240])]);
    let mut all = bench.open_all();
    let fast = bench.wanted(1)[0].mode;
    let none_such = Mode::new(1920, 1080, 75.0).expect("a mode");
    assert!(all[0].screen.test(none_such).is_err());
    bench.player.give_at_most(Some(200_000));
    assert!(all[0].screen.test(fast).is_err());
    bench.show(&mut all[0]);

    let (now, last) = (bench.now(), all[0].last);
    all[0].screen.set_mode(fast, now, last);
    // Its old mode would take from the others what they may ask for.
    let active = (30, "ACTIVE".to_owned());
    assert_eq!(bench.player.state()[&active], 0u64.to_le_bytes(), "dark");
    assert!(is_refused(bench.give(&mut all[0], false)));
    bench.pass(SECOND);
    assert!(is_refused(bench.give(&mut all[0], false)));
    bench.player.give_at_most(None);
    bench.show(&mut all[0]);
    assert_eq!(bench.player.held(), (0, 0, 1));
}

/// A mode whose picture cannot be made is refused as one that the kernel refuses: the frames are, until it can.
#[test]
fn a_mode_without_memory_for_its_picture() {
    let mut two_sizes = PlayedMonitor::new(1920, 1080, &[60]);
    let small = PlayedMonitor::new(1280, 720, &[240]);
    two_sizes.modes.extend(small.modes);
    let mut bench = Bench::new(vec![Some(two_sizes), monitor(&[60])]);
    let mut all = bench.open_all();
    let fast = bench.wanted(1)[0].mode;
    bench.is_out_of_memory.set(true);
    assert!(all[0].screen.test(fast).is_err());
    let (now, last) = (bench.now(), all[0].last);
    all[0].screen.set_mode(fast, now, last);
    assert!(is_refused(bench.give(&mut all[0], false)));
    // Nor is it taken for lit when all are lit again.
    bench.display.come_back();
    assert!(is_refused(bench.give(&mut all[0], false)));
    bench.is_out_of_memory.set(false);
    bench.show(&mut all[0]);
    bench.show(&mut all[1]);
    let shown = bench.player.shown("DP-1");
    let (before, _) = shown[shown.len() - 1];
    bench.show(&mut all[0]);
    let (after, _) = *bench.player.shown("DP-1").last().expect("a frame");
    assert!(after - before < 100 * MS, "it shows at the new rate");
    assert_eq!(bench.player.held(), (0, 0, 2));
}

/// A change of one monitor leaves the others as they are: none shows a frame for it.
#[test]
fn a_change_of_one_monitor_leaves_the_others_alone() {
    let mut bench = Bench::new(vec![monitor(&[60, 240]), monitor(&[60])]);
    let mut all = bench.open_all();
    let before = bench.player.shown("DP-2").len();
    let fast = bench.wanted(1)[0].mode;
    let (now, last) = (bench.now(), all[0].last);
    all[0].screen.set_mode(fast, now, last);
    bench.show(&mut all[0]);
    drop(all.remove(0));
    assert_eq!(bench.player.shown("DP-2").len(), before);
}

/// A headset is no desktop's, and an interlaced mode none of Yuna's.
#[test]
fn a_headset_and_interlaced_modes_are_not_driven() {
    let headset = PlayedMonitor {
        is_headset: true,
        ..PlayedMonitor::new(2160, 2160, &[90])
    };
    let mut old = PlayedMonitor::new(1920, 1080, &[50, 60]);
    old.modes[0].flags |= DRM_MODE_FLAG_INTERLACE;
    let mut bench = Bench::new(vec![Some(headset), Some(old)]);
    let monitors = bench.display.monitors();
    assert_eq!(monitors.len(), 1);
    assert_eq!(monitors[0].identity.name, "DP-2");
    let sixty = Mode::new(1920, 1080, 60.0).expect("a mode");
    assert_eq!(monitors[0].modes, [sixty]);
}

/// What does not fit at once is asked less of: the modes wanted, then near 60 Hz, then fewer monitors.
#[test]
fn a_set_that_does_not_fit_goes_down_the_ladder() {
    let mut bench = Bench::new(vec![monitor(&[240, 144, 60]), monitor(&[240, 60])]);
    let (fast, slow) = (bench.wanted(0), bench.wanted(2));
    let pixels = |rate: u64| 2_080 * 1_120 * rate / 1_000;
    let both = bench.display.fitting(fast.clone(), &[]);
    assert_eq!(both, fast);
    bench.player.give_at_most(Some(pixels(300)));
    let less = bench.display.fitting(fast.clone(), &[]);
    assert_eq!(less, slow);
    bench.player.give_at_most(Some(pixels(240)));
    let less = bench
        .display
        .fitting(vec![fast[0].clone(), slow[1].clone()], &[]);
    assert_eq!(less, slow);
    bench.player.give_at_most(Some(pixels(100)));
    let less = bench.display.fitting(fast.clone(), &[]);
    assert_eq!(less, slow[..1]);
    bench.player.give_at_most(Some(pixels(10)));
    assert_eq!(bench.display.fitting(fast.clone(), &[]), []);
    assert_eq!(bench.player.held(), (0, 0, 0));

    // One that is driven already stays as it is.
    bench.player.give_at_most(Some(pixels(300)));
    let mut first = bench.try_open(1, &fast[0]).expect("it opens");
    assert_eq!(bench.display.fitting(fast[1..].to_vec(), &[]), slow[1..]);
    let mut second = bench.try_open(2, &slow[1]).expect("it opens");
    bench.show(&mut first);
    bench.show(&mut second);
}

/// A monitor refused as it is driven is dark, and the core is told to ask what it can have instead, its own CRTC
/// included; not while another program has the display.
#[test]
fn a_dark_monitor_is_asked_what_it_can_have() {
    let mut bench = Bench::new(vec![monitor(&[240, 60]), monitor(&[240, 60])]);
    let (fast, slow) = (bench.wanted(0), bench.wanted(1));
    let mut all = bench.open_all();
    assert_eq!(bench.display.changed(), None);
    bench.player.give_at_most(Some(2_080 * 1_120 * 300 / 1_000));
    bench.player.break_link("DP-1");
    bench.display.look_again();
    assert!(bench.woken() > 0);
    let are_dark = [all[0].screen.is_dark(), all[1].screen.is_dark()];
    assert_eq!(are_dark, [false, true]);

    bench.player.take_back(true);
    assert_eq!(bench.give(&mut all[0], false), Err(NotShown::Away));
    assert!(!all[1].screen.is_dark(), "nothing is known of it");
    assert_eq!(bench.display.changed(), None);
    bench.player.take_back(false);
    bench.display.come_back();
    assert_eq!(bench.display.changed(), Some(Changed::Anew));
    assert_eq!(bench.display.changed(), None, "it is told once");

    assert!(all[1].screen.is_dark());
    assert_eq!(bench.display.fitting(fast[1..].to_vec(), &[]), slow[1..]);
    let (now, last) = (bench.now(), all[1].last);
    all[1].screen.set_mode(slow[1].mode, now, last);
    assert!(!all[1].screen.is_dark());
    bench.show(&mut all[0]);
    bench.show(&mut all[1]);
    assert!(
        bench.try_open(3, &slow[1]).is_err(),
        "it has an output already"
    );
}

/// The monitors of outputs that leave count for nothing in what fits: neither what they take of the card, nor their CRTC.
#[test]
fn what_leaves_gives_its_place() {
    for crtcs in [1, 2] {
        let plugged = vec![monitor(&[240, 60]), monitor(&[240, 60])];
        let mut bench = Bench::with_crtcs(crtcs, plugged);
        if crtcs == 2 {
            bench.player.reach_only("DP-2", Crtcs(0b10));
        }
        let fast = bench.wanted(0);
        let first = bench.try_open(1, &fast[0]).expect("it opens");
        bench.player.give_at_most(Some(2_080 * 1_120 * 250 / 1_000));
        assert_eq!(bench.display.fitting(fast[1..].to_vec(), &[]), []);
        let leaving = [OutputId(1)];
        let fits = bench.display.fitting(fast[1..].to_vec(), &leaving);
        assert_eq!(fits, fast[1..]);
        drop(first);
        let mut second = bench.try_open(2, &fast[1]).expect("it opens");
        bench.show(&mut second);
    }
}

/// A monitor refused as it opens is told by the answer alone, or the core would ask the same without end; what happened to
/// another meanwhile is told.
#[test]
fn a_monitor_refused_as_it_opens() {
    let plugged = vec![monitor(&[240]), monitor(&[60])];
    let mut bench = Bench::new(plugged);
    let wanted = bench.wanted(0);
    let mut first = bench.try_open(1, &wanted[0]).expect("it opens");
    bench.player.refuse(1);
    assert!(bench.try_open(2, &wanted[1]).is_err());
    assert_eq!(bench.display.changed(), None);
    bench.show(&mut first);

    let second = bench.try_open(2, &wanted[1]).expect("it opens");
    // Not turned off: the next commit sets everything again, and the card takes the first monitor no more.
    bench.player.refuse(1);
    drop(second);
    bench.player.give_at_most(Some(1));
    assert!(bench.try_open(3, &wanted[1]).is_err());
    assert!(first.screen.is_dark());
    assert_eq!(bench.display.changed(), Some(Changed::Refused));
}

/// A card that does not say what its connectors are, or what one has, says nothing of a monitor that left.
#[test]
fn a_card_that_is_not_read_loses_no_monitor() {
    // What it says does not matter: the kernel has a blob to read.
    let mut bench = Bench::new(vec![monitor(&[60]).map(|it| it.with_edid(vec![0; 128]))]);
    let mut all = bench.open_all();
    let unreadable = [Unreadable::Card, Unreadable::Connectors, Unreadable::Edids];
    for unreadable in unreadable {
        bench.player.be_unreadable(Some(unreadable));
        bench.display.look_again();
        assert_eq!(all[0].screen.news(bench.now()), None, "{unreadable:?}");
        bench.player.be_unreadable(None);
        bench.show(&mut all[0]);
    }
}

/// Another rate leaves the picture where it is; another size needs another.
#[test]
fn a_monitor_keeps_its_picture_at_another_rate() {
    let mut bench = Bench::new(vec![monitor(&[240, 60])]);
    let slow = bench.wanted(1)[0].mode;
    let mut all = bench.open_all();
    let before = bench.player.shown("DP-1").last().expect("a picture").1;
    let (now, last) = (bench.now(), all[0].last);
    all[0].screen.set_mode(slow, now, last);
    bench.show(&mut all[0]);
    let after = bench.player.shown("DP-1").last().expect("a picture").1;
    assert_eq!(after, before);
}

/// A card with fewer CRTCs than monitors drives as many as it can, and says so of the others.
#[test]
fn a_monitor_too_many_stays_dark() {
    let plugged = vec![monitor(&[60]), monitor(&[60]), monitor(&[60])];
    let mut bench = Bench::with_crtcs(2, plugged);
    let wanted = bench.wanted(0);
    assert_eq!(bench.display.fitting(wanted.clone(), &[]), wanted[..2]);
    let first = bench.try_open(1, &wanted[0]).expect("it opens");
    let _second = bench.try_open(2, &wanted[1]).expect("it opens");
    assert!(bench.try_open(3, &wanted[2]).is_err());
    assert!(bench.try_open(3, &wanted[1]).is_err(), "driven already");
    drop(first);
    assert!(bench.try_open(3, &wanted[1]).is_err(), "driven already");
    let mut third = bench.try_open(3, &wanted[2]).expect("a CRTC is free");
    bench.show(&mut third);
}

/// A monitor that one CRTC alone can drive has it, though another was opened first.
#[test]
fn each_monitor_has_a_crtc_that_can_drive_it() {
    let mut bench = Bench::new(vec![monitor(&[60]), monitor(&[60])]);
    bench.player.reach_only("DP-2", Crtcs(0b01));
    let wanted = bench.wanted(0);
    assert_eq!(bench.display.fitting(wanted.clone(), &[]), wanted);
    for opened in &mut bench.open_all() {
        bench.show(opened);
    }
    bench.player.reach_only("DP-1", Crtcs(0b01));
    assert_eq!(bench.display.fitting(wanted.clone(), &[]), wanted[..1]);
}

/// A flip that never comes is told after a second. The kernel would be busy for ever: the next frames have it give the
/// flip up, and the monitor goes on. So it does when nobody asked for the flip.
#[test]
fn a_flip_that_never_comes() {
    let mut bench = Bench::new(vec![monitor(&[240])]);
    let mut all = bench.open_all();
    bench.player.lose("DP-1", 1);
    let given = bench.now();
    bench.give(&mut all[0], true).expect("it takes the frame");
    assert_eq!(all[0].screen.next_news(), Some(given + SECOND));
    bench.clock.set(given + SECOND - MS);
    assert_eq!(all[0].screen.news(bench.now()), None);
    bench.clock.set(given + SECOND);
    let frame = FrameId(2);
    let now = bench.now();
    assert_eq!(all[0].screen.news(now), Some(News::Failed { frame }));
    assert_eq!(all[0].screen.news(now), None);
    assert_eq!(all[0].screen.next_news(), None);
    bench.show(&mut all[0]);

    bench.player.lose("DP-1", 1);
    bench.give(&mut all[0], false).expect("it takes the frame");
    assert_eq!(bench.give(&mut all[0], false), Err(NotShown::Busy));
    bench.show(&mut all[0]);
}

/// A kernel busy for a moment after a long rest is not taken for stuck: the monitor's state is set once for a change of mode.
#[test]
fn a_kernel_busy_after_a_rest_is_not_stuck() {
    let mut bench = Bench::new(vec![monitor(&[60, 240])]);
    let mut all = bench.open_all();
    let fast = bench.wanted(1)[0].mode;
    bench.pass(10 * SECOND);
    let before = bench.player.shown("DP-1").len();
    let (now, last) = (bench.now(), all[0].last);
    all[0].screen.set_mode(fast, now, last);
    bench.show(&mut all[0]);
    // The black picture of the new mode, then the frame.
    assert_eq!(bench.player.shown("DP-1").len(), before + 2);
}

/// A frame refused once: the next one sets the monitor's whole state again, in case it is not what Yuna thinks.
#[test]
fn a_frame_refused_then_taken() {
    let mut bench = Bench::new(vec![monitor(&[240])]);
    let mut all = bench.open_all();
    let (connector, crtc, plane) = (10, 30, 40);
    let of_the_monitor = |bench: &Bench| {
        let mut state = bench.player.state();
        state.retain(|(object, _), _| [connector, crtc, plane].contains(object));
        state
    };
    let sound = of_the_monitor(&bench);
    bench.player.leave_behind();
    bench.player.refuse(1);
    assert!(is_refused(bench.give(&mut all[0], true)));
    assert_eq!(all[0].screen.next_news(), None);
    assert_ne!(of_the_monitor(&bench), sound);
    bench.show(&mut all[0]);
    assert_eq!(of_the_monitor(&bench), sound);
}

/// A frame drawn for a later refresh than the next waits for it: the kernel would show it at once.
#[test]
fn a_frame_given_early_waits_for_its_refresh() {
    let mut bench = Bench::new(vec![monitor(&[60])]);
    let mut all = bench.open_all();
    let opened = &mut all[0];
    bench.pass(MS);
    let now = bench.now();
    let period = opened.screen.timing().period();
    let next = opened.screen.timing().reachable(now, opened.last, false);
    let aimed = RefreshAt {
        seq: next.seq + 1,
        at: next.at + period,
    };
    let frame = |now: Duration| Show {
        frame: FrameId(9),
        now,
        ready: now,
        aimed,
        last: opened.last,
        tell: false,
    };
    let (early, in_time) = (frame(now), frame(now + period));
    assert_eq!(opened.screen.show(early), Err(NotShown::Busy));
    bench.pass(period);
    let promised = opened.screen.show(in_time).expect("it takes the frame");
    assert_eq!(promised.seq, aimed.seq);
}

/// While nobody asks when its frames show, a monitor's refreshes are still foreseen as the kernel has them: a rate is known
/// to the thousandth of a hertz alone, and would be wrong by more each second.
#[test]
fn refreshes_nobody_asks_of_are_foreseen_still() {
    // Its clock counts whole kilohertz: 74.9995 Hz.
    let mut bench = Bench::new(vec![Some(PlayedMonitor::new(1366, 768, &[75]))]);
    let mut all = bench.open_all();
    for _ in 0..750 {
        let promised = bench.give(&mut all[0], false).expect("it takes the frame");
        bench.clock.set(promised.at + MS);
    }
    let shown = bench.player.shown("DP-1");
    let (at, _) = shown.last().expect("a frame showed");
    let off = at.abs_diff(all[0].last.at);
    assert!(off < Duration::from_micros(15), "{off:?}");
}

/// A monitor whose link failed is lit again, when the kernel says that something changed.
#[test]
fn a_link_that_failed_is_made_again() {
    let mut bench = Bench::new(vec![monitor(&[60]), monitor(&[60])]);
    let mut all = bench.open_all();
    let sound = bench.player.state();
    bench.player.break_link("DP-2");
    assert_ne!(bench.player.state(), sound);
    bench.display.look_again();
    assert_eq!(bench.player.state(), sound);
    bench.show(&mut all[0]);
    bench.show(&mut all[1]);
}

/// A monitor's flips that were read for another's sake are told still: the core is woken for them.
#[test]
fn a_flip_read_by_another_screen_is_told() {
    let mut bench = Bench::new(vec![monitor(&[60]), monitor(&[60])]);
    let mut all = bench.open_all();
    bench.give(&mut all[0], true).expect("it takes the frame");
    bench.pass(100 * MS);
    bench.woken();
    bench.give(&mut all[1], false).expect("it takes the frame");
    assert_eq!(bench.woken(), 1);
    let told = all[0].screen.news(bench.now());
    assert!(matches!(told, Some(News::Shown { .. })), "{told:?}");
}

/// The core asks what changed before it asks each screen for its news: it is not woken again for the flips read then.
#[test]
fn the_flips_read_for_all_wake_nobody() {
    let mut bench = Bench::new(vec![monitor(&[60]), monitor(&[60])]);
    let mut all = bench.open_all();
    for opened in &mut all {
        bench.give(opened, true).expect("it takes the frame");
    }
    bench.pass(100 * MS);
    bench.woken();
    assert_eq!(bench.display.changed(), None);
    for opened in &mut all {
        let told = opened.screen.news(bench.now());
        assert!(matches!(told, Some(News::Shown { .. })), "{told:?}");
    }
    assert_eq!(bench.woken(), 0);
}

/// A flip read while the monitor is given something else is told still: the core is woken for it.
#[test]
fn a_flip_read_unexpectedly_is_told() {
    let mut bench = Bench::new(vec![monitor(&[60, 240])]);
    let mut all = bench.open_all();
    let fast = bench.wanted(1)[0].mode;
    for changes_mode in [false, true] {
        bench.give(&mut all[0], true).expect("it takes the frame");
        bench.pass(100 * MS);
        bench.woken();
        if changes_mode {
            let (now, last) = (bench.now(), all[0].last);
            all[0].screen.set_mode(fast, now, last);
        } else {
            bench.give(&mut all[0], false).expect("it takes the frame");
        }
        assert_eq!(bench.woken(), 1);
        let told = all[0].screen.news(bench.now());
        assert!(matches!(told, Some(News::Shown { .. })), "{told:?}");
    }
}

/// The flip of an output closed since is read all the same, or the display's file would wake the core for ever.
#[test]
fn a_flip_of_no_screen_is_read() {
    let mut bench = Bench::new(vec![monitor(&[60])]);
    let mut all = bench.open_all();
    bench.give(&mut all[0], true).expect("it takes the frame");
    drop(all);
    bench.pass(100 * MS);
    assert!(bench.player.next_event().is_some());
    assert_eq!(bench.display.changed(), None);
    assert_eq!(bench.player.next_event(), None);
}

/// What tells of the monitors plugged in, as a test says.
#[derive(Debug)]
struct Told {
    file: Rc<OwnedFd>,
}

impl Hotplugs for Told {
    fn file(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }

    fn have_come(&mut self) -> bool {
        rustix::io::read(&self.file, &mut [0; 8]).is_ok()
    }
}

/// A monitor plugged in is heard of by the display's one file, and the core, which is there already, is woken no more.
#[test]
fn a_display_looks_by_itself_once_it_is_told() {
    let mut bench = Bench::new(vec![monitor(&[240]), None]);
    let flags = EventfdFlags::NONBLOCK | EventfdFlags::CLOEXEC;
    let file = Rc::new(eventfd(0, flags).expect("an eventfd"));
    let told = Told {
        file: Rc::clone(&file),
    };
    bench.display = bench.display.follow(Box::new(told)).expect("it is watched");
    let is_readable = |display: &Display<PlayedKernel>| {
        let file = display.file().expect("it has one");
        let mut polled = [PollFd::new(&file, PollFlags::IN)];
        let at_once = Timespec::default();
        poll(&mut polled, Some(&at_once)).expect("it is asked") > 0
    };
    let _all = bench.open_all();
    assert_eq!(bench.display.changed(), None);
    assert!(!is_readable(&bench.display));

    bench
        .player
        .plug("DP-2", PlayedMonitor::new(1920, 1080, &[60]));
    rustix::io::write(&*file, &1_u64.to_ne_bytes()).expect("it is told");
    assert!(is_readable(&bench.display));
    assert_eq!(bench.display.changed(), Some(Changed::Anew));
    assert!(!is_readable(&bench.display));
    assert_eq!(bench.display.changed(), None);
    assert_eq!(bench.woken(), 0);
    assert_eq!(bench.display.monitors().len(), 2);
}

/// At rest, a monitor has no news to come, and nobody is woken. What it was given when nobody asked wakes no more.
#[test]
fn at_rest_nothing_is_to_come() {
    let mut bench = Bench::new(vec![monitor(&[240]), monitor(&[60])]);
    let mut all = bench.open_all();
    for opened in &mut all {
        bench.give(opened, false).expect("it takes the frame");
        assert_eq!(opened.screen.next_news(), None);
        bench.pass(10 * SECOND);
        assert_eq!(opened.screen.news(bench.now()), None);
        assert_eq!(opened.screen.next_news(), None);
    }
    assert_eq!(bench.woken(), 0);
}

/// Opened, driven, changed and closed many times, a display holds nothing more than at first, and leaves its monitors
/// dark.
#[test]
fn a_display_leaves_nothing_behind() {
    let mut bench = Bench::new(vec![monitor(&[240, 60]), monitor(&[60])]);
    let dark = bench.player.state();
    for _ in 0..3 {
        let wanted = bench.wanted(0);
        let wanted = bench.display.fitting(wanted, &[]);
        let mode = bench.wanted(1)[0].mode;
        let mut all = bench.open_all();
        assert_eq!(wanted.len(), all.len());
        let (now, last) = (bench.now(), all[0].last);
        all[0].screen.set_mode(mode, now, last);
        bench.show(&mut all[0]);
        assert_eq!(bench.player.held(), (0, 0, 2));
        all.clear();
        assert_eq!(bench.player.held(), (0, 0, 0));
        assert_eq!(bench.player.state(), dark);
    }
}
