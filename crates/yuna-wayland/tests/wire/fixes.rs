//! `wl_fixes`: a registry that ends, and a global that every client has said it knows gone.

use std::time::{Duration, Instant};

use yuna_wayland::protocol::wayland::wl_fixes;
use yuna_wayland::wire::{ClientId, Ended, GlobalId};

use crate::client::{RawClient, bind, get_registry, message, sync, words};
use crate::compositor::*;

const FIXES: u32 = NEXT;
const SECOND_REGISTRY: u32 = NEXT + 1;

const DESTROY_FIXES: u16 = 0;
const DESTROY_REGISTRY: u16 = 1;
const ACK_GLOBAL_REMOVE: u16 = 2;

const DELETE_ID: (u32, u16) = (1, 1);

/// A client that joined, and has a `wl_fixes`.
fn join(compositor: &mut Compositor, fixes: GlobalId) -> (RawClient, ClientId) {
    let (mut client, id, _) = compositor.join(1);
    client.send(&bind(REGISTRY, fixes.number(), "wl_fixes", 2, FIXES));
    compositor.round();
    client.events();
    (client, id)
}

fn start() -> (Compositor, GlobalId) {
    let mut compositor = Compositor::new();
    let fixes = compositor.server.offer(wl_fixes::INTERFACE, 2, |_| true);
    (compositor, fixes)
}

fn acknowledge(registry: u32, global: GlobalId) -> Vec<u8> {
    message(
        FIXES,
        ACK_GLOBAL_REMOVE,
        &words(&[registry, global.number()]),
    )
}

/// Whether the client's last requests ended it, with the error of a wrong acknowledgement.
fn is_refused(compositor: &mut Compositor, client: ClientId) -> bool {
    compositor.round();
    let invalid = wl_fixes::Error::InvalidAckRemove as u32;
    compositor.notes.ended.iter().any(|(ended, reason)| {
        *ended == client
            && matches!(reason, Ended::Error(error)
                if (error.object, error.interface, error.code) == (FIXES, "wl_fixes", invalid))
    })
}

#[test]
fn a_registry_that_ends_hears_nothing_more_and_its_number_is_free() {
    let (mut compositor, fixes) = start();
    let (mut client, _) = join(&mut compositor, fixes);
    client.send(&message(FIXES, DESTROY_REGISTRY, &words(&[REGISTRY])));
    compositor.round();
    compositor.server.offer(&THING, 1, |_| true);
    client.send(&get_registry(REGISTRY));
    compositor.round();
    let events: Vec<_> = client
        .events()
        .iter()
        .map(|event| (event.object, event.opcode))
        .collect();
    // Its number, then what the new registry is told: three globals.
    assert_eq!(
        events,
        [DELETE_ID, (REGISTRY, 0), (REGISTRY, 0), (REGISTRY, 0)]
    );
    assert!(!client.closed);
}

/// The wire answers these objects itself: the compositor hears of neither their making nor their end.
#[test]
fn the_compositor_hears_nothing_of_them() {
    let (mut compositor, fixes) = start();
    let known = |compositor: &Compositor| {
        let notes = &compositor.notes;
        (
            notes.things.len(),
            notes.requests.len(),
            notes.destroyed.len(),
        )
    };
    let (mut client, _) = join(&mut compositor, fixes);
    let before = known(&compositor);
    client.send(&message(FIXES, DESTROY_FIXES, &[]));
    // Its number is free again, and may be used at once.
    client.send(&sync(FIXES));
    compositor.round();
    assert_eq!(
        client.events().len(),
        3,
        "freed, the answer, and freed again"
    );
    assert_eq!(known(&compositor), before);
    assert_eq!(before, (1, 0, 0), "the thing alone");
}

