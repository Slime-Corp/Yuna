//! One client's side of the wire: its socket, its buffers, its objects, and why it ends.

use std::collections::{BTreeSet, VecDeque};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use rustix::net::{Shutdown, shutdown};

use super::incoming::Incoming;
use super::interface::{Interface, Kind, Message};
use super::message::{self, Argument, Arguments, MAX_MESSAGE_BYTES, Parsed, Sent, Unwritable};
use super::objects::{ObjectId, Objects};
use super::outgoing::{Flushing, Outgoing};
use super::trace::{Trace, Traced};
use super::typed::TypedEvent;
use crate::protocol::wayland::wl_display;

/// A client, from its connection to its end. It never names another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClientId {
    pub(crate) slot: u32,
    /// How many clients had the slot before it.
    pub(crate) generation: u32,
}

#[cfg(test)]
impl ClientId {
    pub(crate) fn for_test(slot: u32) -> Self {
        Self {
            slot,
            generation: 0,
        }
    }
}

/// Why a client ended.
#[derive(Debug)]
pub enum Ended {
    /// It closed its side.
    Left,
    /// It broke the protocol, and was told how, if it still took events.
    Error(ProtocolError),
    /// It left more events unread than a client may.
    Unread,
    /// It sent more descriptors than its messages take.
    TooManyDescriptors,
    /// The compositor ended it.
    Removed,
    /// Its socket failed, or Yuna had no descriptor left for it.
    Failed(std::io::Error),
}

/// What a client was told of its fault, by `wl_display.error`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProtocolError {
    /// The number of the object at fault.
    pub object: u32,
    /// Its interface.
    pub interface: &'static str,
    /// The error's code, of the enumeration of that interface.
    pub code: u32,
    /// What went wrong, for whoever writes the client.
    pub message: String,
}

/// Why an event did not go. Nothing of it was sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotSent {
    /// Its object has ended, or its client has, by this event perhaps, past what it may leave unread: the event has
    /// no one to tell.
    Gone,
    /// The protocol has no such event in the object's version, or not with these arguments: a fault
    /// of the compositor.
    Wrong,
    /// It would be longer than [`MAX_MESSAGE_BYTES`], or carry more than 28 descriptors: a fault of the compositor,
    /// which cuts what it says.
    TooLong,
}

/// What writes the events of every client.
#[derive(Default)]
pub(crate) struct Writer {
    /// Where an event is written before it is queued. Its memory serves for the next.
    bytes: Vec<u8>,
    /// Told of each message, if the compositor asked for it.
    pub trace: Option<Trace>,
}

pub(crate) struct Client<C> {
    pub data: C,
    pub socket: OwnedFd,
    /// Taken while its requests are handled.
    pub incoming: Option<Incoming>,
    pub outgoing: Outgoing,
    pub objects: Objects,
    /// Whether something that waits is worth waking the client: a number that is free is not, and goes with the
    /// next event, as with libwayland.
    urgent: bool,
    /// Whether its socket was full at the last write: no flush writes until it drains. An event past
    /// the limit tries it again.
    pub full: bool,
    /// Whether the compositor was told so.
    pub told_full: bool,
    /// Its `wl_registry` objects, one or two for most: kept apart from the others, which may be many.
    pub registries: BTreeSet<ObjectId>,
    /// Whether it takes no event any more, though requests that it sent may wait.
    deaf: bool,
    /// Why it is to end, as soon as nothing uses it.
    pub ending: Option<Ended>,
}

impl<C> Client<C> {
    pub fn new(id: ClientId, socket: OwnedFd, data: C, unread_limit: usize) -> Self {
        Self {
            data,
            socket,
            incoming: Some(Incoming::new()),
            outgoing: Outgoing::new(unread_limit),
            objects: Objects::new(id),
            urgent: false,
            full: false,
            told_full: false,
            registries: BTreeSet::new(),
            deaf: false,
            ending: None,
        }
    }

