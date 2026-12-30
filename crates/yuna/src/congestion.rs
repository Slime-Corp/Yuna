//! Clients that stop reading: written to one by one, so that Yuna knows which cannot take what they
//! are sent, and tells the seat's rules, which then owe them a state rather than every event
//! ([the rules](../../../docs/rules/seat.md)).
//!
//! Such a client's socket is watched until it takes all that waits for it; a client that reads
//! costs nothing here. A game that freezes for some seconds under a fast mouse so keeps its
//! connection, and finds the pointer where it is.

use std::os::fd::{AsFd, BorrowedFd};

use calloop::generic::Generic;
use calloop::{Interest, LoopHandle, Mode, PostAction, RegistrationToken};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use yuna_ipc::Departure;
use yuna_types::ClientId;
use yuna_wayland::{ClientWriter, Display};

use crate::locks::lock;
use crate::rest::{Source, Wake, insert_source};
use crate::seats::SeatClient;
use crate::state::{Departed, State};

/// The clients of the seat that do not read, and what watches them.
#[derive(Debug, Default)]
pub(crate) struct StuckClients {
    clients: Vec<StuckClient>,
    /// What watched clients that left since: a watch holds a descriptor of its client's socket, which
    /// would keep the connection open.
    unwatched: Vec<RegistrationToken>,
}

#[derive(Debug)]
struct StuckClient {
    number: u64,
    id: yuna_wayland::ClientId,
    /// What watches its socket: none until the round's end.
    watch: Option<RegistrationToken>,
}

impl StuckClients {
    /// Whether client `number` does not read what it is sent.
    pub(crate) fn has(&self, number: u64) -> bool {
        self.clients.iter().any(|client| client.number == number)
    }

    /// How many clients do not read what they are sent.
    pub(crate) fn len(&self) -> usize {
        self.clients.len()
    }

    /// Client `number` left.
    pub(crate) fn forget(&mut self, number: u64) {
        let index = self.clients.iter().position(|it| it.number == number);
        let gone = index.map(|index| self.clients.swap_remove(index));
        self.unwatched.extend(gone.and_then(|client| client.watch));
    }
}

impl State {
    /// Writes every client what it was sent, as far as its socket takes it.
    pub(crate) fn flush_clients(&mut self) {
        let Some(data) = &self.serving.seat else {
            return;
        };
        let stuck = &self.serving.stuck;
        let mut writer = ClientWriter::new(&self.display_handle);
        let mut found = Vec::new();
        for client in &data.clients {
            if !stuck.has(client.number) && !writer.write(&client.id) {
                found.push(client.clone());
            }
        }
        for client in &found {
            self.client_is_stuck(client);
        }
        if let Some(data) = &mut self.serving.seat {
            data.protocol.all_written();
        }
    }

    /// Writes `client` the keymaps that wait for it, too many for one more. False when it takes them
    /// no more: it is ended.
    pub(crate) fn write_keymaps_to(&mut self, client: ClientId) -> bool {
        self.write_to(client);
        if self.serving.stuck.has(client.0) {
            tracing::debug!(client = client.0, "a client that reads nothing is ended");
            self.end_client(client, Departure::NotReading);
            return false;
        }
        let Some(data) = self.seat_mut() else {
            return false;
        };
        data.protocol.written(client);
        true
    }

    /// Writes `client` what it was sent.
    pub(crate) fn write_to(&mut self, client: ClientId) {
        let served = self.seat().and_then(|data| {
            let mut clients = data.clients.iter();
            clients.find(|served| served.number == client.0)
        });
        if let Some(client) = served.cloned() {
            self.flush_client(&client);
        }
    }

    /// Closes the connection of `client`, if it is still served, for `why`. One that ended already, for
    /// a reason of its own, keeps that reason: it is served until the round's end.
    pub(crate) fn end_client(&mut self, client: ClientId, why: Departure) {
        if lock(&self.departed_clients)
            .iter()
            .any(|it| it.number == client.0)
        {
            return;
        }
        let mut clients = self.serving.seat.iter().flat_map(|seat| &seat.clients);
        if let Some(served) = clients.find(|served| served.number == client.0) {
            let id = yuna_wayland::ClientId::from_raw(served.id.clone());
            Display::from_wayland(self.display_handle.clone()).end_client(&id);
            // Recorded as it ended, as one that closed.
            let mut departed = lock(&self.departed_clients);
            if let Some(ended) = departed.iter_mut().find(|it| it.number == client.0) {
                ended.why = why;
            }
        }
    }

