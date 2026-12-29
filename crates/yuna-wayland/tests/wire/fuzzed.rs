//! What the fuzz target `wire` does with its bytes (`fuzz/targets/wire.rs`): one client sends them, and another must be
//! served all along.

use std::os::fd::AsFd;

use yuna_wayland::wire::{Argument, NotSent};

use crate::client::{file, sync};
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
    other.send(&sync(CALLBACK));
    compositor.round();
    assert_eq!(other.events().len(), 2, "the other client is answered");
    assert!(compositor.server.data(other_id).is_some());
    let ended = compositor.notes.ended.len();
    let there = compositor.server.data(id).is_some();
    assert_eq!(
        ended,
        usize::from(!there),
        "the client is there, or ended once"
    );
}

/// The seeds of the target, and what once broke it.
#[test]
fn the_seeds_of_the_fuzz_target_pass() {
    let seeds = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fuzz/seeds/wire");
    let mut replayed = 0;
    for seed in std::fs::read_dir(seeds).expect("the seeds") {
        let bytes = std::fs::read(seed.expect("a seed").path()).expect("a seed's bytes");
        replay(&bytes);
        replayed += 1;
    }
    assert!(replayed > 0);
}
