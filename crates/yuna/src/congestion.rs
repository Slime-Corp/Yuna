//! Clients that stop reading: written to one by one, so that Yuna knows which cannot take what they
//! are sent, and tells the seat's rules, which then owe them a state rather than every event
//! ([the rules](../../../docs/rules/seat.md)).
//!
//! Such a client's socket is watched until it takes all that waits for it; a client that reads
//! costs nothing here. A game that freezes for some seconds under a fast mouse so keeps its
//! connection, and finds the pointer where it is.

use calloop::generic::Generic;
use calloop::{Interest, LoopHandle, Mode, PostAction, RegistrationToken};
use yuna_types::{ClientId, SeatId};
use yuna_wayland::{ClientWriter, Display};

use crate::rest::{Source, Wake, insert_source};
use crate::seats::SeatClient;
use crate::state::State;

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
        let (seat, stuck) = (data.id, &self.serving.stuck);
        let mut writer = ClientWriter::new(&self.display_handle);
        let mut found = Vec::new();
        for client in &data.clients {
            if !stuck.has(client.number) && !writer.write(&client.id) {
                found.push(client.clone());
            }
        }
        for client in &found {
            self.client_is_stuck(seat, client);
        }
        if let Some(data) = &mut self.serving.seat {
            data.protocol.all_written();
        }
    }

    /// Writes `client` the keymaps that wait for it, too many for one more. False when it takes them
    /// no more: it is ended.
    pub(crate) fn write_keymaps_to(&mut self, seat: SeatId, client: ClientId) -> bool {
        self.write_to(seat, client);
        if self.serving.stuck.has(client.0) {
            tracing::debug!(client = client.0, "a client that reads nothing is ended");
            self.end_client(client);
            return false;
        }
        let Some(data) = self.seat_mut(seat) else {
            return false;
        };
        data.protocol.written(client);
        true
    }

    /// Writes `client` what it was sent.
    pub(crate) fn write_to(&mut self, seat: SeatId, client: ClientId) {
        let served = self.seat(seat).and_then(|data| {
            let mut clients = data.clients.iter();
            clients.find(|served| served.number == client.0)
        });
        if let Some(client) = served.cloned() {
            self.flush_client(seat, &client);
        }
    }

    /// Closes the connection of `client`, if it is still served.
    pub(crate) fn end_client(&mut self, client: ClientId) {
        let mut clients = self.serving.seat.iter().flat_map(|seat| &seat.clients);
        if let Some(served) = clients.find(|served| served.number == client.0) {
            let id = yuna_wayland::ClientId::from_raw(served.id.clone());
            Display::from_wayland(self.display_handle.clone()).end_client(&id);
        }
    }

    fn flush_client(&mut self, seat: SeatId, client: &SeatClient) {
        let mut writer = ClientWriter::new(&self.display_handle);
        if !self.serving.stuck.has(client.number) && !writer.write(&client.id) {
            self.client_is_stuck(seat, client);
        }
    }

    /// `client`'s socket takes no more.
    fn client_is_stuck(&mut self, seat: SeatId, client: &SeatClient) {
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
        let Some(data) = self.seat_mut(seat) else {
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
        let seat = self.serving.served.id();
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
                move |_, _, state| Ok(state.stuck_client_reads(seat, number)),
            );
            match watched {
                Ok(token) => client.watch = Some(token),
                Err(error) => tracing::warn!(%error, "a client that does not read is not watched"),
            }
        }
    }

    /// Client `number` takes some of what waits for it. Once it took it all, it is told where the
    /// pointer and the drag are now.
    fn stuck_client_reads(&mut self, seat: SeatId, number: u64) -> PostAction {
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
        if let Some(data) = self.seat_mut(seat) {
            // The keymap before the keys that it reads.
            data.protocol.drained(ClientId(number), &mut out);
        }
        self.with_seat(seat, |input, _, stamps, out| {
            let seat = input.seat_mut();
            seat.drained(ClientId(number), stamps.next(), out);
        });
        self.x11_drag_catches_up(seat, number);
        PostAction::Remove
    }
}
