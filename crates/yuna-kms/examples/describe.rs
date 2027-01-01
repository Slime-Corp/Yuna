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

use std::error::Error;
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use yuna_kms::{
    BlobId, Card, Commit, Connection, Connector, ConnectorId, CrtcId, Event, Kernel, Object,
    PropertyId, Request,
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
        turn_off(&card, id, crtc)?;
        println!("turned off {}", connector.name);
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

/// The number of `object`'s property `name`, and its value now.
fn named(card: &Card, object: Object, name: &str) -> Result<(PropertyId, u64), Box<dyn Error>> {
    for (id, value) in card.properties(object)? {
        if card.property(id)?.name == name {
            return Ok((id, value));
        }
    }
    Err(format!("{object:?} has no {name}").into())
}

/// Takes everything off `crtc`: the console has lit it, with its text on a plane.
fn turn_off(card: &Card, id: ConnectorId, crtc: CrtcId) -> Result<(), Box<dyn Error>> {
    let (active, was) = named(card, Object::Crtc(crtc), "ACTIVE")?;
    if was != 1 {
        return Err("the console lit no screen: there is nothing to turn off".into());
    }
    let mut request = Request::new();
    request.set(Object::Crtc(crtc), active, 0);
    request.set(
        Object::Crtc(crtc),
        named(card, Object::Crtc(crtc), "MODE_ID")?.0,
        0,
    );
    let connector = Object::Connector(id);
    request.set(connector, named(card, connector, "CRTC_ID")?.0, 0);
    let mut planes = Request::new();
    for plane in card.planes()?.into_iter().map(Object::Plane) {
        let (shown_on, value) = named(card, plane, "CRTC_ID")?;
        if value == u64::from(crtc.0) {
            let picture = named(card, plane, "FB_ID")?.0;
            for request in [&mut request, &mut planes] {
                request.set(plane, shown_on, 0);
                request.set(plane, picture, 0);
            }
        }
    }
    show(card, &request, crtc)?;
    if named(card, Object::Crtc(crtc), "ACTIVE")?.1 != 0 {
        return Err("the CRTC is still on".into());
    }
    // It is off and stays so, and its planes are attached to nothing now: no flip will come, and the kernel takes no
    // token for one, which a test does not foresee.
    let may_go_dark = true;
    for request in [&request, &planes] {
        card.commit(request, Commit::Test { may_go_dark })?;
        let commit = |token| commit(card, request, Commit::Show { token, may_go_dark });
        if commit(Some(TOKEN)) != Err(Errno::INVAL) {
            return Err("a token was taken for a flip that cannot come".into());
        }
        commit(None)?;
    }
    if !card.events()?.is_empty() {
        return Err("a commit without a token told a flip".into());
    }
    Ok(())
}

/// Drives `crtc`, which is off, and its monitor at the first mode, without a picture.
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
    let (monitor, crtc_itself) = (Object::Connector(id), Object::Crtc(crtc));
    let mut request = Request::new();
    request.set(monitor, named(card, monitor, "CRTC_ID")?.0, crtc.0.into());
    request.set(crtc_itself, named(card, crtc_itself, "ACTIVE")?.0, 1);
    let (mode_id, _) = named(card, crtc_itself, "MODE_ID")?;
    request.set(crtc_itself, mode_id, blob.0.into());
    let test = |may_go_dark| card.commit(&request, Commit::Test { may_go_dark });
    if test(false) != Err(Errno::INVAL) {
        return Err("a screen was to be lit without going dark first".into());
    }
    test(true)?;
    show(card, &request, crtc)?;
    // As soon as it is committed: the kernel keeps what a property points to.
    card.destroy_blob(blob)?;
    let (_, now) = named(card, crtc_itself, "MODE_ID")?;
    if card.blob(BlobId(now as u32))? != mode.to_bytes() {
        return Err("the CRTC has another mode".into());
    }
    if named(card, crtc_itself, "ACTIVE")?.1 != 1 {
        return Err("the CRTC is still off".into());
    }
    println!(
        "lit {} at {}x{}",
        connector.name, mode.hdisplay, mode.vdisplay
    );
    Ok(())
}

/// As [`Kernel::commit`], but tried again for a second while the display is busy: nothing tells when a commit without
/// a token is done.
fn commit(card: &Card, request: &Request, how: Commit) -> rustix::io::Result<()> {
    for _ in 0..1000 {
        match card.commit(request, how) {
            Err(Errno::BUSY) => std::thread::sleep(Duration::from_millis(1)),
            done => return done,
        }
    }
    Err(Errno::BUSY)
}

/// Commits `request`, which changes `crtc` alone, and waits for the kernel to say that it shows.
fn show(card: &Card, request: &Request, crtc: CrtcId) -> Result<(), Box<dyn Error>> {
    if !card.events()?.is_empty() {
        return Err("a flip that nobody asked for".into());
    }
    let (token, may_go_dark) = (Some(TOKEN), true);
    commit(card, request, Commit::Show { token, may_go_dark })?;
    let file = card.file().ok_or("a card has a file")?;
    let soon = Timespec {
        tv_sec: 5,
        tv_nsec: 0,
    };
    poll(&mut [PollFd::new(&file, PollFlags::IN)], Some(&soon))?;
    let events = card.events()?;
    match events[..] {
        [
            Event::Flipped {
                crtc: shown,
                token: TOKEN,
                ..
            },
        ] if shown == crtc => Ok(()),
        _ => Err(format!("no flip of this commit: {events:?}").into()),
    }
}
