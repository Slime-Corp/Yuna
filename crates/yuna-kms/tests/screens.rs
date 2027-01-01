//! What a display owes the core, on a played kernel: the same steps run on a real one (`screens/steps.rs`).

#[path = "screens/steps.rs"]
mod steps;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use steps::Steps;
use yuna_kms::Display;
use yuna_kms::played::{PlayedBuffers, PlayedKernel, PlayedMonitor};

#[test]
fn the_monitors_do_what_they_owe() {
    let now = Rc::new(Cell::new(Duration::from_secs(50)));
    let clock = Rc::clone(&now);
    let monitors =
        [&[144, 60][..], &[60, 75, 50]].map(|rates| PlayedMonitor::new(1920, 1080, rates));
    let second = monitors[1].clone();
    let plugged = monitors.map(Some).to_vec();
    let (kernel, player) = PlayedKernel::new(2, plugged, move || clock.get());
    let display = Display::on(kernel, Box::new(PlayedBuffers)).expect("a sound card");
    let told = RefCell::new(Vec::new());
    let clock = || now.get();
    let wait = |_: &Display<_>, until: Duration| {
        let next = player.next_event().filter(|at| *at <= until);
        now.set(next.unwrap_or(until).max(now.get()));
        next.is_some()
    };
    let say = |line: String| told.borrow_mut().push(line);
    let look_again = || display.clone().look_again();
    let mut steps = Steps::new(display.clone(), &clock, &wait, &say);
    let all = [
        steps.light_all(),
        steps.show_frames(Duration::from_secs(3)),
        steps.rest(Duration::from_secs(1)),
        steps.change_modes(2),
        steps.close_and_open(),
        steps.unplug(
            &|| {
                player.unplug("DP-2");
                look_again();
                Ok(())
            },
            &|| {
                player.plug("DP-2", second.clone());
                look_again();
                Ok(())
            },
        ),
        steps.show_frames(Duration::from_secs(1)),
        steps.rest(Duration::from_secs(1)),
    ];
    for (at, done) in all.into_iter().enumerate() {
        done.unwrap_or_else(|why| panic!("step {at}: {why}\n{:#?}", told.borrow()));
    }
    assert_eq!(steps.lit(), ["DP-1", "DP-2"]);
}