    /// Why `departed` ended. The display says no more of one whose events it could keep no longer than
    /// of one that left: the first had stopped reading, and its program still holds its socket. One
    /// that asks for more than is kept within a round was not found so, and is told as one that left.
    pub(crate) fn why_it_left(&self, departed: &Departed) -> Departure {
        let has_not_read = self.serving.stuck.has(departed.number);
        let socket = self.rest.client_socket(departed.number);
        if departed.why == Departure::Closed
            && has_not_read
            && socket.is_some_and(|socket| !has_hung_up(socket.as_fd()))
        {
            return Departure::NotReading;
        }
        departed.why.clone()
    }

    fn flush_client(&mut self, client: &SeatClient) {
        let mut writer = ClientWriter::new(&self.display_handle);
        if !self.serving.stuck.has(client.number) && !writer.write(&client.id) {
            self.client_is_stuck(client);
        }
    }

    /// `client`'s socket takes no more.
    fn client_is_stuck(&mut self, client: &SeatClient) {
        let number = client.number;
        if self.rest.client_socket(number).is_none() {
            // Nothing could tell when it reads again.
            return;
        }
        tracing::debug!(client = number, "a client stops reading");
        self.serving.stuck.clients.push(StuckClient {
            number,
            id: yuna_wayland::ClientId::from_raw(client.id.clone()),
            watch: None,
        });
        let Some(data) = self.seat_mut() else {
            return;
        };
        data.protocol.congested(ClientId(number));
        if let Some(rules) = &mut data.rules {
            rules.input.seat_mut().congested(ClientId(number));
        }
    }

    /// At the round's end: watches the socket of each client found stuck in it, and no longer those of
    /// clients that left.
    pub(crate) fn watch_stuck_clients(&mut self, handle: &LoopHandle<'static, State>) {
        if self.serving.stuck.clients.is_empty() && self.serving.stuck.unwatched.is_empty() {
            return;
        }
        for token in self.serving.stuck.unwatched.drain(..) {
            handle.remove(token);
        }
        let seat = self.seat_id();
        for client in &mut self.serving.stuck.clients {
            if client.watch.is_some() {
                continue;
            }
            let number = client.number;
            let socket = self.rest.client_socket(number).map(|it| it.try_clone());
            // Out of descriptors, the next round tries again.
            let Some(Ok(socket)) = socket else {
                continue;
            };
            let watched = insert_source(
                handle,
                Wake::of_seat(Source::ClientWritable, seat),
                Generic::new(socket, Interest::WRITE, Mode::Level),
                move |_, _, state| Ok(state.stuck_client_reads(number)),
            );
            match watched {
                Ok(token) => client.watch = Some(token),
                Err(error) => tracing::warn!(%error, "a client that does not read is not watched"),
            }
        }
    }

    /// Client `number` takes some of what waits for it. Once it took it all, it is told where the
    /// pointer and the drag are now.
    fn stuck_client_reads(&mut self, number: u64) -> PostAction {
        let stuck = &self.serving.stuck.clients;
        let Some(index) = stuck.iter().position(|it| it.number == number) else {
            return PostAction::Remove;
        };
        let id = stuck[index].id.clone();
        let mut out = Display::from_wayland(self.display_handle.clone());
        if !out.flush_client(&id) {
            return PostAction::Continue;
        }
        tracing::debug!(client = number, "a client reads again");
        self.serving.stuck.clients.swap_remove(index);
        if let Some(data) = self.seat_mut() {
            // The keymap before the keys that it reads.
            data.protocol.drained(ClientId(number), &mut out);
        }
        self.with_seat(|input, _, stamps, out| {
            let seat = input.seat_mut();
            seat.drained(ClientId(number), stamps.next(), out);
        });
        self.x11_drag_catches_up(number);
        PostAction::Remove
    }
}

/// Whether the program at the other end of `socket` closed it, or ended.
fn has_hung_up(socket: BorrowedFd<'_>) -> bool {
    let mut polled = [PollFd::from_borrowed_fd(socket, PollFlags::empty())];
    let answered = poll(&mut polled, Some(&Timespec::default()));
    answered.is_ok_and(|_| polled[0].revents().contains(PollFlags::HUP))
}
