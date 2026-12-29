//! The clients, what Yuna offers them, and the handling of their requests.

use std::collections::BTreeSet;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::ptr;

use super::client::{Client, ClientId, Ended, NotSent, ProtocolError, Writer};
use super::incoming::{Incoming, Reading, Taken};
use super::interface::{Interface, Message};
use super::message::{Arguments, HEADER_BYTES, Header, MAX_MESSAGE_BYTES, Parsed, Sent};
use super::objects::ObjectId;
use super::trace::{Trace, Traced};
use super::typed::{TypedEvent, TypedRequest, Values};
use crate::protocol::wayland::{wl_callback, wl_display, wl_fixes, wl_registry};

/// The number of `wl_display`, which every client has from its connection.
pub(crate) const DISPLAY: u32 = 1;

/// The codes of `wl_display.error` that concern any object.
const INVALID_OBJECT: u32 = wl_display::Error::InvalidObject as u32;
const INVALID_METHOD: u32 = wl_display::Error::InvalidMethod as u32;

/// The longest text of an error, in bytes: enough for a sentence, and always room for it in a message.
const MAX_ERROR_TEXT: usize = 1000;

/// What Yuna offers to its clients, such as an output. Its number on the wire is never used again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GlobalId(u32);

impl GlobalId {
    /// Its number on the wire, its *name* in the protocol.
    pub fn number(self) -> u32 {
        self.0
    }
}

struct Global<C> {
    id: GlobalId,
    interface: &'static Interface,
    version: u32,
    visible: fn(&C) -> bool,
    /// Once clients are told that it is gone: the registries from which it may still be bound, since their client has
    /// neither said that it knows nor destroyed them.
    withdrawn: Option<BTreeSet<ObjectId>>,
}

impl<C> Global<C> {
    /// Whether it is gone and no client may bind it any more.
    fn is_over(&self) -> bool {
        self.withdrawn.as_ref().is_some_and(BTreeSet::is_empty)
    }
}

/// A request that a client made, checked: it is one of its object's, in its version, and its arguments are
/// those that the protocol names.
pub struct Request<'a> {
    /// The object asked. It ends once the request is handled, if the request is a destructor.
    pub object: ObjectId,
    /// Its interface.
    pub interface: &'static Interface,
    /// The request's place among its interface's.
    pub opcode: u16,
    body: &'a [u8],
    arguments: &'a mut Arguments,
}

impl<'a> Request<'a> {
    /// What the protocol says of the request.
    pub fn message(&self) -> &'static Message {
        &self.interface.requests[usize::from(self.opcode)]
    }

    /// Its arguments, in order. A descriptor that is not taken is closed.
    #[inline]
    pub fn into_arguments(self) -> Values<'a> {
        Values {
            body: self.body,
            values: self.arguments.values.iter(),
            descriptors: self.arguments.descriptors.drain(..),
        }
    }

    /// The request as its type. Nothing if its object is of another interface.
    #[inline]
    pub fn read<R: TypedRequest<'a>>(self) -> Option<R> {
        if !self.interface.is(R::INTERFACE) {
            return None;
        }
        R::read(self.opcode, &mut self.into_arguments())
    }
}