#[test]
fn a_global_is_forgotten_once_every_registry_let_it_go() {
    let (mut compositor, fixes) = start();
    let (mut first, first_id) = join(&mut compositor, fixes);
    let (mut second, _) = join(&mut compositor, fixes);
    let (third, _) = join(&mut compositor, fixes);
    second.send(&get_registry(SECOND_REGISTRY));
    compositor.round();
    let global = compositor.global;
    compositor.server.withdraw(global);
    // One that comes later never heard of it.
    let (mut late, _) = compositor.connect(Trust::Any);
    late.send(&get_registry(REGISTRY));
    compositor.round();
    assert_eq!(late.events().len(), 1, "wl_fixes alone");

    first.send(&acknowledge(REGISTRY, global));
    second.send(&acknowledge(REGISTRY, global));
    compositor.round();
    assert!(
        compositor.server.is_known(global),
        "two registries are left"
    );
    second.send(&message(
        FIXES,
        DESTROY_REGISTRY,
        &words(&[SECOND_REGISTRY]),
    ));
    compositor.round();
    assert!(compositor.server.is_known(global), "a client is left");
    drop(third);
    compositor.round();
    assert!(!compositor.server.is_known(global));

    // The first may still ask, and it is a fault from now on.
    first.send(&bind(
        REGISTRY,
        global.number(),
        "test_thing",
        1,
        SECOND_REGISTRY,
    ));
    compositor.round();
    assert!(compositor.server.data(first_id).is_none());
}

#[test]
fn a_global_that_nobody_heard_of_is_forgotten_at_once() {
    let mut compositor = Compositor::new();
    let global = compositor.global;
    compositor.server.withdraw(global);
    assert!(!compositor.server.is_known(global));

    let hidden = compositor
        .server
        .offer(&THING, 1, |trust| *trust == Trust::Trusted);
    let (mut client, _) = compositor.connect(Trust::Any);
    client.send(&get_registry(REGISTRY));
    compositor.round();
    compositor.server.withdraw(hidden);
    assert!(!compositor.server.is_known(hidden));
}

#[test]
fn an_acknowledgement_of_nothing_ends_its_client() {
    // Of a global that is there, of one that never was, and of one acknowledged already while another client holds it.
    for (case, withdrawn, twice) in [
        ("a global that is there", false, false),
        ("no global", true, false),
        ("one acknowledged", true, true),
    ] {
        let (mut compositor, fixes) = start();
        let (_other, other_id) = join(&mut compositor, fixes);
        let (mut client, id) = join(&mut compositor, fixes);
        let global = compositor.global;
        if withdrawn {
            compositor.server.withdraw(global);
        }
        if twice {
            client.send(&acknowledge(REGISTRY, global));
            assert!(!is_refused(&mut compositor, id), "{case}");
        }
        let bytes = if withdrawn && !twice {
            message(FIXES, ACK_GLOBAL_REMOVE, &words(&[REGISTRY, 99]))
        } else {
            acknowledge(REGISTRY, global)
        };
        client.send(&bytes);
        assert!(is_refused(&mut compositor, id), "{case}");
        assert!(compositor.server.data(other_id).is_some(), "{case}");
        assert!(compositor.server.is_known(global), "{case}");
    }
}

/// Each registry that ends is looked for by its name: a client with a great many holds nobody up.
#[test]
fn many_registries_end_soon_though_a_global_is_gone() {
    const COUNT: u32 = 30_000;
    let (mut compositor, fixes) = start();
    let (mut client, _) = join(&mut compositor, fixes);
    let numbers = || SECOND_REGISTRY..SECOND_REGISTRY + COUNT;
    for registry in numbers() {
        client.send(&get_registry(registry));
        if registry % 256 == 0 {
            compositor.rounds_until_read();
            client.events();
        }
    }
    compositor.rounds_until_read();
    client.events();
    compositor.server.withdraw(compositor.global);
    let start = Instant::now();
    for registry in numbers() {
        client.send(&message(FIXES, DESTROY_REGISTRY, &words(&[registry])));
        if registry % 256 == 0 {
            compositor.rounds_until_read();
            client.events();
        }
    }
    compositor.rounds_until_read();
    assert!(compositor.notes.ended.is_empty());
    assert!(
        compositor.server.is_known(compositor.global),
        "the first registry lives"
    );
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "{:?}",
        start.elapsed()
    );
}
