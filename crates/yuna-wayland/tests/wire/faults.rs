//! Messages that break the protocol: each ends its client alone, told of its fault.

use std::net::Shutdown;

use yuna_wayland::wire::{Argument, Ended, NotSent};

use crate::client::{Event, RawClient, file, message, sync, words};
use crate::compositor::*;
use crate::fault_list::{faults, say};

fn the_error(events: &[Event]) -> (u32, u32, String) {
    let errors: Vec<_> = events
        .iter()
        .filter(|event| event.object == 1 && event.opcode == 0)
        .collect();
    let [error] = errors[..] else {
        panic!("one error, not {events:?}");
    };
    (error.word(0), error.word(1), error.text(2))
}

fn is_served(client: &mut RawClient, compositor: &mut Compositor, callback: u32) {
    client.send(&sync(callback));
    compositor.round();
    let events = client.events();
    let numbers: Vec<_> = events
        .iter()
        .map(|event| (event.object, event.opcode))
        .collect();
    assert_eq!(
        numbers,
        [(callback, 0), (1, 1)],
        "the answer, then the number free"
    );
    assert!(!client.closed);
}

#[test]
fn each_faulty_message_ends_its_client_alone_and_tells_it_why() {
    let global = Compositor::new().global.number();
    for (name, bytes, object, code) in faults(global) {
        let mut compositor = Compositor::new();
        let (mut other, ..) = compositor.join(1);
        let (mut faulty, id, thing) = compositor.join(1);
        faulty.send(&bytes);
        // What follows a fault is not handled.
        faulty.send(&message(THING_NUMBER, WORK, &[]));
        compositor.round();

        let (told_object, told_code, words) = the_error(&faulty.events());
        assert_eq!((told_object, told_code), (object, code), "{name}: {words}");
        assert!(faulty.closed, "{name}");
        assert!(compositor.notes.requests.is_empty(), "{name}");
        assert_eq!(compositor.notes.destroyed, [thing], "{name}");
        let [(ended, Ended::Error(error))] = &compositor.notes.ended[..] else {
            panic!("{name}: {:?}", compositor.notes.ended);
        };
        assert_eq!(
            (*ended, error.object, error.code),
            (id, object, code),
            "{name}"
        );
        assert_eq!(error.message, words, "{name}");
        is_served(&mut other, &mut compositor, NEXT);
    }
}

/// libwayland lets this one pass, and the second object takes the place of the first: Yuna refuses it.
#[test]
fn two_new_objects_of_one_number() {
    let mut compositor = Compositor::new();
    let (mut client, _, thing) = compositor.join(1);
    client.send(&message(THING_NUMBER, MAKE_TWO, &words(&[NEXT, NEXT])));
    compositor.round();
    let (object, code, _) = the_error(&client.events());
    assert_eq!((object, code), (1, 1));
    assert!(compositor.notes.requests.is_empty());
    assert_eq!(compositor.notes.destroyed, [thing]);
}

/// Sent a byte at a time, a message waits until it is whole.
#[test]
fn a_message_in_pieces_is_handled_once_whole() {
    let mut compositor = Compositor::new();
    let (mut client, _, thing) = compositor.join(1);
    let bytes = message(THING_NUMBER, SAY, &say(None));
    for byte in &bytes[..bytes.len() - 1] {
        client.send(&[*byte]);
        compositor.round();
        assert!(compositor.notes.requests.is_empty());
    }
    client.send(&bytes[bytes.len() - 1..]);
    compositor.round();
    let said = ["1", "2", "1", "Some(\"abc\")", "None", "[]"].map(str::to_owned);
    let number = thing.number();
    assert_eq!(compositor.notes.requests, [(number, "say", said.to_vec())]);
}

/// A client that leaves in the middle of a message has left, no more.
#[test]
fn a_client_that_leaves_in_the_middle_of_a_message() {
    let mut compositor = Compositor::new();
    let (mut client, ..) = compositor.join(1);
    client.send(&message(THING_NUMBER, SAY, &say(None))[..10]);
    drop(client);
    compositor.rounds_until_read();
    assert!(matches!(compositor.notes.ended[..], [(_, Ended::Left)]));
}

/// What a client asked before it left is done, even once an event for it could not be written.
#[test]
fn the_last_requests_of_a_client_that_left_are_handled() {
    let mut compositor = Compositor::new();
    let (mut client, _, thing) = compositor.join(1);
    client.send(&message(THING_NUMBER, WORK, &[]));
    drop(client);
    compositor
        .server
        .send(thing, TICK, &[Argument::Uint(1)])
        .expect("queued");
    compositor.server.flush(&mut compositor.notes);
    compositor.rounds_until_read();
    assert_eq!(compositor.notes.requests.len(), 1);
    assert!(matches!(compositor.notes.ended[..], [(_, Ended::Left)]));
}

/// A client gone with events unread, whose socket says that it was reset, has left as any other.
#[test]
fn a_client_that_leaves_without_reading() {
    let mut compositor = Compositor::new();
    let (client, _, thing) = compositor.join(1);
    let number = [Argument::Uint(1)];
    compositor.server.send(thing, TICK, &number).expect("sent");
    compositor.server.flush(&mut compositor.notes);
    drop(client);
    compositor.round();
    assert!(matches!(compositor.notes.ended[..], [(_, Ended::Left)]));
}

/// A client that shuts its reading side, but not the other, is not served without end.
#[test]
fn a_client_that_takes_nothing_any_more_ends() {
    let mut compositor = Compositor::new();
    let (mut client, _, thing) = compositor.join(1);
    client.send(&message(THING_NUMBER, WORK, &[]));
    client.stream.shutdown(Shutdown::Read).expect("shut");
    let number = [Argument::Uint(1)];
    compositor
        .server
        .send(thing, TICK, &number)
        .expect("queued");
    compositor.server.flush(&mut compositor.notes);
    assert_eq!(
        compositor.server.send(thing, TICK, &number),
        Err(NotSent::Gone)
    );
    compositor.round();
    compositor.round();
    assert_eq!(compositor.notes.requests.len(), 1, "what it asked before");
    assert!(matches!(compositor.notes.ended[..], [(_, Ended::Left)]));
}

/// A socket that cannot be read ends its client, with the reason.
#[test]
fn a_socket_that_fails() {
    let mut compositor = Compositor::new();
    let not_a_socket = file("");
    compositor.server.connect(not_a_socket, Trust::Any);
    compositor.round();
    assert!(matches!(
        compositor.notes.ended[..],
        [(_, Ended::Failed(_))]
    ));
}

/// Bytes after a message's last argument, and a size that is not of whole words, are let pass by libwayland.
#[test]
fn what_follows_the_last_argument_is_ignored() {
    let mut compositor = Compositor::new();
    let (mut client, ..) = compositor.join(1);
    client.send(&message(THING_NUMBER, WORK, &words(&[1, 2, 3])));
    client.send(&message(THING_NUMBER, WORK, &[1, 2, 3]));
    client.send(&message(THING_NUMBER, WORK, &[]));
    compositor.round();
    assert_eq!(compositor.notes.requests.len(), 3);
    assert!(compositor.notes.ended.is_empty());
}