/// What the compositor does of what clients ask. Each method is given the server, to answer at once: a
/// request is handled whole before the next is read.
pub trait Handler<C> {
    /// A client asked something of an object.
    fn request(&mut self, server: &mut Server<C>, request: Request<'_>);

    /// A client bound a global: `object` is its new object.
    fn bound(&mut self, server: &mut Server<C>, global: GlobalId, object: ObjectId);

    /// An object ended, by a request that destroys it or with its client. Those that the compositor ends
    /// itself are not told, nor the wire's own.
    fn destroyed(
        &mut self,
        server: &mut Server<C>,
        object: ObjectId,
        interface: &'static Interface,
    );

    /// A client's socket is full: the compositor calls [`Server::writable`] once it drains.
    fn full(&mut self, server: &mut Server<C>, client: ClientId);

    /// A client ended, after its objects. `data` is what [`Server::connect`] was given. No client is connected from
    /// here: [`Server::flush`] goes on until nothing is due, and would not end if each that ended made another.
    fn ended(&mut self, server: &mut Server<C>, client: ClientId, data: C, reason: Ended);
}

/// A place for a client.
struct Slot<C> {
    generation: u32,
    client: Option<Client<C>>,
}

/// Every client's side of the wire. `C` is what the compositor knows of a client from its connection.
pub struct Server<C> {
    slots: Vec<Slot<C>>,
    globals: Vec<Global<C>>,
    next_global: u32,
    serial: u32,
    unread_limit: usize,
    writer: Writer,
}

impl<C> Server<C> {
    /// A server without a client nor a global. `unread_limit`: the most bytes of events that one client
    /// may leave unread, past which it ends; [`MAX_MESSAGE_BYTES`] at least.
    pub fn new(unread_limit: usize) -> Self {
        Self {
            slots: Vec::new(),
            globals: Vec::new(),
            next_global: 1,
            serial: 0,
            unread_limit: unread_limit.max(MAX_MESSAGE_BYTES),
            writer: Writer::default(),
        }
    }

    /// Has `trace` told of every message, read or written, or none: as libwayland's `WAYLAND_DEBUG=server`. A request
    /// of a wrong form is not told, but the error that answers it is. What a client says in it is made harmless to read.
    pub fn set_trace(&mut self, trace: Option<Trace>) {
        self.writer.trace = trace;
    }

    // The clients.

    /// Takes a client's connected socket, a stream. The caller watches [`Self::descriptor`].
    pub fn connect(&mut self, socket: OwnedFd, data: C) -> ClientId {
        let free = self.slots.iter().position(|slot| slot.client.is_none());
        let place = free.unwrap_or_else(|| {
            self.slots.push(Slot {
                generation: 0,
                client: None,
            });
            self.slots.len() - 1
        });
        let slot = &mut self.slots[place];
        let id = ClientId {
            slot: u32::try_from(place).expect("a process has fewer descriptors than 2^32"),
            generation: slot.generation,
        };
        let mut client = Client::new(id, socket, data, self.unread_limit);
        client
            .objects
            .insert(
                DISPLAY,
                wl_display::INTERFACE,
                wl_display::INTERFACE.version,
            )
            .expect("a new client has no object");
        slot.client = Some(client);
        id
    }

    fn client(&self, id: ClientId) -> Option<&Client<C>> {
        let slot = self.slots.get(id.slot as usize)?;
        slot.client
            .as_ref()
            .filter(|_| slot.generation == id.generation)
    }

    fn client_mut(&mut self, id: ClientId) -> Option<&mut Client<C>> {
        self.client_and_writer(id).map(|(client, _)| client)
    }

    fn client_and_writer(&mut self, id: ClientId) -> Option<(&mut Client<C>, &mut Writer)> {
        let slot = self.slots.get_mut(id.slot as usize)?;
        let client = slot
            .client
            .as_mut()
            .filter(|_| slot.generation == id.generation)?;
        Some((client, &mut self.writer))
    }

    /// The clients that are connected.
    pub fn clients(&self) -> impl Iterator<Item = ClientId> {
        (0..).zip(&self.slots).filter_map(|(place, slot)| {
            slot.client.as_ref().map(|_| ClientId {
                slot: place,
                generation: slot.generation,
            })
        })
    }

    /// The client's socket, to watch: call [`Self::readable`] when bytes wait in it.
    pub fn descriptor(&self, client: ClientId) -> Option<BorrowedFd<'_>> {
        self.client(client).map(Client::descriptor)
    }

    /// What the compositor knows of the client.
    pub fn data(&self, client: ClientId) -> Option<&C> {
        self.client(client).map(|client| &client.data)
    }

    /// The bytes of events that the client has not taken, and the memory held for them.
    pub fn unread(&self, client: ClientId) -> Option<(usize, usize)> {
        self.client(client)
            .map(|client| (client.outgoing.len(), client.outgoing.capacity()))
    }

    /// Whether the client's socket was full at the last flush, and has not drained since.
    pub fn is_full(&self, client: ClientId) -> bool {
        self.client(client).is_some_and(|client| client.full)
    }

