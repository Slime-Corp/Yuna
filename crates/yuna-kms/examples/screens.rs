//! Has every monitor of a card do what it owes the core, by Yuna's own calls, its buffers by libgbm: it lights them, shows
//! frames as fast as each goes, rests, changes their modes, turns each off and lights it again, then puts back
//! the settings that the monitors' connectors had:
//!
//! ```sh
//! screens /dev/dri/card0 [--seconds 5] [--unplug FILE]
//! ```
//!
//! Every picture is black. `--seconds` is how long the frames go on. `--unplug` gives the file of a connector that the
//! kernel plays (VKMS's `status`): the last monitor is then unplugged while the first changes mode, and plugged again.
//!
//! The test machine runs it on its played screens (docs/rules/test-machine.md), and the owner, by hand, on real ones
//! (docs/owner-runs.md). **It takes the display**: never run it beside a compositor that shows, nor as an agent on a
//! machine in use. It ends by itself within a minute and a half of its frames, whatever becomes of the card.

#[path = "../tests/screens/steps.rs"]
mod steps;

use std::os::fd::AsFd;
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::time::{ClockId, clock_gettime};
use steps::{Done, Settings, Steps};
use yuna_kms::{Card, CardBuffers, Display, Kernel, UdevHotplugs};
use yuna_output::Backend;

/// How long everything but the frames may take: each change of mode of a real monitor takes a second or two.
const THE_REST: Duration = Duration::from_secs(90);

struct Arguments {
    device: String,
    seconds: u64,
    unplug: Option<String>,
}

fn arguments() -> Option<Arguments> {
    let mut given = std::env::args().skip(1);
    let mut found = Arguments {
        device: given.next()?,
        seconds: 5,
        unplug: None,
    };
    while let Some(name) = given.next() {
        match name.as_str() {
            "--seconds" => found.seconds = given.next()?.parse().ok()?,
            "--unplug" => found.unplug = given.next(),
            _ => return None,
        }
    }
    Some(found)
}

fn now() -> Duration {
    let now = clock_gettime(ClockId::Monotonic);
    Duration::new(now.tv_sec.unsigned_abs(), now.tv_nsec as u32)
}

/// Waits until then, or until the display has something to tell: whether it has.
fn wait(display: &Display<Card>, until: Duration) -> bool {
    let left = until.saturating_sub(now());
    let limit = Timespec::try_from(left).unwrap_or_default();
    let Some(file) = display.file() else {
        return false;
    };
    let mut polled = [PollFd::new(&file, PollFlags::IN)];
    poll(&mut polled, Some(&limit)).is_ok_and(|ready| ready > 0)
}

fn main() -> Done {
    let usage = "screens <device> [--seconds 5] [--unplug <file>]";
    let arguments = arguments().ok_or(usage)?;
    // Why a monitor or a buffer is refused is told there alone.
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(std::io::stderr)
        .init();
    let frames = Duration::from_secs(arguments.seconds.min(600));
    #[expect(
        clippy::disallowed_methods,
        reason = "no task of Yuna's: it ends this program alone, should a call to the card never come back"
    )]
    std::thread::spawn(move || {
        std::thread::sleep(frames + THE_REST);
        eprintln!("it takes too long: given up");
        std::process::exit(1);
    });

    let file = std::fs::File::options()
        .read(true)
        .write(true)
        .open(&arguments.device)?;
    let card = Card::on(file.into())?;
    println!("driver {}", card.driver()?);
    card.ask_for_atomic()?;
    let file = card.file().ok_or("a card without a file")?;
    let file = file.try_clone_to_owned()?;
    let same = Card::on(file.try_clone()?)?;
    let found = Settings::of(&same)?;
    // Before the monitors are looked at: one plugged in meanwhile is told.
    let hotplugs = UdevHotplugs::of(file.as_fd())?;
    let buffers = CardBuffers::of(file.as_fd())?;
    let display = Display::on(card, Box::new(buffers))?;
    let display = display.follow(Box::new(hotplugs))?;

    let say = |line: String| println!("{line}");
    let mut steps = Steps::new(display, &now, &wait, &say);
    let done = run(&mut steps, frames, arguments.unplug.as_deref());
    // Turned off, whatever became of them: what this program set is then set back for the next.
    let lit = steps.end();
    let back = found.put_back(&same, &say);
    done?;
    let lit = lit?;
    back?;
    println!("sound: {}", lit.join(" "));
    Ok(())
}

fn run(steps: &mut Steps<'_, Card>, frames: Duration, unplug: Option<&str>) -> Done {
    steps.light_all()?;
    steps.show_frames(frames)?;
    steps.rest(Duration::from_secs(1))?;
    steps.change_modes(2)?;
    steps.close_and_open()?;
    if let Some(status) = unplug {
        // The kernel's numbers of a connector's state: 2 when nothing is plugged in, 1 when a monitor is.
        let set = |state: &str| -> Done { Ok(std::fs::write(status, state)?) };
        steps.unplug(&|| set("2"), &|| set("1"))?;
        steps.rest(Duration::from_secs(1))?;
    }
    Ok(())
}