    pub fn descriptor(&self) -> BorrowedFd<'_> {
        self.socket.as_fd()
    }

    /// Marks the client as ending. The first reason stays.
    pub fn end(&mut self, reason: Ended) {
        self.ending.get_or_insert(reason);
    }

    /// Queues an event of `object`, whose interface must be the event's.
    pub fn tell<E: TypedEvent>(
        &mut self,
        object: ObjectId,
        event: E,
        writer: &mut Writer,
    ) -> Result<(), NotSent> {
        event.write(|opcode, arguments| {
            self.send(object, Some(E::INTERFACE), opcode, arguments, writer)
        })
    }

    /// Queues an event of `object`, of the interface `expected` if one is.
    pub fn send(
        &mut self,
        object: ObjectId,
        expected: Option<&'static Interface>,
        opcode: u16,
        arguments: &[Sent<'_>],
        writer: &mut Writer,
    ) -> Result<(), NotSent> {
        if self.ending.is_some() {
            return Err(NotSent::Gone);
        }
        let sender = self.objects.get(object).ok_or(NotSent::Gone)?;
        if expected.is_some_and(|expected| !sender.interface.is(expected)) {
            return Err(NotSent::Wrong);
        }
        let event = sender
            .interface
            .events
            .get(usize::from(opcode))
            .filter(|event| event.since <= sender.version)
            .ok_or(NotSent::Wrong)?;
        message::write(
            &mut writer.bytes,
            object.number(),
            opcode,
            event.arguments,
            arguments,
            |argument, interface| self.suits(argument, interface),
        )
        .map_err(|error| match error {
            Unwritable::Arguments => NotSent::Wrong,
            Unwritable::TooLong => NotSent::TooLong,
        })?;
        if !self.deaf {
            if let Some(trace) = &mut writer.trace {
                let traced = Traced {
                    object,
                    interface: sender.interface,
                    message: event,
                };
                traced.event(trace, arguments, &self.objects);
            }
            self.queue(&writer.bytes, arguments);
            self.urgent = true;
        }
        if event.destructor {
            self.destroy(object, writer);
        }
        if self.deaf || self.ending.is_some() {
            return Err(NotSent::Gone);
        }
        Ok(())
    }

    /// Reads the arguments of a request, and makes the objects that it makes, in the version of the object asked.
    /// Nothing when one is not what the protocol asks for.
    pub fn read(
        &mut self,
        message: &'static Message,
        version: u32,
        body: &[u8],
        waiting: &mut VecDeque<OwnedFd>,
        arguments: &mut Arguments,
    ) -> Option<()> {
        // Every object named is looked for before any is made, so that a request cannot name one that it makes.
        arguments.read(message.arguments, body, waiting, |number, interface| {
            let (object, _) = self.objects.at(number)?;
            self.suits(object, interface).then_some(object)
        })?;
        for (kind, value) in message.arguments.iter().zip(&mut arguments.values) {
            let (Kind::NewObject { interface }, Parsed::ToMake(number)) = (kind, &*value) else {
                continue;
            };
            let made = match interface {
                Some(interface) => self.objects.insert(*number, interface, version).ok(),
                // `wl_registry.bind` alone names none: the server makes its object, once the global is known.
                None if self.objects.accepts(*number) => continue,
                None => None,
            };
            let Some(made) = made else {
                self.unmake(arguments);
                return None;
            };
            *value = Parsed::NewObject(made);
        }
        Some(())
    }

    /// Forgets the objects that a refused request made: the compositor never heard of them.
    fn unmake(&mut self, arguments: &Arguments) {
        for value in &arguments.values {
            if let Parsed::NewObject(made) = value {
                self.objects.remove(*made);
            }
        }
    }

    /// Whether `object` is one of this client's, of the interface that the protocol asks for, if it does.
    fn suits(&self, object: ObjectId, interface: Option<&'static Interface>) -> bool {
        self.objects
            .get(object)
            .is_some_and(|object| interface.is_none_or(|asked| object.interface.is(asked)))
    }

    /// Adds a message whole, or ends the client that has no room for it.
    fn queue(&mut self, message: &[u8], arguments: &[Sent<'_>]) {
        let descriptors = arguments.iter().filter_map(|argument| match argument {
            Argument::Descriptor(descriptor) => Some(*descriptor),
            _ => None,
        });
        // The client may be prompt, and the round alone long: what waits goes before it is judged, even in a socket
        // that was full, which it may have emptied since. The compositor, told that it was, still watches it.
        let count = descriptors.clone().count();
        if !self.outgoing.has_room(message.len(), count) {
            self.full = false;
            self.flush();
        }
        if self.deaf || self.ending.is_some() {
            return;
        }
        if !self.outgoing.has_room(message.len(), count) {
            self.end(Ended::Unread);
            return;
        }
        if let Err(error) = self.outgoing.push(message, descriptors) {
            self.end(Ended::Failed(error.into()));
        }
    }

    /// Ends an object, and tells its client that a number of its own is free. Whether the object lived.
    pub fn destroy(&mut self, object: ObjectId, writer: &mut Writer) -> bool {
        if self.objects.remove(object).is_none() {
            return false;
        }
        if object.is_the_clients()
            && let Some((display, _)) = self.objects.at(super::server::DISPLAY)
        {
            let urgent = self.urgent;
            let id = object.number();
            // It fails for a client that ends, which has nothing to learn.
            let _ = self.tell(display, wl_display::Event::DeleteId { id }, writer);
            // Hundreds of numbers are worth it, so that none waits without end.
            self.urgent = urgent || self.outgoing.len() > MAX_MESSAGE_BYTES;
        }
        true
    }

    /// Whether a flush of the server has something to do for the client: end it, write, or tell that its socket is full.
    pub fn is_due(&self) -> bool {
        if self.ending.is_some() {
            // While its requests are handled, the round ends it.
            return self.incoming.is_some();
        }
        self.is_to_flush() || self.full && !self.told_full
    }

    /// Whether [`Self::flush`] has something to write now.
    pub fn is_to_flush(&self) -> bool {
        self.urgent && !self.full && !self.outgoing.is_empty()
    }

    /// Writes what waits, unless its socket was full and has not drained since.
    pub fn flush(&mut self) {
        if self.full || self.outgoing.is_empty() {
            return;
        }
        match self.outgoing.flush(self.socket.as_fd()) {
            Flushing::Done => self.urgent = false,
            Flushing::Full => self.full = true,
            Flushing::Closed => {
                // The client may have left right after its last requests: they are read before its end. One that only
                // takes nothing any more can ask nothing more either: its socket ends once they are read.
                self.deaf = true;
                if let Err(error) = shutdown(&self.socket, Shutdown::Read) {
                    self.end(Ended::Failed(error.into()));
                }
            }
            Flushing::Failed(error) => self.end(Ended::Failed(error.into())),
        }
    }
}
