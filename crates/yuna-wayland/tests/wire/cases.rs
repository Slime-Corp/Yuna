//! libwayland's own cases for a server, version 1.26.0, written again on Yuna's wire. Its C is not copied.
//!
//! | libwayland's | here |
//! |---|---|
//! | `connection_write`, `connection_data`, `connection_queue`, `connection_marshal`, `connection_demarshal`, `connection_marshal_demarshal`, `invoke_closure` | `every_kind_of_argument_both_ways` |
//! | `connection_marshal_nullables`, `connection_demarshal_null_strings` | `a_text_may_be_absent_where_the_protocol_says` |
//! | `connection_demarshal_failures`, `request_bogus_size`, `registry_bind_interface_mismatch` | `fault_list.rs` |
//! | `connection_marshal_alot` | `two_thousand_descriptors_one_after_another` |
//! | `connection_marshal_too_big`, `connection_marshal_big_enough`, `connection_marshal_unbounded_boundary_size` | `an_event_is_of_4096_bytes_at_most`: Yuna sends none longer, whatever its buffer |
//! | `map_insert_new`, `map_insert_at`, `map_remove`, `map_flags`, `map_iter_empty`, `resource_destroy_iteration` | the tests of `wire/objects.rs` |
//! | `fixed_double_conversions` | the tests of `wire/fixed.rs` |
//! | `create_resource_tst`, `destroy_res_tst`, `create_resource_with_same_id` | `an_object_and_its_end` |
//! | `client_destroy_listener`, `client_destroy_removes_link` | `a_client_ended_by_the_compositor` |
//! | `post_error_to_one_client`, `post_error_to_one_from_two_clients`, `post_error_to_two_clients`, `post_internal_error_tst`, `post_nomem_tst` | `errors_reach_their_client_alone` |
//! | `versions` | `an_object_has_the_version_bound` |
//! | `filtered_global_is_hidden`, `filtered_dynamic_global_is_hidden`, `bind_fails_on_filtered_global` | `a_global_hidden_from_a_client` |
//! | `global_remove`, `global_remove_without_clients` | `a_global_withdrawn_then_forgotten` |
//! | `ack_global_remove`, `no_ack_global_remove` | `fixes.rs` |
//! | `scanner-test` | the tests of `yuna-wayland-generator`, and `tests/protocols.rs` in `references/wayland` |
//! | `enum-validator-test` | `tests/protocols.rs` in `references/wayland` |
//! | `protocol-logger-test` | `trace.rs` |
//! | `socket-test` | `../listening.rs` |
//!
//! Left out, and why:
//!
//! - `compositor-introspection-test`: signals for a client's or an object's making. The compositor makes the clients
//!   itself, and hears of each object by the request that made it;
//! - `array-test`, `list-test`, `signal-test`, `newsignal-test`, `message-test`, `interface-test`, `os-wrappers-test`,
//!   `headers-test`, `argument_from_va_list`, `connection_create`, `free_without_remove`,
//!   `display_destroy_listener`, `fixed_int_conversions`: C's own structures, conversions and memory;
//! - `sanity-test`, `tc_leaks_tests`: the program that runs libwayland's tests;
//! - `queue-test`, `proxy-test`, `closure_leaks`, `closure_leaks_after_error`, `zombie_fd`,
//!   `zombie_fd_errant_consumption`, `error_code_after_epipe`, `error_on_destroyed_object`, `send_overflow_disconnection`, `threading_errors_tst`,
//!   `threading_cancel_read_tst`, `threading_read_eagain_tst`, `threading_read_after_error_tst`: the client's side. What a
//!   server does of a client that does not read is in `bounds.rs`;
//! - `event-loop-test`, `dispatch_single`, `no_source_terminate`: the loop, which is not the wire's.

use std::os::fd::AsFd;

use yuna_wayland::protocol::wayland::{wl_callback, wl_region, wl_shm, wl_surface};
use yuna_wayland::wire::{
    Argument, ClientId, Ended, Fixed, GlobalId, Handler, Interface, MAX_MESSAGE_BYTES, NotSent,
    ObjectId, Request, Server,
};