    /// Ends a client, at the end of its round or at the next flush.
    pub fn disconnect(&mut self, client: ClientId) {
        if let Some(client) = self.client_mut(client) {
            client.end(Ended::Removed);
        }
    }

    // The objects.

    /// The interface and the version of an object that lives.
    pub fn object(&self, object: ObjectId) -> Option<(&'static Interface, u32)> {
        let object = self.client(object.client())?.objects.get(object)?;
        Some((object.interface, object.version))
    }

    /// The object of `client` that has this number.
    pub fn object_at(&self, client: ClientId, number: u32) -> Option<ObjectId> {
        Some(self.client(client)?.objects.at(number)?.0)
    }

    /// Makes an object for a client, which an event then gives it. `version` is from 1 to the interface's own: another
    /// is taken for the nearest of these. Nothing for a client that ended or that has no number left.
    pub fn create(
        &mut self,
        client: ClientId,
        interface: &'static Interface,
        version: u32,
    ) -> Option<ObjectId> {
        let client = self.client_mut(client)?;
        client.objects.create(interface, version).ok()
    }

    /// Ends an object. Whether it lived.
    pub fn destroy(&mut self, object: ObjectId) -> bool {
        let Some((client, writer)) = self.client_and_writer(object.client()) else {
            return false;
        };
        let was_a_registry = client.registries.remove(&object);
        let lived = client.destroy(object, writer);
        if was_a_registry {
            self.forget_registries([object]);
        }
        lived
    }

    // What clients are told.

