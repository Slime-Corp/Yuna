//! The played kernel answers as the real one does: the same steps run on both (`calls/steps.rs`).

#[path = "calls/steps.rs"]
mod steps;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use steps::Steps;
use yuna_kms::Kernel;
use yuna_kms::played::{PlayedKernel, PlayedMonitor};

#[test]
fn a_screen_is_lit_and_turned_off_as_on_a_real_card() {
    let now = Rc::new(Cell::new(Duration::from_secs(50)));
    let clock = Rc::clone(&now);
    let monitors = [144, 60].map(|rate| Some(PlayedMonitor::new(1920, 1080, &[rate])));
    let (kernel, player) = PlayedKernel::new(2, monitors.to_vec(), move || clock.get());
    player.take_no_picture(true);
    let resources = kernel.resources().expect("it has some");
    let steps = Steps {
        kernel: &kernel,
        wait: &|at_most| {
            let limit = now.get() + at_most;
            now.set(kernel.next_event().unwrap_or(limit).clamp(now.get(), limit));
        },
        connector: resources.connectors[1],
        crtc: resources.crtcs[0],
    };
    for _ in 0..2 {
        steps.show_black().expect("it is lit");
        steps.turn_off().expect("it is turned off");
    }
    assert_eq!(player.held(), (0, 0, 0));
}