use crate::client::{RawClient, bind, content, file, get_registry, message, sync, text, words};
use crate::compositor::*;

#[test]
fn every_kind_of_argument_both_ways() {
    let mut compositor = Compositor::new();
    let (mut client, _, thing) = compositor.join(1);
    let mut body = words(&[(-7i32).cast_unsigned(), 7, 0x1_80]);
    body.extend(text("a text"));
    body.extend(text(""));
    body.extend(words(&[5]));
    body.extend([1, 2, 3, 4, 5, 0, 0, 0]);
    client.send(&message(THING_NUMBER, SAY, &body));
    compositor.round();
    let said = [
        "-7",
        "7",
        "1.5",
        "Some(\"a text\")",
        "Some(\"\")",
        "[1, 2, 3, 4, 5]",
    ];
    let said = said.map(str::to_owned).to_vec();
    assert_eq!(compositor.notes.requests, [(THING_NUMBER, "say", said)]);

    let arguments = [
        Argument::Int(-7),
        Argument::Uint(7),
        Argument::Fixed(Fixed::from(1.5)),
        Argument::Text(Some(b"a text")),
        Argument::Text(Some(b"")),
        Argument::Array(&[1, 2, 3, 4, 5]),
    ];
    compositor
        .server
        .send(thing, SAID, &arguments)
        .expect("sent");
    compositor.server.flush(&mut compositor.notes);
    let [event] = &client.events()[..] else {
        panic!("one event");
    };
    assert_eq!((event.object, event.opcode), (THING_NUMBER, SAID));
    assert_eq!(event.body, body);
}

#[test]
fn a_text_may_be_absent_where_the_protocol_says() {
    let mut compositor = Compositor::new();
    let (mut client, _, thing) = compositor.join(1);
    let said = |first, second| {
        [
            Argument::Int(0),
            Argument::Uint(0),
            Argument::Fixed(Fixed::default()),
            Argument::Text(first),
            Argument::Text(second),
            Argument::Array(&[]),
        ]
    };
    let server = &mut compositor.server;
    assert_eq!(server.send(thing, SAID, &said(Some(b"a"), None)), Ok(()));
    // The compositor's own faults send nothing, and end nobody.
    assert_eq!(
        server.send(thing, SAID, &said(None, None)),
        Err(NotSent::Wrong)
    );
    let holed = said(Some(b"a\0b"), None);
    assert_eq!(server.send(thing, SAID, &holed), Err(NotSent::Wrong));
    assert_eq!(server.send(thing, TICK, &[]), Err(NotSent::Wrong));
    assert_eq!(
        server.send(thing, TICK, &[Argument::Int(1)]),
        Err(NotSent::Wrong)
    );
    assert_eq!(server.send(thing, 99, &[]), Err(NotSent::Wrong));
    assert_eq!(server.send(thing, EVENT_LATE, &[]), Err(NotSent::Wrong));
    server.flush(&mut compositor.notes);
    let events = client.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].word(5), 0);
    assert!(!client.closed);
}

#[test]
fn two_thousand_descriptors_one_after_another() {
    let mut compositor = Compositor::new();
    let (mut client, _, thing) = compositor.join(1);
    for number in 0..2_000u32 {
        let name = number.to_string();
        let given = file(&name);
        let arguments = [Argument::Descriptor(given.as_fd())];
        compositor
            .server
            .send(thing, GIVEN, &arguments)
            .expect("sent");
        compositor.server.flush(&mut compositor.notes);
        client.events();
        let came = client.descriptors.pop().expect("a descriptor");
        assert_eq!(content(came), name);

        let bytes = message(THING_NUMBER, GIVE, &words(&[number]));
        client.send_with(&bytes, &[given.as_fd()]);
        compositor.round();
        assert_eq!(compositor.notes.descriptors.drain(..).count(), 1);
    }
}

