//! What happens with as many descriptors as a client may have wait, and once they run out, for Yuna or for its whole
//! user. In a program of its own, whose limit it changes: a test beside it would run out of them.

#[path = "wire/client.rs"]
#[allow(dead_code, reason = "shared with the wire's tests")]
mod client;
#[path = "wire/compositor.rs"]
#[allow(dead_code, reason = "shared with the wire's tests")]
mod compositor;
#[path = "wire/typed.rs"]
#[allow(dead_code, reason = "shared with the wire's tests")]
mod typed;

use std::os::fd::{AsFd, OwnedFd};

use rustix::io::Errno;
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
use yuna_wayland::wire::{Argument, Ended, NotSent};

use client::{RawClient, file, message, sync, words};
use compositor::*;

/// The descriptors that this program may hold, and its user have on their way in sockets.
const LIMIT: u64 = 300;

fn failed_with(compositor: &Compositor, errno: Errno) -> bool {
    let of = |error: &std::io::Error| error.raw_os_error() == Some(errno.raw_os_error());
    matches!(&compositor.notes.ended[..], [(_, Ended::Failed(error))] if of(error))
}

/// Lets this program hold `count` descriptors, or all that the machine allows. The kernel compares the same number with
/// those on their way of the whole user: what a test sends goes under the higher limit, so that what other programs do
/// changes nothing.
fn allow(count: Option<u64>) {
    let limit = getrlimit(Resource::Nofile);
    let current = count.or(limit.maximum);
    setrlimit(Resource::Nofile, Rlimit { current, ..limit }).expect("a limit");
}

/// One test: the limit is the whole program's.
#[test]
fn descriptors_are_bounded_and_a_client_ends_where_they_run_out() {
    those_that_a_client_does_not_take_are_bounded();
    those_that_no_message_takes_are_bounded();
    too_many_on_their_way();
    none_left_to_receive();
    none_left_to_send();
}

/// Of the events that a client does not take, 1,024 descriptors wait at most.
fn those_that_a_client_does_not_take_are_bounded() {
    allow(None);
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

fn those_that_no_message_takes_are_bounded() {
    allow(None);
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

/// The kernel refuses an event's descriptor while the user has too many in sockets, whoever sent them.
fn too_many_on_their_way() {
    allow(None);
    let mut compositor = Compositor::new();
    let (mut other, ..) = compositor.join(1);
    let (mut client, _, thing) = compositor.join(1);
    let given = file("");
    let (mut sender, _never_reads) = RawClient::pair();
    for _ in 0..=LIMIT / 28 {
        sender.send_with(b"x", &[given.as_fd(); 28]);
    }
    allow(Some(LIMIT));
    let given = [Argument::Descriptor(given.as_fd())];
    compositor
        .server
        .send(thing, GIVEN, &given)
        .expect("queued");
    compositor.server.flush(&mut compositor.notes);
    assert!(failed_with(&compositor, Errno::TOOMANYREFS));
    client.events();
    assert!(client.closed, "it is not left without an answer");
    other.send(&sync(NEXT));
    compositor.round();
    assert_eq!(other.events().len(), 2);
}

/// The kernel drops what it cannot give: the client's message is right, and is not said to be wrong.
fn none_left_to_receive() {
    allow(None);
    let mut compositor = Compositor::new();
    let (mut client, ..) = compositor.join(1);
    let given = file("");
    client.send_with(&message(THING_NUMBER, GIVE, &words(&[0])), &[given.as_fd()]);
    allow(Some(LIMIT));
    let _held = all_that_are_left(&given);
    compositor.round();
    assert!(failed_with(&compositor, Errno::MFILE));
    assert_eq!(client.events(), []);
    assert!(client.closed);
}

/// An event holds a copy of its descriptor until it goes: without one the client would wait for it for ever.
fn none_left_to_send() {
    allow(None);
    let mut compositor = Compositor::new();
    let (mut client, _, thing) = compositor.join(1);
    let given = file("");
    allow(Some(LIMIT));
    let _held = all_that_are_left(&given);
    let sent = [Argument::Descriptor(given.as_fd())];
    assert_eq!(
        compositor.server.send(thing, GIVEN, &sent),
        Err(NotSent::Gone)
    );
    compositor.server.flush(&mut compositor.notes);
    assert!(failed_with(&compositor, Errno::MFILE));
    assert_eq!(client.events(), []);
    assert!(client.closed);
}

fn all_that_are_left(given: &OwnedFd) -> Vec<OwnedFd> {
    std::iter::from_fn(|| given.try_clone().ok()).collect()
}