    /// Queues an event, sent at the next flush. An event that is a destructor ends its object.
    pub fn send(
        &mut self,
        object: ObjectId,
        opcode: u16,
        arguments: &[Sent<'_>],
    ) -> Result<(), NotSent> {
        let (client, writer) = self
            .client_and_writer(object.client())
            .ok_or(NotSent::Gone)?;
        client.send(object, None, opcode, arguments, writer)
    }

    /// Queues an event given as its type, as [`Self::send`] does.
    pub fn tell<E: TypedEvent>(&mut self, object: ObjectId, event: E) -> Result<(), NotSent> {
        let (client, writer) = self
            .client_and_writer(object.client())
            .ok_or(NotSent::Gone)?;
        client.tell(object, event, writer)
    }

    /// Tells a client that it broke the protocol, then ends it, at the end of its round or at the next
    /// flush. `code` is of the enumeration of the object's interface; for an object that has ended, which
    /// the client could not recognise, it is told of `wl_display` with its code for a wrong object. A
    /// client that ends already is told nothing more.
    pub fn error(&mut self, object: ObjectId, code: u32, message: &str) {
        let end = message.floor_char_boundary(MAX_ERROR_TEXT);
        let text = message[..end].replace('\0', "\u{fffd}");
        let Some((client, writer)) = self.client_and_writer(object.client()) else {
            return;
        };
        if client.ending.is_some() {
            return;
        }
        let Some((display, its_own)) = client.objects.at(DISPLAY) else {
            return;
        };
        let (object_id, culprit, code) = match client.objects.get(object) {
            Some(culprit) => (object, culprit, code),
            None => (display, its_own, INVALID_OBJECT),
        };
        let error = wl_display::Event::Error {
            object_id,
            code,
            message: text.as_bytes(),
        };
        // One that reads nothing may have no room for it, and is then said to end for that: its fault is the reason still.
        let _ = client.tell(display, error, writer);
        client.ending = Some(Ended::Error(ProtocolError {
            object: object_id.number(),
            interface: culprit.interface.name,
            code,
            message: text,
        }));
    }

    /// The number of the last thing that happened, which `wl_display.sync` gives its client.
    pub fn serial(&self) -> u32 {
        self.serial
    }

    /// The number of a new thing that happens. After the last number comes 0.
    pub fn next_serial(&mut self) -> u32 {
        self.serial = self.serial.wrapping_add(1);
        self.serial
    }

    // The globals.

    /// Offers a global, and tells every client that may see it. `version` is from 1 to the interface's own: another is
    /// taken for the nearest of these. `visible` answers the same for the whole life of a client.
    ///
    /// The wire answers the objects of [`wl_fixes`] itself, once the compositor offers it: they are not told to the
    /// handler.
    pub fn offer(
        &mut self,
        interface: &'static Interface,
        version: u32,
        visible: fn(&C) -> bool,
    ) -> GlobalId {
        let version = interface.nearest(version);
        let id = GlobalId(self.next_global);
        self.next_global = self
            .next_global
            .checked_add(1)
            .expect("no Yuna offers 2^32 globals");
        self.globals.push(Global {
            id,
            interface,
            version,
            visible,
            withdrawn: None,
        });
        self.tell_registries(visible, announcement(id, interface, version));
        id
    }

    /// Tells the clients that a global is gone. One that had not heard so may still bind it, until each has said that
    /// it knows, by `wl_fixes.ack_global_remove`, or left: the global is then forgotten. Few clients say so: the
    /// compositor calls [`Self::forget`] after a time that it chooses, long enough for those that do: one that
    /// acknowledges a global forgotten breaks the protocol.
    pub fn withdraw(&mut self, global: GlobalId) {
        let Some(known) = self
            .globals
            .iter_mut()
            .find(|known| known.id == global && known.withdrawn.is_none())
        else {
            return;
        };
        let visible = known.visible;
        let clients = self.slots.iter().filter_map(|slot| slot.client.as_ref());
        // Each was told of the global, when it was offered or when the registry was made.
        let told = clients
            .filter(|client| visible(&client.data))
            .flat_map(|client| client.registries.iter().copied());
        known.withdrawn = Some(told.collect());
        self.tell_registries(visible, wl_registry::Event::GlobalRemove { name: global.0 });
        self.globals.retain(|known| !known.is_over());
    }

    /// Whether the global is offered, or withdrawn and not forgotten yet: a client may still bind it.
    pub fn is_known(&self, global: GlobalId) -> bool {
        self.globals.iter().any(|known| known.id == global)
    }

    /// Forgets a global, withdrawn first if it was not: a client that binds it from now on breaks the protocol.
    pub fn forget(&mut self, global: GlobalId) {
        self.withdraw(global);
        self.globals.retain(|known| known.id != global);
    }

    fn tell_registries(&mut self, visible: fn(&C) -> bool, event: wl_registry::Event<'_>) {
        let clients = self
            .slots
            .iter_mut()
            .filter_map(|slot| slot.client.as_mut());
        for client in clients.filter(|client| visible(&client.data)) {
            // An event ends no registry.
            let registries = std::mem::take(&mut client.registries);
            for &registry in &registries {
                // It fails for a client that ends.
                let _ = client.tell(registry, event, &mut self.writer);
            }
            client.registries = registries;
        }
    }

    /// Takes the registries that ended from those that may still bind a global that is gone.
    fn forget_registries(&mut self, ended: impl IntoIterator<Item = ObjectId>) {
        // By their names: a client may have a great many, and the others' are not to be looked at.
        for registry in ended {
            for registries in self
                .globals
                .iter_mut()
                .filter_map(|it| it.withdrawn.as_mut())
            {
                registries.remove(&registry);
            }
        }
        self.globals.retain(|global| !global.is_over());
    }

    /// `wl_fixes.ack_global_remove`: no client binds the global of this number from this registry any more. Whether the
    /// global was gone, and that not said yet.
    fn acknowledge(&mut self, registry: ObjectId, name: u32) -> bool {
        let global = self.globals.iter_mut().find(|global| global.id.0 == name);
        let registries = global.and_then(|global| global.withdrawn.as_mut());
        let acknowledged = registries.is_some_and(|registries| registries.remove(&registry));
        self.globals.retain(|global| !global.is_over());
        acknowledged
    }

    // The rounds.

    /// Reads a client's socket once, and handles every request that is whole: one round. It reads
    /// [`MAX_MESSAGE_BYTES`] at most, so a client that floods holds the others for that much; what is
    /// left in its socket makes the socket readable again.
    pub fn readable(&mut self, client: ClientId, handler: &mut impl Handler<C>) {
        let Some(state) = self.client_mut(client) else {
            return;
        };
        // Taken already by a round of this client's that this one is called from.
        let Some(mut incoming) = state.incoming.take() else {
            return;
        };
        match incoming.receive(state.descriptor()) {
            Reading::Some => self.handle_all(client, &mut incoming, handler),
            Reading::Nothing => {}
            Reading::End => state.end(Ended::Left),
            Reading::TooManyDescriptors => state.end(Ended::TooManyDescriptors),
            Reading::Failed(error) => state.end(Ended::Failed(error.into())),
        }
        if let Some(state) = self.client_mut(client) {
            state.incoming = Some(incoming);
            if state.ending.is_some() {
                self.finish(client, handler);
            }
        }
    }

    /// The client's socket drained: writes what waits. The caller stops watching for it, unless
    /// [`Handler::full`] says that it is full again.
    pub fn writable(&mut self, client: ClientId, handler: &mut impl Handler<C>) {
        if let Some(state) = self.client_mut(client) {
            state.full = false;
            state.told_full = false;
        }
        self.flush_one(client, handler);
    }

    /// Writes what waits for every client, but those whose socket is full. Called at the end of each round of
    /// the event loop. The numbers that are free again wake no client: they go with its next event.
    pub fn flush(&mut self, handler: &mut impl Handler<C>) {
        // Again while something was due: the handler, told of an end, may tell a client whose turn has passed.
        let mut again = true;
        while again {
            again = false;
            let mut place = 0;
            while let Some(slot) = self.slots.get(place) {
                if slot.client.as_ref().is_some_and(Client::is_due) {
                    let client = ClientId {
                        slot: u32::try_from(place).expect("made from a u32"),
                        generation: slot.generation,
                    };
                    self.flush_one(client, handler);
                    again = true;
                }
                place += 1;
            }
        }
    }

    fn flush_one(&mut self, client: ClientId, handler: &mut impl Handler<C>) {
        let Some(state) = self.client_mut(client) else {
            return;
        };
        if state.ending.is_some() {
            // While its requests are handled, the round ends it.
            if state.incoming.is_some() {
                self.finish(client, handler);
            }
            return;
        }
        if state.is_to_flush() {
            state.flush();
        }
        if state.full && !state.told_full {
            state.told_full = true;
            handler.full(self, client);
        }
    }

    /// Ends a client marked so: its last events, its error among them, are written if its socket has room.
    fn finish(&mut self, id: ClientId, handler: &mut impl Handler<C>) {
        let slot = &mut self.slots[id.slot as usize];
        let Some(mut client) = slot.client.take() else {
            return;
        };
        slot.generation = slot.generation.wrapping_add(1);
        client.full = false;
        client.flush();
        let Client {
            data,
            socket,
            objects,
            ending,
            registries,
            ..
        } = client;
        // Before the handler runs, which may take long: the client learns at once that it ended.
        drop(socket);
        self.forget_registries(registries);
        for (object, known) in objects.iter() {
            if !is_the_wires(known.interface) {
                handler.destroyed(self, object, known.interface);
            }
        }
        let reason = ending.unwrap_or(Ended::Removed);
        handler.ended(self, id, data, reason);
    }

    /// Handles the requests that are whole, until the client ends.
    fn handle_all(
        &mut self,
        client: ClientId,
        incoming: &mut Incoming,
        handler: &mut impl Handler<C>,
    ) {
        while let Some(header) = incoming.header()
            && self.serves(client)
        {
            match self.check(client, header, incoming) {
                Ok(Some(checked)) => self.handle(checked, handler),
                Ok(None) => return,
                Err(Fault { object, code, text }) => self.error(object, code, &text),
            }
            incoming.arguments.clear();
        }
    }

    /// Whether the client is there, and stays.
    fn serves(&self, client: ClientId) -> bool {
        self.client(client)
            .is_some_and(|client| client.ending.is_none())
    }

    /// Takes the next message, and checks it in libwayland's order, so that a message with two faults has the
    /// same answer. Nothing while the message is not whole.
    fn check<'a>(
        &mut self,
        client: ClientId,
        header: Header,
        incoming: &'a mut Incoming,
    ) -> Result<Option<Checked<'a>>, Fault> {
        let Some((state, writer)) = self.client_and_writer(client) else {
            return Ok(None);
        };
        let Some((display, _)) = state.objects.at(DISPLAY) else {
            return Ok(None);
        };
        let fault = |code, text| Fault {
            object: display,
            code,
            text,
        };
        let size = usize::from(header.size);
        if size > MAX_MESSAGE_BYTES {
            let text = format!("a message of {size} bytes, over the {MAX_MESSAGE_BYTES} allowed");
            return Err(fault(INVALID_METHOD, text));
        }
        let Some(Taken {
            body,
            waiting,
            arguments,
        }) = incoming.take(header)
        else {
            return Ok(None);
        };
        let Some((object, target)) = state.objects.at(header.object) else {
            let text = format!("no object {}", header.object);
            return Err(fault(INVALID_OBJECT, text));
        };
        // Written for a fault alone.
        let name = || format!("{}#{}", target.interface.name, header.object);
        let requests = target.interface.requests;
        let Some(message) = requests.get(usize::from(header.opcode)) else {
            let text = format!("{} has no request {}", name(), header.opcode);
            return Err(fault(INVALID_METHOD, text));
        };
        if target.version < message.since {
            let text = format!(
                "{}.{} came with version {}, and the object has version {}",
                name(),
                message.name,
                message.since,
                target.version
            );
            return Err(fault(INVALID_METHOD, text));
        }

