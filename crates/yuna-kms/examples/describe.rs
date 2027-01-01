//! Prints what a display device has, by Yuna's own calls, then with `--light` turns its first monitor off, and lights it
//! again, black:
//!
//! ```sh
//! describe /dev/dri/card0 [--light]
//! ```
//!
//! The test machine runs it on the screens that its kernel plays (docs/rules/test-machine.md): it is where the
//! calls meet a real kernel. **Opening a display device that nobody holds takes it**: never run it on a
//! machine in use.

#[path = "../tests/calls/steps.rs"]
mod steps;

use std::error::Error;
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use steps::Steps;
use yuna_kms::{BlobId, Card, Connection, Kernel, Object};

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let (path, light) = match &arguments[..] {
        [path] => (path, false),
        [path, light] if light == "--light" => (path, true),
        _ => return Err("describe <device> [--light]".into()),
    };
    let file = std::fs::File::options().read(true).write(true).open(path)?;
    let card = Card::on(file.into())?;
    println!("driver {}", card.driver()?);
    card.ask_for_atomic()?;
    println!("modifiers {}", card.takes_modifiers()?);

    let resources = card.resources()?;
    println!("largest {}x{}", resources.largest.0, resources.largest.1);
    for crtc in &resources.crtcs {
        println!(
            "crtc {}:{}",
            crtc.0,
            properties(&card, Object::Crtc(*crtc))?
        );
    }
    let mut monitor = None;
    for id in resources.connectors {
        let connector = card.connector(id, true)?;
        println!(
            "connector {} {:?}:{}",
            connector.name,
            connector.connection,
            properties(&card, Object::Connector(id))?
        );
        for mode in &connector.modes {
            let rate = mode.refresh_millihertz().unwrap_or(0);
            println!("  mode {}x{} {rate} mHz", mode.hdisplay, mode.vdisplay);
        }
        for encoder in &connector.encoders {
            let crtcs = card.encoder(*encoder)?;
            let first = resources
                .crtcs
                .iter()
                .enumerate()
                .find(|(at, _)| crtcs.has(*at));
            if let (Some((_, crtc)), Connection::Connected, None) =
                (first, connector.connection, &monitor)
            {
                monitor = Some((id, connector.clone(), *crtc));
            }
        }
    }
    for id in card.planes()? {
        let plane = card.plane(id)?;
        let crtcs: Vec<u32> = (0..resources.crtcs.len())
            .filter(|at| plane.crtcs.has(*at))
            .map(|at| resources.crtcs[at].0)
            .collect();
        println!(
            "plane on {crtcs:?}, {} formats:{}",
            plane.formats.len(),
            properties(&card, Object::Plane(id))?
        );
    }
    if light {
        let (id, connector, crtc) = monitor.ok_or("no monitor is plugged in")?;
        let steps = Steps {
            kernel: &card,
            wait: &|at_most| wait(&card, at_most),
            connector: id,
            crtc,
        };
        steps.turn_off()?;
        println!("turned off {}", connector.name);
        steps.show_black()?;
        let mode = connector.modes[0];
        println!(
            "lit {} at {}x{}",
            connector.name, mode.hdisplay, mode.vdisplay
        );
    }
    Ok(())
}

/// Each property of `object` with its value, a blob's length or the value's name in its place.
fn properties(card: &Card, object: Object) -> Result<String, Box<dyn Error>> {
    let mut line = String::new();
    for (id, value) in card.properties(object)? {
        let property = card.property(id)?;
        let named = property.names.iter().find(|(_, theirs)| *theirs == value);
        let value = match named {
            Some((name, _)) => name.clone(),
            None if property.name == "IN_FORMATS" || property.name == "MODE_ID" && value != 0 => {
                format!("{} bytes", card.blob(BlobId(value as u32))?.len())
            }
            None => value.to_string(),
        };
        line += &format!(" {}={value}", property.name);
    }
    Ok(line)
}

/// Waits for `card` to have events, `at_most` so long.
fn wait(card: &Card, at_most: Duration) {
    let file = card.file().expect("a card has a file");
    let limit = Timespec::try_from(at_most).expect("some seconds");
    // Cut short, it is as if the time had gone by: the steps then say that no flip came.
    let _ = poll(&mut [PollFd::new(&file, PollFlags::IN)], Some(&limit));
}
