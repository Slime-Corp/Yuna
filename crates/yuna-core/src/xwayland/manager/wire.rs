//! The manager's connection to Xwayland, on its `-wm` socket: `uwui-x11` says what the bytes are, and this
//! module carries them. It waits, on the manager's thread, for the answers its caller asks for; what comes
//! meanwhile, events and failures, is kept in X11's order for [`ManagerConnection::next`].
//!
//! Nothing that another X11 client sends through the server can end the connection: its events are read whole or
//! left. A server that says what cannot be, or that closes, does.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;

use rustix::event::{PollFd, PollFlags};
use rustix::io::Errno;
use rustix::net::{RecvFlags, SendFlags};
use uwui_x11::connection::{
    Asked, Connection, Failure as Refusal, Happened, Limits, Message, Opening, Progress, Unsent,
};
use uwui_x11::protocol::xproto::{
    Atom, ChangeProperty, ClientMessage, ClientMessageData, EventMask, GetInputFocus,
    GetPropertyReply, PropMode, SendEvent, Setup, Window,
};
use uwui_x11::protocol::{composite, res, sync, xfixes};
use uwui_x11::wire::{Extension, Order, Question, Read, Reader};

use super::Failure;

/// X11's value for no window, no atom or no property.
pub(crate) const NONE: u32 = 0;

/// X11's time that stands for the server's own, now.
pub(crate) const CURRENT_TIME: u32 = 0;

/// How many bytes are read of the socket at once.
const READ_AT_ONCE: usize = 16 * 1024;

/// What came that nobody asked for.
#[derive(Debug, Clone, Copy)]
pub(super) enum Came {
    Happened(Happened),
    /// A request that has no answer failed.
    Refused(Refusal),
}

/// The manager's connection to Xwayland.
#[derive(Debug)]
pub(crate) struct ManagerConnection {
    /// Non-blocking.
    stream: UnixStream,
    wire: RefCell<Connection>,
    /// What came while an answer was waited for, in X11's order.
    came: RefCell<VecDeque<Came>>,
    /// The root of Xwayland's one screen.
    pub(in crate::xwayland) root: Window,
    /// The bits of an id that its client chooses.
    pub(in crate::xwayland) resource_mask: u32,
    /// The longest request of the core protocol, in bytes.
    pub(in crate::xwayland) core_request: usize,
}

impl ManagerConnection {
    /// Opens a connection on `stream`, Xwayland's `-wm` socket, which asks for no cookie.
    pub(in crate::xwayland) fn open(stream: UnixStream) -> Result<ManagerConnection, Failure> {
        stream.set_nonblocking(true)?;
        let wanted = [
            &xfixes::EXTENSION,
            &composite::EXTENSION,
            &sync::EXTENSION,
            &res::EXTENSION,
        ];
        let mut opening = Opening::new(b"", b"", &wanted, Limits::default())?;
        let (wire, setup) = loop {
            wait(&stream, !opening.to_send().is_empty())?;
            opening.sent(write_some(&stream, opening.to_send())?);
            let mut bytes = [0; READ_AT_ONCE];
            opening.receive(read_some(&stream, &mut bytes)?)?;
            match opening.advance()? {
                Progress::Waiting(still) => opening = still,
                Progress::Open(wire, setup) => break (wire, setup),
            }
        };
        let setup = Setup::read(&mut Reader::new(&setup))?;
        let screen = setup
            .roots
            .first()
            .ok_or("Xwayland's setup lists no screen")?;
        Ok(ManagerConnection {
            stream,
            wire: RefCell::new(wire),
            came: RefCell::default(),
            root: screen.root,
            resource_mask: setup.resource_id_mask,
            core_request: usize::from(setup.maximum_request_length) * 4,
        })
    }

    /// Whether Xwayland has `extension`.
    pub(in crate::xwayland) fn has(&self, extension: &Extension) -> bool {
        self.wire.borrow().server().extension(extension).is_some()
    }

    /// The version of `extension` that Xwayland speaks.
    pub(in crate::xwayland) fn version(&self, extension: &Extension) -> Option<(u32, u32)> {
        self.wire.borrow().version(extension)
    }

    /// Makes a request that has no answer: its failure, if it fails, comes by [`ManagerConnection::next`].
    pub(in crate::xwayland) fn send<O: Order>(&self, order: &O) -> Result<(), Failure> {
        self.make(|wire| wire.send(order)).map(|_| ())
    }

