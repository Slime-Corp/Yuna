//! What the fuzz targets `wire` and `requests` do with their bytes (`fuzz/targets/`): one client sends them, and another
//! must be served all along.

use std::os::fd::AsFd;

use yuna_wayland::protocol::{wayland, xdg_shell};
use yuna_wayland::wire::{Argument, ClientId, Interface, NotSent};

use crate::client::{RawClient, bind, file, message, sync};
use crate::compositor::*;

/// The number of the callbacks that the other client asks for.
const CALLBACK: u32 = NEXT;

/// Sends the bytes in pieces, from a client that has a registry and a thing. Each piece begins with a byte that says its
/// length, up to 127, and by its highest bit whether a descriptor comes with it.
pub fn replay(mut bytes: &[u8]) {
    let mut compositor = Compositor::new();
    let (mut other, other_id, _) = compositor.join(1);
    let (mut client, id, thing) = compositor.join(2);
    let given = file("");
    while let Some((control, rest)) = bytes.split_first() {
        let length = usize::from(control & 0x7f).min(rest.len());
        let (piece, rest) = rest.split_at(length);
        bytes = rest;
        if control & 0x80 != 0 && !piece.is_empty() {
            client.send_with(piece, &[given.as_fd()]);
        } else {
            client.send(piece);
        }
        // Events between two pieces, which are right: refused only once their object or their client has ended.
        let server = &mut compositor.server;
        let made = server.create(id, &THING, 1);
        let events = [
            (TICK, Argument::Uint(7)),
            (GIVEN, Argument::Descriptor(given.as_fd())),
            (
                JOINED,
                Argument::Object(server.object(thing).map(|_| thing)),
            ),
        ];
        let made = made.map(|made| (MADE, Argument::NewObject(made)));
        for (opcode, argument) in events.into_iter().chain(made) {
            let sent = server.send(thing, opcode, &[argument]);
            assert!(matches!(sent, Ok(()) | Err(NotSent::Gone)), "{sent:?}");
        }
        compositor.round();
        compositor.notes.descriptors.clear();
        client.events();
        client.descriptors.clear();
        if client.closed {
            break;
        }
    }
    is_served(&mut compositor, &mut other, other_id);
    ended_once_at_most(&compositor, id);
}

fn is_served(compositor: &mut Compositor, other: &mut RawClient, id: ClientId) {
    other.send(&sync(CALLBACK));
    compositor.round();
    assert_eq!(other.events().len(), 2, "the other client is answered");
    assert!(compositor.server.data(id).is_some());
}

fn ended_once_at_most(compositor: &Compositor, id: ClientId) {
    let ended = compositor.notes.ended.len();
    let there = compositor.server.data(id).is_some();
    assert_eq!(
        ended,
        usize::from(!there),
        "the client is there, or ended once"
    );
}

/// The interfaces of the protocols that a global gives an object of: all but the display's own two.
fn bindable() -> impl Iterator<Item = &'static Interface> {
    let all = wayland::INTERFACES.iter().chain(&xdg_shell::INTERFACES);
    all.filter(|interface| !["wl_display", "wl_registry"].contains(&interface.name))
}

/// Sends the bytes as requests, from a client that has an object of every interface, each read as its type. Three bytes
/// begin a request: its object's number, its place among its interface's requests, and the length of what follows in
/// words, whose highest bit says whether a descriptor comes with it. What the compositor was told, by name.
pub fn replay_requests(mut bytes: &[u8]) -> Vec<&'static str> {
    let mut compositor = Compositor::new();
    // The trace writes whatever the client says.
    compositor.server.set_trace(Some(Box::new(|_, _| ())));
    let (mut other, other_id, _) = compositor.join(1);
    let (mut client, id, _) = compositor.join(2);
    for (number, interface) in (NEXT..).zip(bindable()) {
        let version = interface.version;
        let global = compositor.server.offer(interface, version, |_| true);
        client.send(&bind(
            REGISTRY,
            global.number(),
            interface.name,
            version,
            number,
        ));
    }
    // One that is gone, for `wl_fixes` to acknowledge.
    compositor.server.withdraw(compositor.global);
    compositor.round();
    client.events();
    other.events();
    let given = file("");
    while let [object, opcode, control, rest @ ..] = bytes {
        let length = (usize::from(control & 0x7f) * 4).min(rest.len());
        let (body, rest) = rest.split_at(length);
        bytes = rest;
        let request = message(u32::from(*object), u16::from(*opcode), body);
        if control & 0x80 != 0 {
            client.send_with(&request, &[given.as_fd()]);
        } else {
            client.send(&request);
        }
        compositor.round();
        compositor.notes.descriptors.clear();
        client.events();
        if client.closed {
            break;
        }
    }
    is_served(&mut compositor, &mut other, other_id);
    ended_once_at_most(&compositor, id);
    let told = compositor.notes.requests.iter();
    told.map(|(_, name, _)| *name).collect()
}

/// Replays the seeds of a target, and what once broke it.
fn replay_seeds(target: &str, mut replay: impl FnMut(&[u8])) {
    let seeds = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fuzz/seeds");
    let mut replayed = 0;
    for seed in std::fs::read_dir(format!("{seeds}/{target}")).expect("the seeds") {
        let bytes = std::fs::read(seed.expect("a seed").path()).expect("a seed's bytes");
        replay(&bytes);
        replayed += 1;
    }
    assert!(replayed > 0);
}

#[test]
fn the_seeds_of_the_fuzz_target_wire_pass() {
    replay_seeds("wire", replay);
}

/// The seeds hold every request that has a type, but `wl_fixes`'s, which the wire answers itself: a protocol that gains
/// one asks for its seed.
#[test]
fn the_seeds_of_the_fuzz_target_requests_pass_and_ask_everything() {
    let mut told = Vec::new();
    replay_seeds("requests", |bytes| told.extend(replay_requests(bytes)));
    let asked = bindable().filter(|interface| interface.name != "wl_fixes");
    let mut asked: Vec<_> = asked
        .flat_map(|interface| interface.requests)
        .map(|request| request.name)
        .collect();
    told.sort_unstable();
    asked.sort_unstable();
    assert_eq!(told, asked);
}