        let wrong_form = || {
            let text = format!("{}.{} has arguments of a wrong form", name(), message.name);
            fault(INVALID_METHOD, text)
        };
        // It would never be passed: the next message would start where it does.
        if size < HEADER_BYTES {
            return Err(wrong_form());
        }
        state
            .read(message, target.version, body, waiting, arguments)
            .ok_or_else(wrong_form)?;
        let interface = target.interface;
        if let Some(trace) = &mut writer.trace {
            let traced = Traced {
                object,
                interface,
                message,
            };
            traced.request(trace, body, arguments, &state.objects);
        }
        if ptr::eq(interface, wl_registry::INTERFACE) {
            return match self.bind(object, body, arguments) {
                Ok((global, object)) => Ok(Some(Checked::Bound(global, object))),
                Err(Refusal::WrongForm) => Err(wrong_form()),
                Err(Refusal::Global(text)) => Err(Fault {
                    object,
                    code: INVALID_OBJECT,
                    text,
                }),
            };
        }
        let request = Request {
            object,
            interface,
            opcode: header.opcode,
            body,
            arguments,
        };
        Ok(Some(if ptr::eq(interface, wl_display::INTERFACE) {
            Checked::Display(request.read().ok_or_else(wrong_form)?)
        } else if ptr::eq(interface, wl_fixes::INTERFACE) {
            Checked::Fixes(object, request.read().ok_or_else(wrong_form)?)
        } else {
            Checked::Request(request)
        }))
    }

    /// Checks `wl_registry.bind`, its only request, and makes the object.
    fn bind(
        &mut self,
        registry: ObjectId,
        body: &[u8],
        arguments: &Arguments,
    ) -> Result<(GlobalId, ObjectId), Refusal> {
        let [
            Parsed::Uint(name),
            Parsed::Text(Some(asked)),
            Parsed::Uint(version),
            Parsed::ToMake(number),
        ] = &arguments.values[..]
        else {
            return Err(Refusal::WrongForm);
        };
        let (name, asked, version, number) = (*name, &body[asked.clone()], *version, *number);
        let globals = &self.globals;
        let state = self
            .slots
            .get_mut(registry.client().slot as usize)
            .and_then(|slot| slot.client.as_mut())
            .ok_or(Refusal::WrongForm)?;
        let known = globals
            .iter()
            .find(|global| global.id.0 == name && (global.visible)(&state.data));
        let asked = String::from_utf8_lossy(asked);
        // What the client chose goes in the error, which the compositor may write where a terminal reads it.
        let shown = asked.escape_debug();
        let global = match known {
            None => Err(format!("no global {name} ({shown})")),
            Some(global) if global.interface.name != asked => Err(format!(
                "global {name} is {}, not {shown}",
                global.interface.name
            )),
            Some(_) if version == 0 => Err(format!("global {name} ({shown}) has no version 0")),
            Some(global) if version > global.version => Err(format!(
                "global {name} ({shown}) has versions up to {}, not {version}",
                global.version
            )),
            Some(global) => Ok(global),
        }
        .map_err(Refusal::Global)?;
        let object = state
            .objects
            .insert(number, global.interface, version)
            .map_err(|_| Refusal::WrongForm)?;
        Ok((global.id, object))
    }

    /// Does what a request asks: the wire's own here, the others by the compositor.
    fn handle(&mut self, checked: Checked<'_>, handler: &mut impl Handler<C>) {
        match checked {
            Checked::Display(wl_display::Request::Sync { callback }) => {
                let callback_data = self.serial;
                // It fails for a client that ends.
                let _ = self.tell(callback, wl_callback::Event::Done { callback_data });
            }
            Checked::Display(wl_display::Request::GetRegistry { registry }) => {
                self.fill_registry(registry);
            }
            Checked::Bound(global, object) => {
                if !self
                    .object(object)
                    .is_some_and(|(interface, _)| is_the_wires(interface))
                {
                    handler.bound(self, global, object);
                }
            }
            Checked::Fixes(fixes, request) => self.fix(fixes, request),
            Checked::Request(request) => {
                let (object, interface) = (request.object, request.interface);
                let destructor = request.message().destructor;
                handler.request(self, request);
                if destructor && self.destroy(object) {
                    handler.destroyed(self, object, interface);
                }
            }
        }
    }

    /// Does what a request of `wl_fixes` asks.
    fn fix(&mut self, fixes: ObjectId, request: wl_fixes::Request) {
        match request {
            wl_fixes::Request::Destroy => {
                self.destroy(fixes);
            }
            wl_fixes::Request::DestroyRegistry { registry } => {
                self.destroy(registry);
            }
            wl_fixes::Request::AckGlobalRemove { registry, name } => {
                if !self.acknowledge(registry, name) {
                    let number = registry.number();
                    let text = format!(
                        "wl_registry#{number} knows no global {name} that is gone and not acknowledged"
                    );
                    let code = wl_fixes::Error::InvalidAckRemove as u32;
                    self.error(fixes, code, &text);
                }
            }
        }
    }

    /// Tells a new registry of every global that its client may see.
    fn fill_registry(&mut self, registry: ObjectId) {
        let place = registry.client().slot as usize;
        let Some(client) = self
            .slots
            .get_mut(place)
            .and_then(|slot| slot.client.as_mut())
        else {
            return;
        };
        client.registries.insert(registry);
        for global in &self.globals {
            if global.withdrawn.is_none() && (global.visible)(&client.data) {
                let event = announcement(global.id, global.interface, global.version);
                // It fails for a client that ends.
                let _ = client.tell(registry, event, &mut self.writer);
            }
        }
    }
}