#[test]
fn an_event_is_of_4096_bytes_at_most() {
    let mut compositor = Compositor::new();
    let (mut client, _, thing) = compositor.join(1);
    // The header, the length and the zero that ends the text.
    let longest = vec![b' '; MAX_MESSAGE_BYTES - 8 - 4 - 1];
    let server = &mut compositor.server;
    let send = |server: &mut yuna_wayland::wire::Server<_>, text: &[u8]| {
        server.send(thing, TEXT, &[Argument::Text(Some(text))])
    };
    assert_eq!(send(server, &longest), Ok(()));
    let too_long = vec![b' '; longest.len() + 1];
    assert_eq!(send(server, &too_long), Err(NotSent::TooLong));
    assert_eq!(send(server, &vec![b' '; 1 << 20]), Err(NotSent::TooLong));
    server.flush(&mut compositor.notes);
    let events = client.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].body.len(), MAX_MESSAGE_BYTES - 8);
    assert!(!client.closed);
}

#[test]
fn an_object_and_its_end() {
    let mut compositor = Compositor::new();
    let (mut client, id, thing) = compositor.join(2);
    client.send(&message(THING_NUMBER, MAKE, &words(&[NEXT])));
    client.send(&message(NEXT, WORK, &[]));
    client.send(&message(NEXT, DESTROY, &[]));
    // Its number is free, and used again before the client is told so.
    client.send(&message(THING_NUMBER, MAKE, &words(&[NEXT])));
    compositor.round();
    let [_, first, second] = compositor.notes.things[..] else {
        panic!("{:?}", compositor.notes.things);
    };
    assert_eq!(compositor.notes.destroyed, [first]);
    assert!(compositor.server.object(first).is_none());
    assert_eq!(
        compositor.server.object(second).map(|(_, version)| version),
        Some(2)
    );
    let server = &mut compositor.server;
    assert_eq!(
        server.send(first, TICK, &[Argument::Uint(1)]),
        Err(NotSent::Gone)
    );
    assert!(!server.destroy(first));
    assert!(server.destroy(second));
    server.flush(&mut compositor.notes);
    assert_eq!(client.events(), [], "a number free wakes nobody");
    client.send(&sync(NEXT));
    compositor.round();
    let freed: Vec<_> = client
        .events()
        .iter()
        .map(|event| (event.object, event.word(0)))
        .collect();
    let serial = compositor.server.serial();
    assert_eq!(freed, [(1, NEXT), (1, NEXT), (NEXT, serial), (1, NEXT)]);

    // The server's own: its end is not told, as its number is not the client's.
    let made = compositor.server.create(id, &THING, 1).expect("an object");
    assert_eq!(made.number(), 0xff00_0000);
    compositor
        .server
        .send(thing, MADE, &[Argument::NewObject(made)])
        .expect("sent");
    client.send(&message(made.number(), DESTROY, &[]));
    compositor.round();
    let events = client.events();
    assert_eq!(events.len(), 1);
    assert_eq!(
        (events[0].object, events[0].word(0)),
        (THING_NUMBER, made.number())
    );
    let again = compositor.server.create(id, &THING, 1).expect("an object");
    assert_eq!(again.number(), made.number());
    assert_ne!(again, made);
}

#[test]
fn a_client_ended_by_the_compositor() {
    let mut compositor = Compositor::new();
    let (mut client, id, thing) = compositor.join(1);
    client.send(&message(THING_NUMBER, MAKE, &words(&[NEXT])));
    compositor.round();
    compositor.server.disconnect(id);
    compositor.server.flush(&mut compositor.notes);
    client.events();
    assert!(client.closed);
    assert_eq!(
        compositor.notes.destroyed,
        [thing, compositor.notes.things[1]]
    );
    assert!(matches!(compositor.notes.ended[..], [(ended, Ended::Removed)] if ended == id));
    assert_eq!(compositor.server.clients().count(), 0);
    assert!(compositor.server.data(id).is_none());

    // The place is used again, and the old client stays ended.
    let (_client, again) = compositor.connect(Trust::Any);
    assert_ne!(again, id);
    assert!(compositor.server.data(id).is_none());
    assert!(compositor.server.object(thing).is_none());
    assert_eq!(
        compositor.server.send(thing, TICK, &[Argument::Uint(1)]),
        Err(NotSent::Gone)
    );
}

