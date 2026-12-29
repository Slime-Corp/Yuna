//! What one client may cost: a round, its unread events, its descriptors.

use std::io::Write;
use std::os::fd::AsFd;

use rustix::io::{FdFlags, fcntl_getfd};
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
use yuna_wayland::wire::{Argument, Ended, MAX_MESSAGE_BYTES, NotSent, ObjectId};

use crate::client::{content, file, message, sync, words};
use crate::compositor::*;

fn tick(compositor: &mut Compositor, thing: ObjectId, number: u32) -> Result<(), NotSent> {
    let number = [Argument::Uint(number)];
    compositor.server.send(thing, TICK, &number)
}

/// Sends events until the client's socket is full. How many.
fn fill(compositor: &mut Compositor, thing: ObjectId) -> u32 {
    let mut sent = 0;
    while compositor.notes.full.is_empty() {
        for _ in 0..100 {
            tick(compositor, thing, sent).expect("room");
            sent += 1;
        }
        compositor.server.flush(&mut compositor.notes);
    }
    sent
}

/// A client whose socket is always full of requests has 4,096 bytes of them handled in a round, and another is
/// answered in the same round.
#[test]
fn a_client_that_floods_delays_the_others_by_a_round() {
    let mut compositor = Compositor::new();
    let (mut flooding, ..) = compositor.join(1);
    let (mut other, ..) = compositor.join(1);
    let flood = message(THING_NUMBER, WORK, &[]).repeat(8192);
    for round in 1..=20 {
        // Until its socket is full: a round takes less than it holds.
        while flooding.stream.write(&flood).is_ok() {}
        other.send(&sync(NEXT));
        compositor.round();
        let requests = compositor.notes.requests.len();
        assert!(
            requests > 0 && requests <= round * MAX_MESSAGE_BYTES / 8,
            "{requests} requests in {round} rounds"
        );
        assert_eq!(other.events().len(), 2, "round {round}");
    }
    assert!(compositor.notes.ended.is_empty());
}

/// Written in one go, messages longer together than a round are all handled, in order.
#[test]
fn a_burst_is_handled_over_several_rounds() {
    let mut compositor = Compositor::new();
    let (mut client, ..) = compositor.join(1);
    let count = 5_000;
    // Of 12 bytes: the rounds cut them in the middle.
    client.send(&message(THING_NUMBER, JOIN_ANY, &words(&[THING_NUMBER])).repeat(count));
    compositor.rounds_until_read();
    assert_eq!(compositor.notes.requests.len(), count);
}

/// The socket full is told once, nothing is written meanwhile, and everything arrives in order once it drains.
#[test]
fn a_client_that_stops_reading_is_told_the_rest_once_it_reads() {
    let mut compositor = Compositor::new();
    let (mut client, id, thing) = compositor.join(1);
    let mut sent = fill(&mut compositor, thing);
    assert!(compositor.server.is_full(id));
    for _ in 0..20_000 {
        tick(&mut compositor, thing, sent).expect("room");
        sent += 1;
    }
    compositor.server.flush(&mut compositor.notes);
    compositor.server.flush(&mut compositor.notes);
    assert_eq!(compositor.notes.full, [id], "told once");
    let (_, held) = compositor.server.unread(id).expect("a client");
    assert!(held > MAX_MESSAGE_BYTES);

    let mut received = Vec::new();
    for _ in 0..100 {
        received.extend(client.events());
        compositor.server.writable(id, &mut compositor.notes);
    }
    let numbers: Vec<_> = received.iter().map(|event| event.word(0)).collect();
    assert_eq!(numbers, (0..sent).collect::<Vec<_>>());
    let (waiting, held) = compositor.server.unread(id).expect("a client");
    assert_eq!(waiting, 0);
    assert!(held <= MAX_MESSAGE_BYTES, "{held} bytes kept");
    assert!(!compositor.server.is_full(id));
}

/// Between the socket found full and its drain told, a flush leaves it alone, though the client reads.
#[test]
fn a_full_socket_is_left_alone_until_its_drain() {
    let mut compositor = Compositor::new();
    let (mut client, id, thing) = compositor.join(1);
    fill(&mut compositor, thing);
    client.events();
    compositor.server.flush(&mut compositor.notes);
    assert_eq!(client.events(), []);
    compositor.server.writable(id, &mut compositor.notes);
    assert!(!client.events().is_empty());
}

