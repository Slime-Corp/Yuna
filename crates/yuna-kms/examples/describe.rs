//! Prints what a display device has, by Yuna's own calls, then with `--light` lights its first monitor, black:
//!
//! ```sh
//! describe /dev/dri/card0 [--light]
//! ```
//!
//! The test machine runs it on the screens that its kernel plays (docs/rules/test-machine.md): it is where the
//! calls meet a real kernel. **Opening a display device that nobody holds takes it**: never run it on a
//! machine in use.

use std::error::Error;
use std::os::fd::AsFd;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use yuna_kms::{
    BlobId, Card, Commit, Connection, Connector, ConnectorId, CrtcId, Event, Kernel, Object,
    Request,
};

/// Given back by the kernel, all its bits with it.
const TOKEN: u64 = 0xfedc_ba98_7654_3210;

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
        show_black(&card, (id, &connector), crtc)?;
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

/// Drives `crtc` and its monitor at the first mode, without a picture, and waits for the kernel to say that it shows.
fn show_black(
    card: &Card,
    (id, connector): (ConnectorId, &Connector),
    crtc: CrtcId,
) -> Result<(), Box<dyn Error>> {
    let mode = connector.modes.first().ok_or("the monitor has no mode")?;
    let blob = card.create_blob(&mode.to_bytes())?;
    if card.blob(blob)? != mode.to_bytes() {
        return Err("the kernel gives other bytes back".into());
    }
    let named = |object, name: &str| -> Result<_, Box<dyn Error>> {
        for (id, _) in card.properties(object)? {
            if card.property(id)?.name == name {
                return Ok(id);
            }
        }
        Err(format!("{object:?} has no {name}").into())
    };
    let mut request = Request::new();
    request.set(
        Object::Connector(id),
        named(Object::Connector(id), "CRTC_ID")?,
        crtc.0.into(),
    );
    request.set(Object::Crtc(crtc), named(Object::Crtc(crtc), "ACTIVE")?, 1);
    let mode_id = named(Object::Crtc(crtc), "MODE_ID")?;
    request.set(Object::Crtc(crtc), mode_id, blob.0.into());
    card.commit(&request, Commit::Test)?;
    if !card.events()?.is_empty() {
        return Err("a test told a flip".into());
    }
    card.commit(
        &request,
        Commit::Show {
            token: TOKEN,
            may_go_dark: true,
        },
    )?;
    // As soon as it is committed: the kernel keeps what a property points to.
    card.destroy_blob(blob)?;
    let file = card.file().ok_or("a card has a file")?;
    let soon = Timespec {
        tv_sec: 5,
        tv_nsec: 0,
    };
    poll(
        &mut [PollFd::new(&file.as_fd(), PollFlags::IN)],
        Some(&soon),
    )?;
    let events = card.events()?;
    match events[..] {
        [
            Event::Flipped {
                crtc: shown,
                token: TOKEN,
                ..
            },
        ] if shown == crtc => {}
        _ => return Err(format!("no flip of this commit: {events:?}").into()),
    }
    let now = card.properties(Object::Crtc(crtc))?;
    let (_, now) = now
        .into_iter()
        .find(|(id, _)| *id == mode_id)
        .ok_or("the property left")?;
    if card.blob(BlobId(now as u32))? != mode.to_bytes() {
        return Err("the CRTC has another mode".into());
    }
    println!(
        "lit {} at {}x{}",
        connector.name, mode.hdisplay, mode.vdisplay
    );
    Ok(())
}