#[test]
fn errors_reach_their_client_alone() {
    let mut compositor = Compositor::new();
    let (mut other, ..) = compositor.join(1);
    let (mut first, _, of_first) = compositor.join(1);
    let (mut second, _, of_second) = compositor.join(1);
    compositor.server.error(of_first, 23, "Dummy error");
    // The first error alone is told.
    compositor.server.error(of_first, 24, "another");
    assert_eq!(
        compositor.server.send(of_first, TICK, &[Argument::Uint(1)]),
        Err(NotSent::Gone)
    );
    compositor.server.error(of_second, 21, &"é".repeat(2_000));
    compositor.server.flush(&mut compositor.notes);

    let events = first.events();
    assert_eq!(events.len(), 1);
    assert_eq!((events[0].word(0), events[0].word(1)), (THING_NUMBER, 23));
    assert_eq!(events[0].text(2), "Dummy error");
    let events = second.events();
    assert_eq!(events[0].word(1), 21);
    assert_eq!(
        events[0].text(2),
        "é".repeat(500),
        "cut between two letters"
    );
    assert!(first.closed && second.closed);

    other.send(&sync(NEXT));
    compositor.round();
    assert_eq!(other.events().len(), 2);
    assert!(!other.closed);
}

/// An error that the compositor gives as it handles a request: those that follow are not handled.
#[test]
fn nothing_is_handled_after_an_error() {
    let mut compositor = Compositor::new();
    let (mut client, _, thing) = compositor.join(1);
    compositor.notes.refuse_next = Some((Some(thing), 3, "no".to_owned()));
    client.send(&message(THING_NUMBER, WORK, &[]).repeat(3));
    compositor.round();
    assert_eq!(compositor.notes.requests.len(), 1);
    let events = client.events();
    assert_eq!(events.len(), 1);
    assert_eq!((events[0].word(0), events[0].word(1)), (THING_NUMBER, 3));
    assert!(client.closed);
}

#[test]
fn an_object_has_the_version_bound() {
    let mut compositor = Compositor::new();
    let (_first, _, of_first) = compositor.join(1);
    let (mut third, _, of_third) = compositor.join(3);
    let version = |thing| compositor.server.object(thing).map(|(_, version)| version);
    assert_eq!((version(of_first), version(of_third)), (Some(1), Some(3)));
    third.send(&message(THING_NUMBER, LATE, &[]));
    compositor.round();
    assert_eq!(compositor.notes.requests.len(), 1);
    assert_eq!(compositor.server.send(of_third, EVENT_LATE, &[]), Ok(()));
}

#[test]
fn an_error_on_an_object_that_ended() {
    let mut compositor = Compositor::new();
    let (mut client, _, thing) = compositor.join(1);
    client.send(&message(THING_NUMBER, DESTROY, &[]));
    compositor.round();
    compositor.server.error(thing, 2, "too late");
    compositor.server.flush(&mut compositor.notes);
    let events = client.events();
    let [_free, error] = &events[..] else {
        panic!("{events:?}");
    };
    assert_eq!((error.word(0), error.word(1)), (1, 0), "of wl_display");
    assert_eq!(error.text(2), "too late");
    assert!(client.closed);
}