/// A client whose socket was full, and who reads all along, is told everything even before its drain is told.
#[test]
fn a_client_that_reads_is_never_past_its_limit() {
    let mut compositor = Compositor::new();
    let (mut client, id, thing) = compositor.join(1);
    let mut sent = fill(&mut compositor, thing);
    let mut received = 0;
    // 12 bytes each: twice the limit.
    for _ in 0..2 * UNREAD_LIMIT / 12 {
        tick(&mut compositor, thing, sent).expect("room");
        sent += 1;
        if sent.is_multiple_of(1000) {
            received += client.events().len();
        }
    }
    for _ in 0..100 {
        compositor.server.writable(id, &mut compositor.notes);
        received += client.events().len();
    }
    assert_eq!(received, sent as usize);
    assert!(compositor.notes.ended.is_empty());
}

/// The error of a client whose socket was full reaches it, if it has read since.
#[test]
fn an_error_after_a_full_socket() {
    let mut compositor = Compositor::new();
    let (mut client, _, thing) = compositor.join(1);
    fill(&mut compositor, thing);
    client.events();
    compositor.server.error(thing, 23, "enough");
    compositor.server.flush(&mut compositor.notes);
    let events = client.events();
    let last = events.last().expect("events");
    assert_eq!((last.object, last.opcode, last.word(1)), (1, 0, 23));
}

/// The numbers that are free wake no client one by one, and never wait without end.
#[test]
fn many_free_numbers_go_by_themselves() {
    let mut compositor = Compositor::new();
    let (mut client, ..) = compositor.join(1);
    let mut makes_and_ends = message(THING_NUMBER, MAKE, &words(&[NEXT]));
    makes_and_ends.extend(message(NEXT, DESTROY, &[]));
    client.send(&makes_and_ends);
    compositor.round();
    assert_eq!(client.events(), []);
    client.send(&makes_and_ends.repeat(400));
    compositor.rounds_until_read();
    assert!(client.events().len() > 300);
}

/// The socket found full as an event is queued, not by a flush, is told too.
#[test]
fn a_socket_found_full_between_two_flushes_is_told() {
    let mut compositor = Compositor::new();
    let (mut client, id, thing) = compositor.join(1);
    // Over the limit at once: the wire writes what it can to make room.
    let mut sent = 0;
    while !compositor.server.is_full(id) {
        tick(&mut compositor, thing, sent).expect("room");
        sent += 1;
    }
    assert!(compositor.notes.full.is_empty());
    compositor.server.flush(&mut compositor.notes);
    assert_eq!(compositor.notes.full, [id]);
    client.events();
    compositor.server.writable(id, &mut compositor.notes);
    assert_eq!(
        compositor.notes.full,
        [id, id],
        "full again: 1 MiB is several sockets full"
    );
}

#[test]
fn a_client_past_its_limit_of_unread_events_ends_alone() {
    let mut compositor = Compositor::new();
    let (mut other, ..) = compositor.join(1);
    let (_client, id, thing) = compositor.join(1);
    let mut most = 0;
    while tick(&mut compositor, thing, 0).is_ok() {
        let (waiting, held) = compositor.server.unread(id).expect("a client");
        most = most.max(waiting);
        assert!(held <= UNREAD_LIMIT);
    }
    assert!(most > UNREAD_LIMIT - 12, "{most} bytes");
    assert_eq!(tick(&mut compositor, thing, 0), Err(NotSent::Gone));
    compositor.server.flush(&mut compositor.notes);
    assert!(matches!(compositor.notes.ended[..], [(ended, Ended::Unread)] if ended == id));
    other.send(&sync(NEXT));
    compositor.round();
    assert_eq!(other.events().len(), 2);
}

/// Of the events that a client does not take, 1,024 descriptors wait at most.
#[test]
fn descriptors_that_a_client_does_not_take_are_bounded() {
    allow_descriptors(3000);
    let mut compositor = Compositor::new();
    let (_client, id, thing) = compositor.join(1);
    fill(&mut compositor, thing);
    let given = file("");
    let given = [Argument::Descriptor(given.as_fd())];
    for _ in 0..1024 {
        compositor.server.send(thing, GIVEN, &given).expect("room");
    }
    assert_eq!(
        compositor.server.send(thing, GIVEN, &given),
        Err(NotSent::Gone)
    );
    compositor.server.flush(&mut compositor.notes);
    assert!(matches!(compositor.notes.ended[..], [(ended, Ended::Unread)] if ended == id));
}

/// Lets this process hold so many descriptors, if the machine does.
fn allow_descriptors(count: u64) {
    let limit = getrlimit(Resource::Nofile);
    if limit.current.is_some_and(|current| current < count) {
        let limit = Rlimit {
            current: Some(count),
            ..limit
        };
        setrlimit(Resource::Nofile, limit).expect("the machine lets a process have so many");
    }
}