/// A request that may be handled, its new objects made.
enum Checked<'a> {
    /// One of `wl_display`.
    Display(wl_display::Request),
    /// A global that a client bound, and its object.
    Bound(GlobalId, ObjectId),
    /// One of a `wl_fixes` object.
    Fixes(ObjectId, wl_fixes::Request),
    /// Any other.
    Request(Request<'a>),
}

/// A message that breaks the protocol: what its client is told.
struct Fault {
    object: ObjectId,
    code: u32,
    text: String,
}

/// Why a `wl_registry.bind` is refused.
enum Refusal {
    /// Its arguments are of a wrong form.
    WrongForm,
    /// There is no such global for the client, in words for it.
    Global(String),
}

/// Whether the wire handles the objects of this interface itself. Its callbacks end as soon as they are made:
/// those that live are the compositor's.
fn is_the_wires(interface: &'static Interface) -> bool {
    let its_own = [
        wl_display::INTERFACE,
        wl_registry::INTERFACE,
        wl_fixes::INTERFACE,
    ];
    its_own.iter().any(|own| ptr::eq(*own, interface))
}

/// What tells a registry of a global.
fn announcement(
    global: GlobalId,
    interface: &'static Interface,
    version: u32,
) -> wl_registry::Event<'static> {
    wl_registry::Event::Global {
        name: global.0,
        interface: interface.name.as_bytes(),
        version,
    }
}