    /// Makes a request that has an answer, which [`ManagerConnection::answer`] waits for. Several are asked, then
    /// waited for in the order asked.
    pub(in crate::xwayland) fn ask<Q: Question>(
        &self,
        question: &Q,
    ) -> Result<Asked<Q::Lasting>, Failure> {
        self.make(|wire| wire.ask(question))
    }

    /// Makes a request by `make`, again once what waited is sent when too much did.
    fn make<T>(&self, make: impl Fn(&mut Connection) -> Result<T, Unsent>) -> Result<T, Failure> {
        loop {
            let made = make(&mut self.wire.borrow_mut());
            match made {
                // Without a look at what came: an answer to a question already asked may be there.
                Err(Unsent::Full) if !self.wire.borrow().to_send().is_empty() => {
                    while !self.wire.borrow().to_send().is_empty() {
                        self.exchange(true)?;
                    }
                }
                made => return Ok(made?),
            }
        }
    }

    /// Waits for `asked`'s answer, and gives what `read` makes of it: none when X11 refused the question, one of
    /// a window gone, most often.
    pub(in crate::xwayland) fn answer<Q: Question, T>(
        &self,
        asked: Asked<Q>,
        read: impl FnOnce(Q::Reply<'_>) -> T,
    ) -> Result<Option<T>, Failure> {
        loop {
            {
                let mut wire = self.wire.borrow_mut();
                while let Some(message) = wire.next_message()? {
                    match message {
                        Message::Answer(answer) => {
                            if let Some(reply) = answer.to(asked) {
                                return Ok(Some(read(reply?)));
                            }
                        }
                        Message::Failure(refusal) if refusal.request == asked.number() => {
                            return Ok(None);
                        }
                        // Each answer that the manager asks for is bounded far below the limit.
                        Message::TooLong(_) => return Err("an X11 answer is too long".into()),
                        message => self.keep(message),
                    }
                }
            }
            self.exchange(true)?;
        }
    }

    /// Makes a request that has no answer, and waits until it did not fail.
    pub(in crate::xwayland) fn send_checked<O: Order>(&self, order: &O) -> Result<(), Failure> {
        let number = self.make(|wire| wire.send(order))?;
        // A failure comes before the answer to anything asked after.
        let after = self.ask(&GetInputFocus)?;
        self.answer(after, |_| ())?;
        let failed = self.came.borrow().iter().find_map(|came| match came {
            Came::Refused(refusal) if refusal.request == number => Some(*refusal),
            _ => None,
        });
        match failed {
            Some(refusal) => Err(format!("X11 refused a request: {refusal:?}").into()),
            None => Ok(()),
        }
    }

    /// An id for something that the manager is about to make. No answer is waited for meanwhile.
    pub(in crate::xwayland) fn new_id(&self) -> Result<u32, Failure> {
        use uwui_x11::connection::NoId;
        loop {
            let id = self.wire.borrow_mut().new_id();
            match id {
                Err(NoId::Waiting) => {
                    self.exchange(true)?;
                    self.keep_messages()?;
                }
                Err(NoId::Unsent(Unsent::Full)) => {
                    self.flush()?;
                    self.keep_messages()?;
                }
                id => return Ok(id?),
            }
        }
    }

    /// Sets `window`'s `property` to these 32-bit `values`, in the place of what it held.
    pub(in crate::xwayland) fn set32(
        &self,
        window: Window,
        property: Atom,
        type_: Atom,
        values: &[u32],
    ) -> Result<(), Failure> {
        let data: Vec<u8> = values
            .iter()
            .flat_map(|value| value.to_ne_bytes())
            .collect();
        self.set(window, property, type_, 32, &data)
    }

    /// Sets `window`'s `property` to these bytes, in the place of what it held.
    pub(in crate::xwayland) fn set8(
        &self,
        window: Window,
        property: Atom,
        type_: Atom,
        data: &[u8],
    ) -> Result<(), Failure> {
        self.set(window, property, type_, 8, data)
    }

    fn set(
        &self,
        window: Window,
        property: Atom,
        type_: Atom,
        format: u8,
        data: &[u8],
    ) -> Result<(), Failure> {
        self.send(&ChangeProperty {
            mode: PropMode::REPLACE,
            window,
            property,
            type_,
            format,
            data_len: u32::try_from(data.len() / usize::from(format / 8))?,
            data,
        })
    }

    /// Sends the client message `type_` about `window`, of these 32-bit values, to `to`: to the client that made
    /// it.
    pub(in crate::xwayland) fn send_message(
        &self,
        to: Window,
        window: Window,
        type_: Atom,
        data: [u32; 5],
    ) -> Result<(), Failure> {
        let message = ClientMessage {
            format: 32,
            window,
            type_,
            data: ClientMessageData::from_data32(data),
        };
        self.send_event(to, EventMask::NO_EVENT, message.packet()?)
    }

    /// Sends `event` to `to`: to the clients that selected one of `mask` on it, or, with none, to the client that
    /// made it.
    pub(in crate::xwayland) fn send_event(
        &self,
        to: Window,
        mask: EventMask,
        event: [u8; 32],
    ) -> Result<(), Failure> {
        self.send(&SendEvent {
            propagate: false,
            destination: to,
            event_mask: mask,
            event,
        })
    }

    /// The next event or failure that came, in X11's order; none when none waits, here nor on the socket.
    pub(super) fn next(&self) -> Result<Option<Came>, Failure> {
        loop {
            self.keep_messages()?;
            if let Some(came) = self.came.borrow_mut().pop_front() {
                return Ok(Some(came));
            }
            if !self.exchange(false)? {
                return Ok(None);
            }
        }
    }

    /// Sends every request made so far. Reads what comes meanwhile: a server that waits to write reads nothing.
    pub(in crate::xwayland) fn flush(&self) -> Result<(), Failure> {
        while !self.wire.borrow().to_send().is_empty() {
            self.exchange(true)?;
            self.keep_messages()?;
        }
        Ok(())
    }

    /// Keeps every message whose bytes came. An answer among them is one that nobody waits for any more.
    fn keep_messages(&self) -> Result<(), Failure> {
        let mut wire = self.wire.borrow_mut();
        while let Some(message) = wire.next_message()? {
            self.keep(message);
        }
        Ok(())
    }

    fn keep(&self, message: Message<'_>) {
        let came = match message {
            Message::Happened(happened) => Came::Happened(happened),
            Message::Failure(refusal) => Came::Refused(refusal),
            Message::Answer(_) | Message::TooLong(_) => return,
        };
        self.came.borrow_mut().push_back(came);
    }

    /// Writes what the socket takes and reads what it has, once; first sleeps until it does either if it
    /// `waits`. Whether bytes came.
    fn exchange(&self, waits: bool) -> Result<bool, Failure> {
        let mut wire = self.wire.borrow_mut();
        if waits {
            wait(&self.stream, !wire.to_send().is_empty())?;
        }
        let written = write_some(&self.stream, wire.to_send())?;
        wire.sent(written);
        let mut bytes = [0; READ_AT_ONCE];
        let came = read_some(&self.stream, &mut bytes)?;
        wire.receive(came)?;
        Ok(!came.is_empty())
    }
}

/// The 32-bit values that `reply` holds; none when it holds others.
pub(crate) fn values32(reply: &GetPropertyReply<'_>) -> Option<Vec<u32>> {
    let (values, _) = reply.value.as_chunks::<4>();
    (reply.format == 32).then(|| values.iter().copied().map(u32::from_ne_bytes).collect())
}

impl AsFd for ManagerConnection {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.stream.as_fd()
    }
}

