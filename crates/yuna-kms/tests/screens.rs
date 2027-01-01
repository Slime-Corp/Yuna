//! What a display owes the core, on a played kernel: the same steps run on a real one (`screens/steps.rs`).

#[path = "screens/steps.rs"]
mod steps;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use steps::{Settings, Steps};
use yuna_kms::played::{PlayedBuffers, PlayedKernel, PlayedMonitor, Player};
use yuna_kms::{Crtcs, Display};

/// A card with these monitors, and a hand on the time.
struct Bench {
    now: Rc<Cell<Duration>>,
    kernel: PlayedKernel,
    player: Player,
    told: RefCell<Vec<String>>,
}

impl Bench {
    fn new(plugged: Vec<Option<PlayedMonitor>>) -> Bench {
        let now = Rc::new(Cell::new(Duration::from_secs(50)));
        let clock = Rc::clone(&now);
        let (kernel, player) = PlayedKernel::new(2, plugged, move || clock.get());
        Bench {
            now,
            kernel,
            player,
            told: RefCell::new(Vec::new()),
        }
    }

    /// Runs `with` on the card's display.
    fn run(&self, with: impl FnOnce(Steps<'_, PlayedKernel>, Display<PlayedKernel>)) {
        let display = Display::on(self.kernel.clone(), Box::new(PlayedBuffers));
        let display = display.expect("a sound card");
        let clock = || self.now.get();
        let wait = |_: &Display<_>, until: Duration| {
            let next = self.player.next_event().filter(|at| *at <= until);
            self.now.set(next.unwrap_or(until).max(self.now.get()));
            next.is_some()
        };
        let say = |line: String| self.told.borrow_mut().push(line);
        with(Steps::new(display.clone(), &clock, &wait, &say), display);
    }
}

fn monitor(rates: &[u32]) -> PlayedMonitor {
    PlayedMonitor::new(1920, 1080, rates)
}

#[test]
fn the_monitors_do_what_they_owe() {
    let second = monitor(&[60, 75, 50]);
    let bench = Bench::new(vec![Some(monitor(&[144, 60])), Some(second.clone())]);
    bench.run(|mut steps, display| {
        let look_again = || display.clone().look_again();
        let all = [
            steps.light_all(),
            steps.show_frames(Duration::from_secs(3)),
            steps.rest(Duration::from_secs(1)),
            steps.change_modes(2),
            steps.close_and_open(),
            steps.unplug(
                &|| {
                    bench.player.unplug("DP-2");
                    look_again();
                    Ok(())
                },
                &|| {
                    bench.player.plug("DP-2", second.clone());
                    look_again();
                    Ok(())
                },
            ),
            steps.show_frames(Duration::from_secs(1)),
            steps.rest(Duration::from_secs(1)),
        ];
        for (at, done) in all.into_iter().enumerate() {
            done.unwrap_or_else(|why| panic!("step {at}: {why}\n{:#?}", bench.told.borrow()));
        }
        assert_eq!(steps.lit(), ["DP-1", "DP-2"]);
    });
}

/// A card where nothing is plugged in is no success, nor is one whose monitor does not come back.
#[test]
fn a_monitor_that_shows_nothing_is_told() {
    Bench::new(vec![None]).run(|mut steps, _| {
        let why = steps.light_all().expect_err("there is no monitor");
        assert!(why.to_string().contains("no monitor"), "{why}");
    });
    let bench = Bench::new(vec![Some(monitor(&[60])), Some(monitor(&[60]))]);
    bench.run(|mut steps, _| {
        steps.light_all().expect("both are lit");
        bench.player.unplug("DP-2");
        let why = steps.close_and_open().expect_err("one left");
        assert_eq!(why.to_string(), "DP-2 does not come back");
    });
}

/// Nor is one of two monitors that is refused, though the other does all that it owes.
#[test]
fn a_monitor_refused_beside_another_is_told() {
    let bench = Bench::new(vec![Some(monitor(&[60])), Some(monitor(&[60]))]);
    bench.player.reach_only("DP-2", Crtcs(0));
    bench.run(|mut steps, _| {
        steps.light_all().expect("one is lit");
        steps.show_frames(Duration::from_secs(1)).expect("it shows");
        assert_eq!(steps.lit(), ["DP-1"]);
        let why = steps.end().expect_err("one is refused");
        assert_eq!(why.to_string(), "1 of 2 monitors fit");
    });
}

/// What the display set of the monitors' connectors is as it was, once it is put back.
#[test]
fn the_settings_found_are_put_back() {
    let bench = Bench::new(vec![Some(monitor(&[60])), None]);
    bench.player.leave_behind();
    let colours = || {
        let all = bench.player.state().into_iter();
        let of: Vec<_> = all
            .filter(|((_, name), _)| name == "color format")
            .collect();
        assert_eq!(of.len(), 2);
        of
    };
    let before = colours();
    let found = Settings::of(&bench.kernel).expect("it is read");
    bench.run(|mut steps, _| steps.light_all().expect("it is lit"));
    assert_ne!(colours(), before);
    let say = |line: String| bench.told.borrow_mut().push(line);
    found.put_back(&bench.kernel, &say).expect("it is read");
    assert_eq!(colours(), before, "{:#?}", bench.told.borrow());
    assert!(
        !bench
            .told
            .borrow()
            .iter()
            .any(|it| it.contains("not put back"))
    );
}
