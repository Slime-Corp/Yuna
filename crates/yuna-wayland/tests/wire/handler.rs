//! What a compositor may do, or leave undone, while it handles a request.

use std::io::Read;
use std::os::fd::AsFd;

use yuna_wayland::wire::{
    Argument, ClientId, Ended, GlobalId, Handler, Interface, ObjectId, Request, Server,
};

use crate::client::{RawClient, get_registry, message, sync, words};
use crate::compositor::*;

/// A compositor that does one thing at each request, and notes who ended.
struct Does<F> {
    act: F,
    requests: usize,
    ended: Vec<(ClientId, Ended)>,
}

impl<F: FnMut(&mut Server<Trust>, &mut Notes, ObjectId)> Handler<Trust> for Does<F> {
    fn request(&mut self, server: &mut Server<Trust>, request: Request<'_>) {
        self.requests += 1;
        (self.act)(server, &mut Notes::default(), request.object);
    }

    fn bound(&mut self, _: &mut Server<Trust>, _: GlobalId, _: ObjectId) {}

    fn destroyed(&mut self, _: &mut Server<Trust>, _: ObjectId, _: &'static Interface) {}

    fn full(&mut self, _: &mut Server<Trust>, _: ClientId) {}

    fn ended(&mut self, _: &mut Server<Trust>, client: ClientId, _: Trust, reason: Ended) {
        self.ended.push((client, reason));
    }
}

fn does<F: FnMut(&mut Server<Trust>, &mut Notes, ObjectId)>(act: F) -> Does<F> {
    Does {
        act,
        requests: 0,
        ended: Vec::new(),
    }
}

/// The descriptor of a request whose arguments the compositor never looks at is closed: a pipe whose last writer
/// it was then ends.
#[test]
fn a_descriptor_that_nobody_takes_is_closed() {
    let mut compositor = Compositor::new();
    let (mut client, id, _) = compositor.join(1);
    let (mut reader, writer) = std::io::pipe().expect("a pipe");
    client.send_with(
        &message(THING_NUMBER, GIVE, &words(&[0])),
        &[writer.as_fd()],
    );
    drop(writer);
    let mut ignores = does(|_, _, _| {});
    compositor.server.readable(id, &mut ignores);
    assert_eq!(ignores.requests, 1);
    // It would wait without end for a writer still open.
    rustix::io::ioctl_fionbio(&reader, true).expect("not blocking");
    assert_eq!(reader.read(&mut [0]).expect("the pipe's end"), 0);
}

/// Called again from a request, the server neither reads the same client twice nor takes it from the round that
/// serves it.
#[test]
fn a_round_and_a_flush_from_within_a_request() {
    let mut compositor = Compositor::new();
    let (mut client, id, _) = compositor.join(1);
    client.send(&message(THING_NUMBER, WORK, &[]).repeat(3));
    client.send(&sync(NEXT));
    let mut nested = does(|server: &mut Server<Trust>, notes: &mut Notes, _| {
        server.readable(id, notes);
        server.flush(notes);
        assert!(notes.requests.is_empty() && notes.ended.is_empty());
    });
    compositor.server.readable(id, &mut nested);
    assert_eq!(nested.requests, 3);
    compositor.round();
    assert_eq!(client.events().len(), 2, "the answer, and its number free");
}

/// Ended from within its own request, even with a flush, a client is served no more, and told of once, at the
/// round's end.
#[test]
fn a_client_ended_from_within_its_request() {
    let mut compositor = Compositor::new();
    let (mut client, id, _) = compositor.join(1);
    client.send(&message(THING_NUMBER, WORK, &[]).repeat(3));
    let mut ends = does(
        |server: &mut Server<Trust>, notes: &mut Notes, object: ObjectId| {
            server.disconnect(object.client());
            server.flush(notes);
            assert!(notes.ended.is_empty(), "its round is not over");
        },
    );
    compositor.server.readable(id, &mut ends);
    assert_eq!(ends.requests, 1);
    assert!(matches!(ends.ended[..], [(ended, Ended::Removed)] if ended == id));
    client.events();
    assert!(client.closed);
}

/// Welcomes a client in the place of each that ends, and gives it an event at once.
struct Welcomes {
    came: Vec<RawClient>,
}

impl Handler<Trust> for Welcomes {
    fn request(&mut self, _: &mut Server<Trust>, _: Request<'_>) {}

    fn bound(&mut self, _: &mut Server<Trust>, _: GlobalId, _: ObjectId) {}

    fn destroyed(&mut self, _: &mut Server<Trust>, _: ObjectId, _: &'static Interface) {}

    fn full(&mut self, _: &mut Server<Trust>, _: ClientId) {}

    fn ended(&mut self, server: &mut Server<Trust>, _: ClientId, _: Trust, _: Ended) {
        let (client, socket) = RawClient::pair();
        let id = server.connect(socket, Trust::Any);
        let thing = server.create(id, &THING, 1).expect("a thing");
        server
            .send(thing, TICK, &[Argument::Uint(1)])
            .expect("queued");
        self.came.push(client);
    }
}

/// After a flush, nothing waits for a client that keeps up, even what the compositor said during the flush: it sleeps
/// next.
#[test]
fn what_is_told_during_a_flush_goes_with_it() {
    let mut compositor = Compositor::new();
    let (_first, first, _) = compositor.join(1);
    let (_second, second, _) = compositor.join(1);
    compositor.server.disconnect(first);
    compositor.server.disconnect(second);
    let mut welcomes = Welcomes { came: Vec::new() };
    compositor.server.flush(&mut welcomes);
    let told: Vec<_> = welcomes
        .came
        .iter_mut()
        .map(|came| came.events().len())
        .collect();
    assert_eq!(told, [1, 1]);
}

/// The place of a client that ended goes to another, which neither its identifier nor its objects' reach.
#[test]
fn the_identifiers_of_a_client_that_ended_name_nobody() {
    let mut compositor = Compositor::new();
    let (_client, gone, thing) = compositor.join(1);
    compositor.server.disconnect(gone);
    compositor.round();
    assert_eq!(compositor.notes.ended.len(), 1);

    let (mut next, id, its_thing) = compositor.join(1);
    assert_eq!(its_thing.number(), thing.number());
    assert!(compositor.server.descriptor(gone).is_none());
    assert!(compositor.server.data(gone).is_none());
    assert!(compositor.server.object(thing).is_none());
    assert!(!compositor.server.destroy(thing));
    compositor.server.disconnect(gone);
    compositor.server.error(thing, 0, "to nobody");
    next.send(&get_registry(NEXT));
    compositor.round();
    assert_eq!(next.events().len(), 1);
    assert!(compositor.server.data(id).is_some());
}