/// Sleeps until `stream` has bytes to read, or, with some `to_write`, takes some.
fn wait(stream: &UnixStream, to_write: bool) -> io::Result<()> {
    let mut wanted = PollFlags::IN;
    if to_write {
        wanted |= PollFlags::OUT;
    }
    loop {
        match rustix::event::poll(&mut [PollFd::new(stream, wanted)], None) {
            Err(Errno::INTR) => {}
            woken => return woken.map(|_| ()).map_err(io::Error::from),
        }
    }
}

/// Writes as many of `bytes` as `stream` takes now, and says how many.
fn write_some(stream: &UnixStream, bytes: &[u8]) -> io::Result<usize> {
    let mut written = 0;
    while written < bytes.len() {
        // NOSIGNAL: a server gone is no SIGPIPE.
        match rustix::net::send(stream, &bytes[written..], SendFlags::NOSIGNAL) {
            Ok(count) => written += count,
            Err(Errno::AGAIN) => break,
            Err(Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(written)
}

/// Reads into `bytes` what `stream` has now: nothing when it has nothing. An error once the server closed it.
fn read_some<'b>(stream: &UnixStream, bytes: &'b mut [u8]) -> io::Result<&'b [u8]> {
    loop {
        match rustix::net::recv(stream, &mut *bytes, RecvFlags::empty()) {
            Ok((0, _)) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok((count, _)) => return Ok(&bytes[..count]),
            Err(Errno::AGAIN) => return Ok(&[]),
            Err(Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
}
