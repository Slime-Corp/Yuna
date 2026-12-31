//! The manager's connection to Xwayland, on its `-wm` socket: `uwui-x11` says what the bytes are, and this
//! module carries them. Waiting for an answer gives Yuna's loop its turn back until bytes come (`shared.rs`); what
//! comes meanwhile, events and failures, is kept in X11's order for [`ManagerConnection::next`].
//!
//! **Making a request never waits**: its bytes are sent as the socket takes them. What the manager made and did not
//! send yet is bounded by its giving them the time, between what it does for one command, one event or one
//! transfer ([`ManagerConnection::send_much`]): none makes more than a few of [`MUCH`], far below the 16 MiB past
//! which `uwui-x11` refuses a request.
//!
//! Nothing that another X11 client sends through the server can end the connection: its events are read whole or
//! left. A server that says what cannot be, or that closes, does.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::os::unix::net::UnixStream;
use std::rc::Rc;

use rustix::io::Errno;
use rustix::net::{RecvFlags, SendFlags};
use uwui_x11::connection::{
    Asked, Connection, Failure as Refusal, Happened, Limits, Message, Opening, Progress,
    RequestNumber, Unsent,
};
use uwui_x11::protocol::xproto::{
    Atom, ChangeProperty, ClientMessage, ClientMessageData, EventMask, GetInputFocus,
    GetPropertyReply, PropMode, SendEvent, Setup, Window,
};
use uwui_x11::protocol::{composite, res, sync, xfixes};
use uwui_x11::wire::{Extension, Order, Question, Read, Reader};

use super::Failure;
use super::shared::Shared;

/// X11's value for no window, no atom or no property.
pub(crate) const NONE: u32 = 0;

/// X11's time that stands for the server's own, now.
pub(crate) const CURRENT_TIME: u32 = 0;

/// How many bytes are read of the socket at once.
const READ_AT_ONCE: usize = 16 * 1024;

/// How many bytes made and not sent are much: they are sent before more are made.
const MUCH: usize = 1 << 20;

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
    shared: Rc<Shared>,
    wire: RefCell<Connection>,
    /// What came while an answer was waited for, in X11's order.
    came: RefCell<VecDeque<Came>>,
    /// The root of Xwayland's one screen.
    pub(crate) root: Window,
    /// The bits of an id that its client chooses.
    pub(crate) resource_mask: u32,
    /// The longest request of the core protocol, in bytes.
    pub(crate) core_request: usize,
}

impl ManagerConnection {
    /// Opens a connection on `stream`, Xwayland's `-wm` socket, which asks for no cookie. A server that closes
    /// meanwhile is a failure as any other, not the end of a manager that served.
    pub(super) async fn open(
        stream: UnixStream,
        shared: Rc<Shared>,
    ) -> Result<ManagerConnection, Failure> {
        Self::opened(stream, shared)
            .await
            .map_err(|failure| format!("the X11 connection does not open: {failure}").into())
    }

    async fn opened(stream: UnixStream, shared: Rc<Shared>) -> Result<ManagerConnection, Failure> {
        stream.set_nonblocking(true)?;
        let wanted = [
            &xfixes::EXTENSION,
            &composite::EXTENSION,
            &sync::EXTENSION,
            &res::EXTENSION,
        ];
        let mut opening = Opening::new(b"", b"", &wanted, Limits::default())?;
        let (wire, setup) = loop {
            let written = write_some(&stream, opening.to_send())?;
            opening.sent(written);
            let mut bytes = [0; READ_AT_ONCE];
            let came = read_some(&stream, &mut bytes)?;
            opening.receive(came)?;
            let moved = written > 0 || !came.is_empty();
            match opening.advance()? {
                Progress::Waiting(still) => opening = still,
                Progress::Open(wire, setup) => break (wire, setup),
            }
            if !moved {
                shared
                    .wakes
                    .when_writable(&stream, !opening.to_send().is_empty())?;
                shared.sleep().await;
            }
        };
        let setup = Setup::read(&mut Reader::new(&setup))?;
        let screen = setup
            .roots
            .first()
            .ok_or("Xwayland's setup lists no screen")?;
        Ok(ManagerConnection {
            stream,
            shared,
            wire: RefCell::new(wire),
            came: RefCell::default(),
            root: screen.root,
            resource_mask: setup.resource_id_mask,
            core_request: usize::from(setup.maximum_request_length) * 4,
        })
    }