/// 28 go with one write: 100 take several.
#[test]
fn descriptors_past_what_a_write_carries_arrive_in_order() {
    let mut compositor = Compositor::new();
    let (mut client, _, thing) = compositor.join(1);
    let count = 100;
    for number in 0..count {
        let given = file(&number.to_string());
        let given = [Argument::Descriptor(given.as_fd())];
        compositor.server.send(thing, GIVEN, &given).expect("room");
    }
    compositor.server.flush(&mut compositor.notes);
    assert_eq!(client.events().len(), count);
    let came: Vec<_> = client.descriptors.drain(..).map(content).collect();
    let sent: Vec<_> = (0..count).map(|number| number.to_string()).collect();
    assert_eq!(came, sent);
}

#[test]
fn a_clients_descriptors_go_to_their_messages() {
    let mut compositor = Compositor::new();
    let (mut client, ..) = compositor.join(1);
    let files: Vec<_> = (0..28).map(|number| file(&number.to_string())).collect();
    let give = |number| message(THING_NUMBER, GIVE, &words(&[number]));
    let ahead: Vec<_> = files.iter().map(AsFd::as_fd).collect();
    // All with the first byte, as a client with a backlog sends them.
    let bytes: Vec<u8> = (0..28).flat_map(give).collect();
    client.send_with(&bytes[..1], &ahead);
    client.send(&bytes[1..]);
    compositor.rounds_until_read();
    assert_eq!(compositor.notes.requests.len(), 28);
    let came: Vec<_> = compositor
        .notes
        .descriptors
        .drain(..)
        .map(content)
        .collect();
    let sent: Vec<_> = (0..28).map(|number| number.to_string()).collect();
    assert_eq!(came, sent);
}

/// A message takes the descriptors that wait first, whichever message they came with, and two keep their order.
#[test]
fn a_message_takes_two_descriptors_that_came_earlier() {
    let mut compositor = Compositor::new();
    let (mut client, ..) = compositor.join(1);
    let files = ["a", "b", "c"].map(file);
    let work = message(THING_NUMBER, WORK, &[]);
    client.send_with(&work, &[files[0].as_fd(), files[1].as_fd()]);
    client.send_with(&message(THING_NUMBER, GIVE_TWO, &[]), &[files[2].as_fd()]);
    compositor.rounds_until_read();
    let taken = compositor.notes.descriptors.drain(..).map(content);
    assert_eq!(taken.collect::<Vec<_>>(), ["a", "b"]);
}

/// As with libwayland, whose clients send no more at once: the others are lost.
#[test]
fn a_read_takes_28_descriptors() {
    let mut compositor = Compositor::new();
    let (mut client, ..) = compositor.join(1);
    let given = file("");
    client.send_with(
        &message(THING_NUMBER, GIVE, &words(&[0])).repeat(30),
        &[given.as_fd(); 30],
    );
    compositor.rounds_until_read();
    assert_eq!(compositor.notes.descriptors.len(), 28);
    assert!(matches!(compositor.notes.ended[..], [(_, Ended::Error(_))]));
}

/// The programs that Yuna starts get none of a client's descriptors.
#[test]
fn a_clients_descriptors_close_on_exec() {
    let mut compositor = Compositor::new();
    let (mut client, ..) = compositor.join(1);
    let given = file("");
    client.send_with(&message(THING_NUMBER, GIVE, &words(&[0])), &[given.as_fd()]);
    compositor.round();
    let flags = fcntl_getfd(&compositor.notes.descriptors[0]).expect("its flags");
    assert!(flags.contains(FdFlags::CLOEXEC));
}

#[test]
fn descriptors_that_no_message_takes_are_bounded() {
    allow_descriptors(3000);
    let mut compositor = Compositor::new();
    let (mut client, id, _) = compositor.join(1);
    let given = file("");
    let many = [given.as_fd(); 28];
    // 1,024 may wait: 36 times 28 is under, 37 over.
    for _ in 0..36 {
        client.send_with(&message(THING_NUMBER, WORK, &[]), &many);
    }
    compositor.rounds_until_read();
    assert!(compositor.notes.ended.is_empty());
    assert_eq!(compositor.notes.requests.len(), 36);
    client.send_with(&message(THING_NUMBER, WORK, &[]), &many);
    compositor.rounds_until_read();
    let ended = &compositor.notes.ended[..];
    assert!(matches!(ended, [(ended, Ended::TooManyDescriptors)] if *ended == id));
}