#[test]
fn a_global_hidden_from_a_client() {
    let mut compositor = Compositor::new();
    let (mut any, _) = compositor.connect(Trust::Any);
    let (mut trusted, _) = compositor.connect(Trust::Trusted);
    any.send(&get_registry(REGISTRY));
    trusted.send(&get_registry(REGISTRY));
    compositor.round();
    assert_eq!((any.events().len(), trusted.events().len()), (1, 1));

    // One that comes later, then goes.
    let hidden = compositor
        .server
        .offer(&THING, 1, |trust| *trust == Trust::Trusted);
    compositor.round();
    assert_eq!(any.events(), []);
    let events = trusted.events();
    assert_eq!(events[0].word(0), hidden.number());
    assert_eq!(
        (events[0].opcode, events[0].text(1)),
        (0, "test_thing".to_owned())
    );
    trusted.send(&bind(REGISTRY, hidden.number(), "test_thing", 1, 3));
    any.send(&bind(REGISTRY, hidden.number(), "test_thing", 1, 3));
    compositor.round();
    assert_eq!(compositor.notes.things.len(), 1);
    let events = any.events();
    assert_eq!((events[0].word(0), events[0].word(1)), (REGISTRY, 0));
    assert!(any.closed);
    compositor.server.withdraw(hidden);
    compositor.round();
    assert_eq!(trusted.events().len(), 1);
}

#[test]
fn a_global_withdrawn_then_forgotten() {
    let mut compositor = Compositor::new();
    let gone = compositor.server.offer(&THING, 1, |_| true);
    let (mut client, _) = compositor.connect(Trust::Any);
    client.send(&get_registry(2));
    compositor.round();
    assert_eq!(client.events().len(), 2);
    compositor.server.withdraw(gone);
    compositor.server.withdraw(gone);
    // Not told yet, the client binds it: it is served, then learns that the global is gone.
    client.send(&bind(2, gone.number(), "test_thing", 1, 3));
    client.send(&get_registry(4));
    compositor.round();
    assert_eq!(compositor.notes.things.len(), 1);
    let events = client.events();
    let told: Vec<_> = events
        .iter()
        .map(|event| (event.object, event.opcode, event.word(0)))
        .collect();
    let first = compositor.global.number();
    assert_eq!(
        told,
        [(2, 1, gone.number()), (4, 0, first)],
        "a new registry hears of the other alone"
    );

    compositor.server.forget(gone);
    client.send(&bind(2, gone.number(), "test_thing", 1, 5));
    compositor.round();
    let events = client.events();
    assert_eq!((events[0].word(0), events[0].word(1)), (2, 0));
    assert!(client.closed);
}

/// A version that the interface does not have would make every request of the object a fault of its client's.
#[test]
fn an_object_has_a_version_of_its_interface() {
    let mut compositor = Compositor::new();
    let (_client, id, _) = compositor.join(1);
    for (asked, given) in [(0, 1), (2, 2), (9, 3)] {
        let made = compositor.server.create(id, &THING, asked);
        let object = compositor.server.object(made.expect("an object"));
        assert_eq!(object.map(|(_, version)| version), Some(given));
    }
}

/// libwayland refuses such a global: Yuna, whose compositor alone may ask for it, offers the nearest that is right.
#[test]
fn a_global_of_a_version_that_its_interface_has_not() {
    let mut compositor = Compositor::new();
    compositor.server.offer(&THING, 0, |_| true);
    compositor.server.offer(&THING, 9, |_| true);
    let (mut client, _) = compositor.connect(Trust::Any);
    client.send(&get_registry(2));
    compositor.round();
    let events = client.events();
    let versions: Vec<_> = events
        .iter()
        .map(|event| *event.body.last_chunk().expect("a version"))
        .map(u32::from_ne_bytes)
        .collect();
    assert_eq!(versions, [3, 1, 3]);
}

/// The answers of `sync` come after what the requests before it caused.
#[test]
fn a_sync_is_answered_in_its_turn() {
    let mut compositor = Compositor::new();
    let (mut client, ..) = compositor.join(1);
    let serial = compositor.server.next_serial();
    client.send(&message(THING_NUMBER, MAKE, &words(&[NEXT])));
    client.send(&message(NEXT, DESTROY, &[]));
    client.send(&sync(NEXT));
    compositor.round();
    let events = client.events();
    let told: Vec<_> = events
        .iter()
        .map(|event| (event.object, event.opcode, event.word(0)))
        .collect();
    assert_eq!(told, [(1, 1, NEXT), (NEXT, 0, serial), (1, 1, NEXT)]);
}