    /// Whether Xwayland has `extension`.
    pub(crate) fn has(&self, extension: &Extension) -> bool {
        self.wire.borrow().server().extension(extension).is_some()
    }

    /// The version of `extension` that Xwayland speaks.
    pub(crate) fn version(&self, extension: &Extension) -> Option<(u32, u32)> {
        self.wire.borrow().version(extension)
    }

    /// Makes a request that has no answer: its failure, if it fails, comes by [`ManagerConnection::next`].
    pub(crate) fn send<O: Order>(&self, order: &O) -> Result<(), Failure> {
        self.send_numbered(order)?;
        Ok(())
    }

    /// Makes a request that has no answer, and gives its number: an event says up to which one the server had
    /// read.
    pub(crate) fn send_numbered<O: Order>(&self, order: &O) -> Result<RequestNumber, Failure> {
        Ok(self.wire.borrow_mut().send(order)?)
    }

    /// Makes a request that has an answer, which [`ManagerConnection::answer`] waits for. Several are asked, then
    /// waited for in the order asked.
    pub(crate) fn ask<Q: Question>(&self, question: &Q) -> Result<Asked<Q::Lasting>, Failure> {
        Ok(self.wire.borrow_mut().ask(question)?)
    }

    /// Waits for `asked`'s answer, and gives what `read` makes of it: none when X11 refused the question, one of
    /// a window gone, most often.
    pub(crate) async fn answer<Q: Question, T>(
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
            self.exchange_some().await?;
        }
    }

    /// Makes a request that has no answer, and waits until it did not fail.
    pub(super) async fn send_checked<O: Order>(&self, order: &O) -> Result<(), Failure> {
        let number = self.wire.borrow_mut().send(order)?;
        // A failure comes before the answer to anything asked after.
        let after = self.ask(&GetInputFocus)?;
        self.answer(after, |_| ()).await?;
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
    pub(super) async fn new_id(&self) -> Result<u32, Failure> {
        use uwui_x11::connection::NoId;
        loop {
            // First: what came already may be what it waits for.
            self.keep_messages()?;
            let id = self.wire.borrow_mut().new_id();
            match id {
                Err(NoId::Waiting | NoId::Unsent(Unsent::Full)) => self.exchange_some().await?,
                id => return Ok(id?),
            }
        }
    }

    /// Sets `window`'s `property` to these 32-bit `values`, in the place of what it held.
    pub(crate) fn set32(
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
    pub(crate) fn set8(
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
    pub(crate) fn send_message(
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
    pub(crate) fn send_event(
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
            if !self.exchange()? {
                return Ok(None);
            }
        }
    }

    /// Sends every request made so far. Reads what comes meanwhile: a server that waits to write reads nothing.
    pub(super) async fn flush(&self) -> Result<(), Failure> {
        while !self.wire.borrow().to_send().is_empty() {
            self.exchange_some().await?;
            self.keep_messages()?;
        }
        Ok(())
    }

    /// Sends what was made so far if that is [`MUCH`].
    pub(crate) async fn send_much(&self) -> Result<(), Failure> {
        let unsent = self.wire.borrow().to_send().len();
        if unsent > MUCH {
            self.flush().await?;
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

    /// Writes what the socket takes and reads what it has, giving the turn back until it does either.
    /// Whoever calls it again and again keeps the turn for as long as Xwayland has bytes at hand: no slice cuts it.
    async fn exchange_some(&self) -> Result<(), Failure> {
        while !self.exchange()? {
            self.sleep().await?;
        }
        Ok(())
    }

    /// Gives the turn back until bytes come, the socket takes those that wait, or something else wakes the manager.
    pub(super) async fn sleep(&self) -> Result<(), Failure> {
        let to_write = !self.wire.borrow().to_send().is_empty();
        self.shared.wakes.when_writable(&self.stream, to_write)?;
        self.shared.sleep().await;
        Ok(())
    }

    /// Writes what the socket takes and reads what it has, once. Whether it did either.
    fn exchange(&self) -> Result<bool, Failure> {
        let mut wire = self.wire.borrow_mut();
        let written = write_some(&self.stream, wire.to_send())?;
        wire.sent(written);
        let mut bytes = [0; READ_AT_ONCE];
        let came = read_some(&self.stream, &mut bytes)?;
        wire.receive(came)?;
        Ok(written > 0 || !came.is_empty())
    }
}

/// The 32-bit values that `reply` holds; none when it holds others.
pub(crate) fn values32(reply: &GetPropertyReply<'_>) -> Option<Vec<u32>> {
    let (values, _) = reply.value.as_chunks::<4>();
    (reply.format == 32).then(|| values.iter().copied().map(u32::from_ne_bytes).collect())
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

/// Beside an Xwayland that the test plays, over a socket pair: what it says is laid out by hand, from X11's
/// specification. `uwui-x11`'s own tests, and its comparison with x11rb, are in uwui's repository.
#[cfg(test)]
#[allow(
    clippy::disallowed_methods,
    reason = "a test's threads are not Yuna's tasks (ADR-0152)"
)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::ops::ControlFlow::{self, Break, Continue};
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};
    use std::thread;
    use std::time::Duration;

    use rustix::event::{PollFd, PollFlags};

    use uwui_x11::protocol::Event;
    use uwui_x11::protocol::xproto::{GetProperty, InternAtom, MapWindow};

    use super::super::is_closed;
    use super::super::owed::Owed;
    use super::super::shared::Wakes;
    use super::*;

    /// The first bytes of the requests that the tests make.
    const MAP_WINDOW: u8 = 8;
    const CHANGE_PROPERTY: u8 = 18;
    const GET_PROPERTY: u8 = 20;
    const GET_INPUT_FOCUS: u8 = 43;
    const QUERY_EXTENSION: u8 = 98;
    /// Those of the two extensions that the server has, which every connection asks for.
    const BIG_REQUESTS: u8 = 133;
    const XC_MISC: u8 = 136;

    /// The first of the four ids that the server gives.
    const FIRST_ID: u32 = 0x20_0000;

    const INTERN: InternAtom<'_> = InternAtom {
        only_if_exists: false,
        name: b"WM_S0",
    };

    fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
        bytes[at..at + value.len()].copy_from_slice(value);
    }

    /// A packet of 32 bytes that starts with `first`, said after request `number`, with `value` at `at`.
    fn packet(first: u8, number: u16, at: usize, value: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0; 32];
        bytes[0] = first;
        put(&mut bytes, 2, &number.to_ne_bytes());
        put(&mut bytes, at, value);
        bytes
    }

    /// The answer to request `number`, whose own bytes are `data`.
    fn reply(number: u16, data: &[u8]) -> Vec<u8> {
        packet(1, number, 8, data)
    }

    /// That request `number` failed, for a window that does not exist.
    fn refusal(number: u16) -> Vec<u8> {
        let mut bytes = packet(0, number, 4, &7_u32.to_ne_bytes());
        bytes[1] = 3;
        bytes
    }

    /// That `window` was destroyed, said after request `number`.
    fn destroyed(number: u16, window: u32) -> Vec<u8> {
        packet(17, number, 8, &window.to_ne_bytes())
    }

    /// What the server says of itself: four ids to give, and one screen.
    fn setup() -> Vec<u8> {
        let mut bytes = vec![0; 80];
        bytes[0] = 1;
        put(&mut bytes, 2, &11_u16.to_ne_bytes());
        put(&mut bytes, 6, &18_u16.to_ne_bytes());
        put(&mut bytes, 12, &FIRST_ID.to_ne_bytes());
        put(&mut bytes, 16, &3_u32.to_ne_bytes());
        put(&mut bytes, 26, &u16::MAX.to_ne_bytes());
        bytes[28] = 1;
        put(&mut bytes, 40, &99_u32.to_ne_bytes());
        bytes
    }

    /// What a manager on `stream` shares, without a Yuna.
    fn shared_on(stream: &UnixStream) -> Rc<Shared> {
        let wakes = Wakes::on(stream).expect("an epoll");
        Rc::new(Shared::new(Owed::bounded_at(0), Duration::ZERO, wakes))
    }

    /// Gives `work` its turns, each time something wakes it, as Yuna's loop would.
    fn wait<T>(shared: &Shared, work: impl Future<Output = T>) -> T {
        let mut work = pin!(work);
        loop {
            let polled = work.as_mut().poll(&mut Context::from_waker(Waker::noop()));
            if let Poll::Ready(done) = polled {
                return done;
            }
            let mut woken = [PollFd::new(&shared.wakes, PollFlags::IN)];
            rustix::event::poll(&mut woken, None).expect("a wake");
            shared.wakes.take().expect("the wakes");
        }
    }

    /// The answer to `asked`, as `read` reads it.
    fn answered<Q: Question, T>(
        connection: &ManagerConnection,
        asked: Asked<Q>,
        read: impl FnOnce(Q::Reply<'_>) -> T,
    ) -> Result<Option<T>, Failure> {
        wait(&connection.shared, connection.answer(asked, read))
    }

    /// Runs `story` with a connection to a server that says what `answer` gives for each request and its
    /// number, then closes if it breaks.
    fn beside_a_server(
        answer: impl FnMut(u16, &[u8]) -> ControlFlow<Vec<u8>, Vec<u8>> + Send + 'static,
        story: impl FnOnce(&ManagerConnection),
    ) {
        let (ours, theirs) = UnixStream::pair().expect("a socket pair");
        let server = thread::spawn(move || serve(theirs, answer));
        let shared = shared_on(&ours);
        let opening = ManagerConnection::open(ours, Rc::clone(&shared));
        let connection = wait(&shared, opening).expect("it opens");
        story(&connection);
        drop(connection);
        server.join().expect("the server ends");
    }

    fn serve(
        mut stream: UnixStream,
        mut answer: impl FnMut(u16, &[u8]) -> ControlFlow<Vec<u8>, Vec<u8>>,
    ) {
        stream.read_exact(&mut [0; 12]).expect("who connects");
        stream.write_all(&setup()).expect("the setup is sent");
        let (mut number, mut head) = (0_u16, [0; 4]);
        while stream.read_exact(&mut head).is_ok() {
            let mut request = head.to_vec();
            let units = usize::from(u16::from_ne_bytes([head[2], head[3]]));
            request.resize(units * 4, 0);
            stream.read_exact(&mut request[4..]).expect("its rest");
            number = number.wrapping_add(1);
            let said = match (head[0], head[1]) {
                (QUERY_EXTENSION, _) => {
                    let numbers = match &request[8..] {
                        name if name.starts_with(b"BIG-REQUESTS") => [1, BIG_REQUESTS, 0, 0],
                        name if name.starts_with(b"XC-MISC") => [1, XC_MISC, 0, 0],
                        _ => [0; 4],
                    };
                    Continue(reply(number, &numbers))
                }
                // Their versions, as the connection opens.
                (BIG_REQUESTS, 0) => Continue(reply(number, &0x3f_ffff_u32.to_ne_bytes())),
                (XC_MISC, 0) => Continue(reply(number, &request[4..8])),
                _ => answer(number, &request),
            };
            let (Continue(bytes) | Break(bytes)) = &said;
            // The connection may be gone by then.
            if stream.write_all(bytes).is_err() || said.is_break() {
                return;
            }
        }
    }

    /// The windows that the events and the failures kept name, in order: 0 for what names none.
    fn windows_that_came(connection: &ManagerConnection) -> Vec<u32> {
        let mut windows = Vec::new();
        while let Some(came) = connection.next().expect("the server is true") {
            windows.push(match came {
                Came::Happened(happened) => match happened.event {
                    Event::DestroyNotify(gone) => gone.window,
                    _ => 0,
                },
                Came::Refused(refusal) => refusal.value,
            });
        }
        windows
    }

    #[test]
    fn each_answer_goes_to_its_question_and_what_came_meanwhile_is_kept_in_order() {
        let mut asked = 0;
        let answer = move |number, _: &[u8]| {
            asked += 1;
            Continue(if asked == 1 {
                // A `KeymapNotify` that a client made up says no number: those bytes are the client's.
                let made_up = vec![0x80 | 11; 32];
                let events = [destroyed(number, 1), made_up];
                [events.concat(), reply(number, &42_u32.to_ne_bytes())].concat()
            } else {
                [destroyed(number, 2), refusal(number)].concat()
            })
        };
        beside_a_server(answer, |connection| {
            let first = connection.ask(&INTERN).expect("asked");
            let second = connection.ask(&INTERN).expect("asked");
            let atom = answered(connection, first, |reply| reply.atom);
            assert_eq!(atom.expect("the server is true"), Some(42));
            let refused = answered(connection, second, |reply| reply.atom);
            assert_eq!(refused.expect("the server is true"), None);
            assert_eq!(windows_that_came(connection), [1, 0, 2]);
        });
    }

    #[test]
    fn a_checked_request_that_x11_refuses_fails() {
        let answer = |number, request: &[u8]| {
            Continue(match request[0] {
                MAP_WINDOW if request[4..8] == 7_u32.to_ne_bytes() => refusal(number),
                GET_INPUT_FOCUS => reply(number, &[]),
                _ => Vec::new(),
            })
        };
        beside_a_server(answer, |connection| {
            let refused = wait(
                &connection.shared,
                connection.send_checked(&MapWindow { window: 7 }),
            );
            assert!(refused.is_err(), "{refused:?}");
            let made = wait(
                &connection.shared,
                connection.send_checked(&MapWindow { window: 8 }),
            );
            assert!(made.is_ok(), "{made:?}");
        });
    }

    /// 70 properties of 256 KB are more than the 16 MiB that may wait to be sent: some are sent, and none is lost.
    #[test]
    fn requests_past_what_may_wait_are_made_once_some_are_sent() {
        let mut set = 0_u32;
        let answer = move |number, request: &[u8]| {
            set += u32::from(request[0] == CHANGE_PROPERTY);
            Continue(match request[0] {
                GET_INPUT_FOCUS => reply(number, &set.to_ne_bytes()),
                _ => Vec::new(),
            })
        };
        beside_a_server(answer, |connection| {
            let data = vec![0; 256_000];
            for _ in 0..70 {
                connection.set8(1, 2, 3, &data).expect("made");
                wait(&connection.shared, connection.send_much()).expect("sent");
            }
            let asked = connection.ask(&GetInputFocus).expect("asked");
            let set = answered(connection, asked, |reply| reply.focus);
            assert_eq!(set.expect("the server is true"), Some(70));
        });
    }

    #[test]
    fn ids_used_up_are_asked_of_the_server_again() {
        let answer = |number, request: &[u8]| {
            assert_eq!(request[..2], [XC_MISC, 1]);
            let free = [FIRST_ID + 1, 2].map(u32::to_ne_bytes);
            Continue([destroyed(number, 5), reply(number, free.as_flattened())].concat())
        };
        beside_a_server(answer, |connection| {
            let ids: Vec<u32> = (0..6)
                .map(|_| wait(&connection.shared, connection.new_id()).expect("an id") - FIRST_ID)
                .collect();
            assert_eq!(ids, [0, 1, 2, 3, 1, 2]);
            assert_eq!(windows_that_came(connection), [5]);
        });
    }

    #[test]
    fn a_server_that_closes_within_an_answer_ends_the_wait() {
        let answer = |number, _: &[u8]| Break(reply(number, &[])[..20].to_vec());
        beside_a_server(answer, |connection| {
            let asked = connection.ask(&INTERN).expect("asked");
            let failure = answered(connection, asked, |reply| reply.atom).unwrap_err();
            assert!(is_closed(&*failure), "{failure}");
        });
    }

    /// Its length alone is told: the rest might never come.
    #[test]
    fn an_answer_past_the_limit_ends_the_wait() {
        let answer = |number, request: &[u8]| {
            assert_eq!(request[0], GET_PROPERTY);
            let mut bytes = reply(number, &[]);
            put(&mut bytes, 4, &(5_u32 << 20).to_ne_bytes());
            Continue(bytes)
        };
        beside_a_server(answer, |connection| {
            let question = GetProperty {
                delete: false,
                window: 1,
                property: 2,
                type_: 0,
                long_offset: 0,
                long_length: 1,
            };
            let asked = connection.ask(&question).expect("asked");
            let failure = answered(connection, asked, |_| ()).unwrap_err();
            assert!(!is_closed(&*failure), "{failure}");
        });
    }

    #[test]
    fn a_server_that_closes_before_it_opened_the_connection_is_a_failure() {
        for said in [0, 7, 60] {
            let (ours, mut theirs) = UnixStream::pair().expect("a socket pair");
            let server = thread::spawn(move || {
                theirs.read_exact(&mut [0; 12]).expect("who connects");
                theirs
                    .write_all(&setup()[..said])
                    .expect("the setup's start");
            });
            let shared = shared_on(&ours);
            let opening = ManagerConnection::open(ours, Rc::clone(&shared));
            let Err(failure) = wait(&shared, opening) else {
                panic!("{said} bytes open a connection");
            };
            assert!(!is_closed(&*failure), "{said} bytes: {failure}");
            server.join().expect("the server ends");
        }
    }
}