/// An event names the objects of its own client alone, that live and are of the interface that the protocol asks for.
#[test]
fn an_event_that_names_an_object() {
    let mut compositor = Compositor::new();
    let (mut client, id, thing) = compositor.join(1);
    let (_other, _, of_another) = compositor.join(1);
    let ended = compositor.server.create(id, &THING, 1).expect("a thing");
    compositor.server.destroy(ended);
    let registry = compositor.server.object_at(id, REGISTRY).expect("one");
    for wrong in [of_another, ended, registry] {
        let told = compositor
            .server
            .send(thing, JOINED, &[Argument::Object(Some(wrong))]);
        assert_eq!(told, Err(NotSent::Wrong));
        let told = compositor
            .server
            .send(thing, MADE, &[Argument::NewObject(wrong)]);
        assert_eq!(told, Err(NotSent::Wrong));
    }
    for right in [Some(thing), None] {
        compositor
            .server
            .send(thing, JOINED, &[Argument::Object(right)])
            .expect("sent");
    }
    compositor.round();
    let named: Vec<_> = client.events().iter().map(|event| event.word(0)).collect();
    assert_eq!(named, [THING_NUMBER, 0]);
}

/// The wire's texts hold no zero: one inside an error's is replaced, or the client would be told nothing.
#[test]
fn an_error_whose_text_holds_a_zero() {
    let mut compositor = Compositor::new();
    let (mut client, _, thing) = compositor.join(1);
    compositor.server.error(thing, 23, "a\0b");
    compositor.round();
    let events = client.events();
    assert_eq!(
        (events[0].word(1), events[0].text(2)),
        (23, "a\u{fffd}b".into())
    );
}

/// An event told as the type of another interface than its object's is a fault of the compositor, as a wrong argument is.
#[test]
fn an_event_of_another_interface_is_refused() {
    let mut compositor = Compositor::new();
    let (mut client, id, thing) = compositor.join(1);
    let server = &mut compositor.server;
    // The first event of each is a number: only their interfaces tell them apart.
    let shm = server.create(id, wl_shm::INTERFACE, 1).expect("made");
    let done = wl_callback::Event::Done { callback_data: 1 };
    assert_eq!(server.tell(shm, done), Err(NotSent::Wrong));
    // One of a later version than the object's.
    let surface = server.create(id, wl_surface::INTERFACE, 5).expect("made");
    let scale = wl_surface::Event::PreferredBufferScale { factor: 2 };
    assert_eq!(server.tell(surface, scale), Err(NotSent::Wrong));
    let output = wl_surface::Event::Enter { output: thing };
    assert_eq!(server.tell(surface, output), Err(NotSent::Wrong));
    compositor.round();
    assert!(client.events().is_empty());
}

/// Reads every request as one of `wl_surface`.
#[derive(Default)]
struct Surfaces {
    read: Vec<bool>,
}

impl Handler<()> for Surfaces {
    fn request(&mut self, _: &mut Server<()>, request: Request<'_>) {
        self.read
            .push(request.read::<wl_surface::Request>().is_some());
    }
    fn bound(&mut self, _: &mut Server<()>, _: GlobalId, _: ObjectId) {}
    fn destroyed(&mut self, _: &mut Server<()>, _: ObjectId, _: &'static Interface) {}
    fn full(&mut self, _: &mut Server<()>, _: ClientId) {}
    fn ended(&mut self, _: &mut Server<()>, _: ClientId, (): (), _: Ended) {}
}

/// `destroy` is the first request of both, without an argument.
#[test]
fn a_request_is_read_as_its_interfaces_type_alone() {
    let mut server = Server::new(UNREAD_LIMIT);
    let mut surfaces = Surfaces::default();
    let (mut client, socket) = RawClient::pair();
    let id = server.connect(socket, ());
    for interface in [wl_region::INTERFACE, wl_surface::INTERFACE] {
        let object = server.create(id, interface, 1).expect("made");
        client.send(&message(object.number(), 0, &[]));
    }
    server.readable(id, &mut surfaces);
    assert_eq!(surfaces.read, [false, true]);
}
