//! The seat a compositor serves
//! ([ADR-0138](../../../docs/adr/0138-agents-seats-one-seat-per-yuna-from-stage-2s-core.md),
//! [ADR-0234](../../../docs/adr/0234-one-seat-per-yuna-as-built.md)): the owner's, or an agent's.
//!
//! A compositor serves one seat for its whole life, the one its [`Config`](crate::Config) names
//! ([`ServedSeat`]): a keyboard, and, for an agent's, a pointer. What they hold and where they are is
//! its rules' ([`SeatRules`]), what each client is told of it its protocol's
//! ([`SeatProtocol`]). Every
//! client is that seat's: its windows open on the seat's workspaces, and the seat's input reaches
//! them (`input.rs`). Another agent has another Yuna, a process of its own. That isolates focus
//! and input and is no security boundary between agents: any program of the user may reach any
//! Yuna's socket, X display or accessibility bus.
//!
//! An agent's seat starts with the `us` layout, whatever the machine's settings
//! ([`AGENT_KEYBOARD_LAYOUT`](crate::AGENT_KEYBOARD_LAYOUT)), and its agent may change it while the seat holds no key
//! ([`State::set_keyboard_layout`], `yuna-input`).
//!
//! An agent's seat may close, once, before its Yuna stops (`Compositor::close_seat`): the keys
//! and buttons it holds are released, its focus leaves, and only then are its clients ended; its
//! outputs and its place in the layout go once they are freed. From then on the compositor serves
//! no seat ([`State::seat`]) and takes no client.

use std::net::Shutdown;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use wayland_server::backend::{ClientId, DisconnectReason};
use yuna_input::{InputRefusal, KeyboardLayout, SeatKeymap};
use yuna_types::{ClientId as ClientNumber, SeatId};
use yuna_wayland::seat::Capabilities;

use crate::clock::Deadline;
use crate::command::refusal;
use crate::congestion::StuckClients;
use crate::frame_record::SeatRecord;
use crate::keymap_file::KeymapFile;
use crate::seat_events::{Deliveries, SeatRules};
use crate::seat_protocol::SeatProtocol;
use crate::state::{Access, ClientState, OWNER_SEAT, State};
use crate::{ClientArrival, ClientProcess, Error};

/// The most clients one seat connects at once, its Xwayland apart
/// ([ADR-0147](../../../docs/adr/0147-a-seat-connects-256-clients-at-most.md)): one program
/// opening connection after connection would otherwise multiply what a client that stops reading
/// can make Yuna hold, its buffer and the descriptors it keeps
/// ([ADR-0136](../../../docs/adr/0136-a-client-that-stops-reading-1-mib-and-its-motion-merged.md)).
///
/// Past it, a connection on the seat's socket is accepted and closed at once, the socket
/// listening on and the seat's other clients served; its refusal is told, with those before it,
/// at most once a second, in a warning and to MCP's agents (`Refusals`). An
/// in-process connection ([`Compositor::connect_client`](crate::Compositor::connect_client))
/// is an error instead. The seat's own Xwayland is Yuna's: it is neither counted nor refused, so
/// that the seat's X11 never breaks. A client frees its place once the display has ended it,
/// before Yuna frees what it held at the round's end.
pub const MAX_CLIENTS_PER_SEAT: usize = 256;

/// How often a seat's refusals past [`MAX_CLIENTS_PER_SEAT`] are told at most, on Yuna's clock: in
/// its log, and to MCP's agents.
const REFUSALS_TOLD_EVERY: Duration = Duration::from_secs(1);

/// The seat a compositor serves, from its start to its end
/// ([ADR-0138](../../../docs/adr/0138-agents-seats-one-seat-per-yuna-from-stage-2s-core.md)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ServedSeat {
    /// The owner's, [`OWNER_SEAT`]: a keyboard of the machine's layout, which takes no input
    /// headless.
    #[default]
    Owner,
    /// An agent's, of this id, above the owner's: [`AGENT_SEAT`](crate::AGENT_SEAT) where nothing
    /// numbers the agents' seats. It has a keyboard of [`AGENT_KEYBOARD_LAYOUT`](crate::AGENT_KEYBOARD_LAYOUT), a pointer and an
    /// input method, and its clients may make virtual ones.
    Agent(SeatId),
}

impl ServedSeat {
    /// Its id.
    pub fn id(self) -> SeatId {
        match self {
            ServedSeat::Owner => OWNER_SEAT,
            ServedSeat::Agent(id) => id,
        }
    }
}

/// The seat that a Yuna serves, and what its clients and its agent have through it.
pub(crate) struct Serving {
    /// The seat, closed or not.
    pub served: ServedSeat,
    /// Its rules, its clients and its socket, until it closes.
    pub seat: Option<SeatData>,
    /// Its clipboard, its primary selection and its drag (`selection/`).
    pub selections: crate::selection::Selections,
    /// Its clients' text fields (`text_input.rs`), while Yuna is its input method: from the start of
    /// an agent's to its close.
    pub text_fields: Option<crate::text_input::TextFields>,
    /// Its clients' virtual keyboards and pointers (`virtual_input/`).
    pub virtual_input: crate::virtual_input::VirtualInput,
    /// Its clients that stopped reading (`congestion.rs`).
    pub stuck: StuckClients,
    /// The device whose input is being handled: a virtual device's while its event is, the seat's
    /// own otherwise.
    pub input_device: yuna_seat::Device,
    /// The MCP call being answered, while it sends input: its inputs name it.
    pub input_call: Option<u64>,
}

/// The seat and its input.
pub(crate) struct SeatData {
    pub id: SeatId,
    /// What its pointer and its keyboard hold and are on; none while they are asked, for they ask
    /// Yuna in turn ([`State::run_seat`]): in a box, since that takes them out at each input.
    pub rules: Option<Box<SeatRules>>,
    /// What its clients have of it, and the cursor asked for, which the captures that ask it show
    /// (`at_pointer.rs`).
    pub protocol: SeatProtocol,
    /// Its own keymap, to find which keys type a keysym. Its rules have it too: both change
    /// together.
    pub keymap: SeatKeymap,
    /// Whether its pointer has moved since the seat was made: until then it is nowhere.
    pub pointer_moved: bool,
    /// How many times a surface shown at its pointer, a cursor or a drag's icon, was committed.
    pub pointer_commits: u64,
    /// Whether what is shown changed since its pointer last looked at what is under it.
    pub looks_again: bool,
    /// What its rules have for its clients (`seat_events.rs`).
    pub deliveries: Deliveries,
    /// The clients connected through its socket, or for it through `connect_client`, and its
    /// Xwayland's, while they are served: [`MAX_CLIENTS_PER_SEAT`] at most, its Xwayland apart.
    pub clients: Vec<SeatClient>,
    /// The connections its socket refused past [`MAX_CLIENTS_PER_SEAT`], not yet told.
    pub refusals: Refusals,
    /// The commits of its clients' surfaces: an accessibility call walks its trees again when they
    /// move.
    pub commits: u64,
    /// Whether its clients' new xdg-shell windows open floating rather than tiled:
    /// `seat create`'s `floating`, `--floating`'s, and a test seam's, the WLCS shim's
    /// (`Compositor::set_seat_opens_floating`).
    pub opens_floating: bool,
    /// Its record of its frames, and of the inputs and commits between them (`frame_record.rs`).
    pub record: SeatRecord,
}

impl SeatData {
    /// The owner's seat, named `seat0`: a keyboard of the machine's layout, or of
    /// [`AGENT_KEYBOARD_LAYOUT`](crate::AGENT_KEYBOARD_LAYOUT) where that one does not compile.
    pub(crate) fn owner() -> Result<SeatData, Error> {
        let machines = KeyboardLayout::machines(|variable| std::env::var(variable).ok());
        let keymap = SeatKeymap::compile(machines).or_else(|error| {
            tracing::warn!(%error, "the machine's keyboard layout is not used");
            SeatKeymap::compile(KeyboardLayout::agents_default())
        });
        let keymap = keymap.map_err(|e| Error::Keyboard(e.to_string()))?;
        SeatData::new(OWNER_SEAT, "seat0".to_owned(), keymap, false)
    }

    /// An agent's seat, named `agent-<id>`: a keyboard of
    /// [`AGENT_KEYBOARD_LAYOUT`](crate::AGENT_KEYBOARD_LAYOUT), whatever the environment says, and a
    /// pointer. Yuna is its input method
    /// ([`State::act_as_input_method`]).
    pub(crate) fn agent(id: SeatId) -> Result<SeatData, Error> {
        let keymap = SeatKeymap::compile(KeyboardLayout::agents_default())
            .map_err(|e| Error::Keyboard(format!("the agents' keymap: {e}")))?;
        SeatData::new(id, format!("agent-{}", id.0), keymap, true)
    }

    fn new(id: SeatId, name: String, keymap: SeatKeymap, pointer: bool) -> Result<SeatData, Error> {
        let capabilities = Capabilities {
            pointer,
            keyboard: true,
        };
        let file = KeymapFile::new(keymap.text()).map_err(|e| Error::Keyboard(e.to_string()))?;
        Ok(SeatData {
            id,
            rules: Some(Box::new(SeatRules::new(&keymap))),
            protocol: SeatProtocol::new(name, capabilities, file),
            keymap,
            pointer_moved: false,
            pointer_commits: 0,
            looks_again: false,
            deliveries: Deliveries::default(),
            clients: Vec::new(),
            refusals: Refusals::default(),
            commits: 0,
            opens_floating: false,
            record: SeatRecord::new(),
        })
    }
}

/// A client a seat serves.
#[derive(Debug, Clone)]
pub(crate) struct SeatClient {
    pub id: ClientId,
    /// Its number in the rest auditor, which the seat's rules know it by.
    pub number: u64,
    /// Whether it is the seat's Xwayland, which [`MAX_CLIENTS_PER_SEAT`] does not count.
    pub xwayland: bool,
}

/// The connections a seat's socket refused past [`MAX_CLIENTS_PER_SEAT`]: told at the first
/// refusal; those that follow, together, [`REFUSALS_TOLD_EVERY`] after the last told. The clock is
/// armed while some wait, and then alone. A seat that closes meanwhile tells none.
#[derive(Debug, Default)]
pub(crate) struct Refusals {
    /// Those refused since the last told.
    untold: u64,
    /// When they were last told; none before the first.
    told_at: Option<Duration>,
}

impl Refusals {
    /// Counts a refusal, and gives when those that wait are due.
    fn refused(&mut self) -> Duration {
        self.untold += 1;
        self.told_at
            .map_or(Duration::ZERO, |at| at + REFUSALS_TOLD_EVERY)
    }

    /// How many refusals to tell at `now`, if they are due and there are any.
    fn due(&mut self, now: Duration) -> Option<u64> {
        let is_due = self
            .told_at
            .is_none_or(|at| now.saturating_sub(at) >= REFUSALS_TOLD_EVERY);
        if self.untold == 0 || !is_due {
            return None;
        }
        self.told_at = Some(now);
        Some(std::mem::take(&mut self.untold))
    }
}

impl State {
    /// The id of the seat served, closed or not: the layout, the events and the logs name it so.
    pub(crate) fn seat_id(&self) -> SeatId {
        self.serving.served.id()
    }

    /// The seat served, until it closes.
    pub(crate) fn seat(&self) -> Option<&SeatData> {
        self.serving.seat.as_ref()
    }

    pub(crate) fn seat_mut(&mut self) -> Option<&mut SeatData> {
        self.serving.seat.as_mut()
    }

    /// Changes the seat's keyboard layout: its keyboard's keymap, which every client of
    /// the seat is sent, Xwayland's included, and the keymap Yuna types through, together. The
    /// keyboard's locked modifiers and group start again from none, as with a new keyboard.
    /// Refused, nothing changed, for the owner's seat, a seat that closed, a layout
    /// [`SeatKeymap::compile`] refuses, and while the seat holds a key on that keymap: a virtual
    /// keyboard's with one of its own does not count.
    pub(crate) fn set_keyboard_layout(&mut self, layout: KeyboardLayout) -> Result<(), Error> {
        let seat = self.seat_id();
        self.check_is_agents()?;
        let keymap = SeatKeymap::compile(layout)?;
        let set = self
            .run_seat(|input, _, stamps, out| input.set_own_keymap(&keymap, stamps.next(), out));
        if let Some(Err(refused)) = set {
            return Err(Error::Refused(match refused {
                InputRefusal::KeysHeld => {
                    "the seat holds a key: release it before changing the layout".to_owned()
                }
                refused => refused.to_string(),
            }));
        }
        let layout = keymap.layout().clone();
        if let Some(data) = self.seat_mut() {
            data.keymap = keymap;
        }
        self.deliver();
        tracing::info!(
            seat = seat.0,
            layout = %layout.layout,
            variant = %layout.variant,
            options = %layout.options,
            "keyboard layout changed"
        );
        Ok(())
    }

    /// The seat's keyboard layout; none for the owner's seat, and once the seat
    /// closed.
    pub(crate) fn keyboard_layout(&self) -> Option<KeyboardLayout> {
        let data = self.seat().filter(|data| data.id != OWNER_SEAT)?;
        Some(data.keymap.layout().clone())
    }

    /// Serves a client of the seat on `stream`, and records it on the seat, for its removal, with
    /// who it is: its peer's process, from the socket's credentials, and, for an agent's seat,
    /// the processes above it, read in `/proc` now and checked through the peer's pidfd, which
    /// says whether it had exited since it connected ([`ClientProcess::accepted`]). Refused once
    /// the seat closed, and, before anything of the client is read, while it
    /// serves [`MAX_CLIENTS_PER_SEAT`] clients already. It is shown the globals of `access`.
    /// Returns the client's id.
    pub(crate) fn insert_client(
        &mut self,
        stream: UnixStream,
        access: Access,
    ) -> Result<ClientId, Error> {
        let seat = self.seat_id();
        if self.is_full() {
            return Err(Error::Refused(format!(
                "seat {} serves {MAX_CLIENTS_PER_SEAT} clients, the most a seat connects \
                 (ADR-0147): another connects once one has left",
                seat.0
            )));
        }
        self.serve_client(stream, access)
    }

    /// Serves a client that connected through the seat's socket, or a sandbox's, shown the globals
    /// of `access`, or, past
    /// [`MAX_CLIENTS_PER_SEAT`], closes its connection at once and counts it
    /// ([`State::refuse_connection`]).
    pub(crate) fn accept_connection(&mut self, stream: UnixStream, access: Access) {
        let seat = self.seat_id();
        if self.is_full() {
            self.refuse_connection(stream);
        } else if let Err(error) = self.serve_client(stream, access) {
            tracing::warn!(%error, seat = seat.0, "a client could not connect");
        }
    }

    /// Whether the seat serves [`MAX_CLIENTS_PER_SEAT`] clients, its Xwayland's apart, and those
    /// the display has ended and Yuna not yet freed: their place is free already. False once
    /// the seat closed, which serving refuses.
    fn is_full(&self) -> bool {
        let departed = self
            .departed_clients
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.seat().is_some_and(|data| {
            data.clients
                .iter()
                .filter(|client| !client.xwayland)
                .filter(|client| !departed.iter().any(|gone| gone.client == client.id))
                .count()
                >= MAX_CLIENTS_PER_SEAT
        })
    }

    /// Closes a connection the seat's socket took past [`MAX_CLIENTS_PER_SEAT`], and tells it now or
    /// with those that follow ([`Refusals`]). The connection is shut
    /// down before it is closed, so that its peer reads its end of file at once, even while a
    /// child that has not yet run its program, an Xwayland starting, holds a copy of the
    /// descriptor.
    fn refuse_connection(&mut self, stream: UnixStream) {
        // A peer gone already is what shutting down would have made it.
        let _ = stream.shutdown(Shutdown::Both);
        drop(stream);
        let Some(due) = self.seat_mut().map(|data| data.refusals.refused()) else {
            return;
        };
        if due > self.clock.now() {
            self.clock.arm(Deadline::Refusals, due);
        } else {
            self.tell_refusals();
        }
    }

    /// Tells the connections refused since the last told, if they are due: in a warning, and as an
    /// event (`events.rs`).
    pub(crate) fn tell_refusals(&mut self) {
        let seat = self.seat_id();
        let now = self.clock.now();
        let data = self.seat_mut();
        let Some(refused) = data.and_then(|data| data.refusals.due(now)) else {
            return;
        };
        // Told in a round that came late, before its own deadline was taken: that one would answer
        // for the refusals to come, too early for them.
        self.clock.disarm(Deadline::Refusals);
        tracing::warn!(
            seat = seat.0,
            bound = MAX_CLIENTS_PER_SEAT,
            refused,
            "a seat refuses connections past its bound of clients"
        );
        self.events.client_refused(seat, refused);
    }

    /// Serves a client of the seat on `stream`, as [`State::insert_client`] says, whatever the
    /// clients the seat serves.
    fn serve_client(&mut self, stream: UnixStream, access: Access) -> Result<ClientId, Error> {
        let seat = self.seat_id();
        // None for a peer outside Yuna's PID namespace, which the kernel gives as pid 0.
        let pid = yuna_process::peer_credentials(stream.as_fd())
            .ok()
            .and_then(|credentials| credentials.pid);
        let process = if seat == OWNER_SEAT {
            ClientProcess::unread(pid)
        } else {
            let pidfd = yuna_process::peer_pidfd(stream.as_fd());
            ClientProcess::accepted(pid, pidfd, &mut self.pidfd_refusal_warned)
        };
        let data = ClientState::new(access, process, self.departed_clients.clone());
        self.insert_client_state(stream, data)
    }

    /// Serves the seat's Xwayland `server`, process `pid`, on `stream`, marked as such, with the
    /// client scale `scale`: it is told outputs and pointer in X11 pixels, `scale` per logical
    /// unit ([ADR-0068](../../../docs/adr/0068-x11-windows-drawn-by-yuna-through-an-area-filter.md)).
    /// Its socket pair's credentials are Yuna's own, so its pid is given; its lineage, Yuna's
    /// child, names no program, and is not read. Refused once the seat closed.
    pub(crate) fn insert_xwayland_client(
        &mut self,
        stream: UnixStream,
        scale: f64,
        server: u64,
        pid: i32,
    ) -> Result<(), Error> {
        let process = ClientProcess::unread(Some(pid));
        let mut data = ClientState::new(Access::Full, process, self.departed_clients.clone());
        data.xwayland = Some(server);
        // Before it can bind a global, so that it never sees an output unscaled.
        data.compositor.set_client_scale(scale);
        self.insert_client_state(stream, data).map(drop)
    }

    /// Serves a client of the seat on `stream`, and records it on the seat and in the
    /// rest auditor, with a second descriptor of its socket, which names it when it wakes Yuna
    /// (`rest.rs`), and among the arrivals, when they are watched
    /// (`Compositor::watch_client_arrivals`). Out of descriptors, it is served without a second
    /// descriptor, unnamed. Returns its id.
    fn insert_client_state(
        &mut self,
        stream: UnixStream,
        mut data: ClientState,
    ) -> Result<ClientId, Error> {
        let seat = self.seat_id();
        if self.seat().is_none() {
            return Err(Error::Refused(format!("no seat {}", seat.0)));
        }
        let second = stream
            .try_clone()
            .inspect_err(|error| {
                tracing::debug!(%error, "a client is served without a second descriptor");
            })
            .ok();
        let number = self.rest.next_client_number();
        data.rest_number = number;
        let process = data.process.clone();
        let xwayland = data.xwayland.is_some();
        let client = self
            .display_handle
            .insert_client(stream, Arc::new(data))
            .map_err(|e| Error::EventLoop(e.to_string()))?;
        if let Some(arrivals) = &mut self.client_arrivals {
            arrivals.push(ClientArrival {
                seat,
                number,
                process: process.clone(),
            });
        }
        self.rest
            .client_connected(number, seat, process, xwayland, second);
        if let Some(seat) = self.seat_mut() {
            seat.clients.push(SeatClient {
                id: client.id(),
                number,
                xwayland,
            });
        }
        Ok(client.id())
    }

    /// The process ids of the seat's clients, as the kernel gave them for their sockets.
    pub(crate) fn client_pids(&self) -> Vec<i32> {
        let backend = self.display_handle.backend_handle();
        self.seat()
            .into_iter()
            .flat_map(|seat| &seat.clients)
            .filter_map(|client| backend.get_client_credentials(client.id.clone()).ok())
            .map(|credentials| credentials.pid)
            .collect()
    }

    /// Whether `client` is one of the seat's: until the display ended it.
    pub(crate) fn serves(&self, client: ClientNumber) -> bool {
        let mut clients = self.serving.seat.iter().flat_map(|seat| &seat.clients);
        clients.any(|it| it.number == client.0)
    }

    /// Forgets `client` in the seat's list once the display has ended it: nothing more is written to
    /// it.
    pub(crate) fn forget_client(&mut self, client: &ClientId) {
        self.waits.client_left(client);
        if let Some(seat) = &mut self.serving.seat
            && let Some(index) = seat.clients.iter().position(|it| it.id == *client)
        {
            let gone = seat.clients.remove(index);
            self.serving.stuck.forget(gone.number);
        }
    }

    /// The objects of client `number`, which left, are freed: the seat's rules forget it. Its virtual
    /// devices went with their objects.
    pub(crate) fn client_leaves_seat(&mut self, number: u64) {
        let client = ClientNumber(number);
        self.client_leaves_drags(client);
        self.with_seat(|input, space, stamps, out| {
            let seat = input.seat_mut();
            seat.client_gone(client, stamps.next(), space, out);
        });
        if let Some(seat) = &mut self.serving.seat {
            seat.protocol.client_gone(client);
        }
        self.client_leaves_virtual_input(client);
    }

    /// The first step of closing an agent's seat: releases the keys and buttons it holds, ends
    /// its drags and its popup grab, and moves its focus off every surface, so that its clients
    /// are told. Refused for the owner's seat, and for one closed already.
    pub(crate) fn release_seat(&mut self) -> Result<(), Error> {
        let id = self.seat_id();
        if id == OWNER_SEAT {
            return Err(Error::Refused(
                "the owner's seat is never closed".to_owned(),
            ));
        }
        if self.seat().is_none() {
            return Err(Error::Refused(format!("no seat {}", id.0)));
        }
        self.virtual_devices_gone();
        self.release_held_input();
        self.cancel_drag();
        self.drags_seat_closed();
        let rules = self.seat().and_then(|data| data.rules.as_ref());
        let popups = rules.map(|rules| rules.seat().popups().to_vec());
        self.dismiss_seats_popups(&popups.unwrap_or_default());
        self.give_keyboard_to(None);
        // Its focus goes nowhere, wherever its pointer is.
        if let Some(data) = self.seat_mut() {
            data.pointer_moved = false;
        }
        self.look_again();
        Ok(())
    }

    /// The second step: ends the seat's clients, whose windows close when the display frees
    /// them, and returns their process ids, as the kernel gave them for their sockets.
    pub(crate) fn end_seat_clients(&mut self) -> Vec<i32> {
        let pids = self.client_pids();
        let clients = self
            .seat()
            .map(|seat| seat.clients.clone())
            .unwrap_or_default();
        let backend = self.display_handle.backend_handle();
        for client in clients {
            backend.kill_client(client.id, DisconnectReason::ConnectionClosed);
        }
        pids
    }

    /// The last step, once its clients are freed: removes its outputs and its place in the
    /// layout, and what Yuna keeps for it. Its `wl_seat` global stays, with no client left to see
    /// it.
    pub(crate) fn finish_closing_seat(&mut self) {
        let id = self.seat_id();
        let outputs = self.layout.outputs(id).unwrap_or_default();
        for output in outputs {
            if let Some(index) = self.output_index(output) {
                self.drop_output(index);
            }
        }
        if let Err(error) = self.layout.remove_seat(id) {
            tracing::error!(error = %refusal(error), seat = id.0, "the layout keeps a closed seat");
        }
        // While Yuna still has the seat.
        self.sandboxes.forget_all();
        self.forget_seat_selections();
        self.forget_seat_text_fields();
        self.serving.seat = None;
        // Those it refused last are told to no one.
        self.clock.disarm(Deadline::Refusals);
        tracing::info!(seat = id.0, "the compositor serves no seat any more");
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, ExitStatus, Stdio};
    use std::time::Instant;

    use rustix::io::Errno;
    use yuna_process::{has_exited, peer_pidfd};

    use super::*;
    use crate::{Compositor, Config, Identity};

    /// The variable that names the socket [`connect_to_the_socket_the_environment_names`]
    /// connects to.
    const CONNECT_TO: &str = "YUNA_TEST_CONNECT_TO";

    /// The longest a step waits: a debug build on a loaded machine is slow.
    const PATIENCE: Duration = Duration::from_secs(30);

    /// Not a test of its own: what a [`ConnectingChild`] runs, this test binary run again,
    /// filtered to it. It connects to the socket [`CONNECT_TO`] names, then stays until its
    /// standard input ends. Without the variable, it does nothing.
    #[test]
    #[ignore = "a helper that the accept's tests run in a process of its own"]
    fn connect_to_the_socket_the_environment_names() {
        let Some(path) = std::env::var_os(CONNECT_TO) else {
            return;
        };
        let _connection = UnixStream::connect(path).expect("the socket takes the connection");
        let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut Vec::new());
    }

    /// A process this test started that connects to the socket at `path`, through
    /// [`connect_to_the_socket_the_environment_names`]: under a shell when `under_a_shell`, and,
    /// when `stays`, until it drops. Ended and reaped when it drops, an assertion that failed
    /// included: its input closed, it leaves by itself, the shell reaping it; only past
    /// [`PATIENCE`] is the test's own child killed.
    struct ConnectingChild(Child);

    impl ConnectingChild {
        fn start(path: &Path, under_a_shell: bool, stays: bool) -> ConnectingChild {
            let helper = std::env::current_exe().expect("the test binary");
            let filter = [
                "seats::tests::connect_to_the_socket_the_environment_names",
                "--exact",
                "--ignored",
                "--test-threads=1",
            ];
            let mut command = if under_a_shell {
                // Not the last command, so that the shell waits for it rather than running it in
                // its own place.
                let mut shell = Command::new("sh");
                shell
                    .args(["-c", "\"$0\" \"$@\"; :"])
                    .arg(helper)
                    .args(filter);
                shell
            } else {
                let mut command = Command::new(helper);
                command.args(filter);
                command
            };
            let child = command
                .env(CONNECT_TO, path)
                .stdin(if stays { Stdio::piped() } else { Stdio::null() })
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("the helper starts");
            ConnectingChild(child)
        }

        fn pid(&self) -> i32 {
            rustix::process::Pid::from_child(&self.0)
                .as_raw_nonzero()
                .get()
        }

        /// Waits for it to end, and reaps it.
        fn wait(&mut self) -> ExitStatus {
            self.0.wait().expect("the helper is waited for")
        }
    }

    impl Drop for ConnectingChild {
        fn drop(&mut self) {
            drop(self.0.stdin.take());
            let until = Instant::now() + PATIENCE;
            while Instant::now() < until {
                if !matches!(self.0.try_wait(), Ok(None)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// A folder of the test's own, short enough for a socket's path, removed when it drops.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let temp = std::env::temp_dir();
            let base = if temp.as_os_str().len() <= 16 {
                temp
            } else {
                PathBuf::from("/tmp")
            };
            let path = base.join(format!("yuna-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir(&path).expect("the test's folder");
            Folder(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Whether this kernel gives a pidfd of a socket's peer: Linux 6.5 and later.
    fn kernel_gives_peer_pidfds() -> bool {
        let (ours, _theirs) = UnixStream::pair().expect("a socket pair");
        match peer_pidfd(ours.as_fd()) {
            Ok(_) => true,
            Err(error) if error.raw_os_error() == Some(Errno::NOPROTOOPT.raw_os_error()) => {
                eprintln!("this kernel refuses SO_PEERPIDFD");
                false
            }
            Err(error) => panic!("SO_PEERPIDFD failed: {error}"),
        }
    }

    /// A compositor with an agent's seat that listens on a socket in `folder`, its arrivals
    /// watched.
    fn listening_compositor(folder: &Folder) -> (Compositor, PathBuf) {
        let mut compositor = Compositor::new(Config {
            outputs: Vec::new(),
            listen: false,
            seat: ServedSeat::Agent(crate::AGENT_SEAT),
            ..Config::default()
        })
        .expect("the compositor starts");
        let path = folder.0.join("seat");
        compositor
            .listen_for_seat(path.clone())
            .expect("the seat listens");
        compositor.watch_client_arrivals();
        (compositor, path)
    }

    /// The first client the compositor serves, its rounds run until it does.
    fn first_arrival(compositor: &mut Compositor) -> ClientArrival {
        let until = Instant::now() + PATIENCE;
        loop {
            compositor
                .dispatch(Some(Duration::from_millis(10)))
                .expect("a round");
            if let Some(arrival) = compositor.take_client_arrivals().into_iter().next() {
                return arrival;
            }
            assert!(Instant::now() < until, "no client connected");
        }
    }

    /// A peer that connected, then exited and was reaped before the accept, gives `EINVAL` on
    /// Linux 6.5 to 6.15, or, from 6.16, a pidfd that reads as exited; a kernel before 6.5
    /// refuses the option. The test says which this kernel gave.
    #[test]
    fn a_peer_reaped_before_the_accept_is_refused_or_its_pidfd_reads_exited() {
        let folder = Folder::new("reaped-peer");
        let path = folder.0.join("socket");
        let listener = UnixListener::bind(&path).expect("the socket listens");
        let mut child = ConnectingChild::start(&path, false, false);
        assert!(child.wait().success(), "the helper did not connect");
        let (stream, _) = listener.accept().expect("its connection waits");
        match peer_pidfd(stream.as_fd()) {
            Ok(pidfd) => {
                eprintln!("the kernel gives a pidfd of a peer already reaped");
                assert!(has_exited(pidfd.as_fd()).expect("polled"));
            }
            Err(error) => {
                eprintln!("the kernel refuses a peer already reaped: {error}");
                let refusals = [Errno::INVAL, Errno::NOPROTOOPT].map(Errno::raw_os_error);
                assert!(
                    error
                        .raw_os_error()
                        .is_some_and(|raw| refusals.contains(&raw)),
                    "{error}"
                );
            }
        }
    }

    /// A child that connected to an agent seat's socket, then exited and was reaped before the
    /// compositor accepted its connection, is recorded as exited, with no lineage and no group,
    /// whatever the kernel answered for it, `EINVAL` or a pidfd that reads as exited. A kernel
    /// that refuses the option leaves the walk alone, marked inexact, which finds no lineage.
    #[test]
    fn a_client_whose_peer_was_reaped_before_the_accept_is_recorded_exited() {
        let checked = kernel_gives_peer_pidfds();
        let folder = Folder::new("reaped-client");
        let (mut compositor, path) = listening_compositor(&folder);
        let mut child = ConnectingChild::start(&path, false, false);
        assert!(child.wait().success(), "the helper did not connect");
        let process = first_arrival(&mut compositor).process;
        let identity = if checked {
            Identity::Exited
        } else {
            Identity::Inexact
        };
        assert_eq!(process.identity, identity, "{process:?}");
        assert_eq!(process.lineage, Vec::<i32>::new(), "{process:?}");
        assert_eq!(process.group, None, "{process:?}");
    }

    /// A child's client, connected and accepted while it runs, under a shell the test started,
    /// is recorded exact: its lineage is the child and the shell, nearest first, its group the
    /// test's, which the shell did not leave.
    #[test]
    fn a_live_childs_client_is_recorded_exact_its_lineage_nearest_first() {
        let checked = kernel_gives_peer_pidfds();
        let folder = Folder::new("live-client");
        let (mut compositor, path) = listening_compositor(&folder);
        let shell = ConnectingChild::start(&path, true, true);
        let process = first_arrival(&mut compositor).process;
        let identity = if checked {
            Identity::Exact
        } else {
            Identity::Inexact
        };
        assert_eq!(process.identity, identity, "{process:?}");
        let helper = process.pid.expect("the peer's pid");
        assert_ne!(
            helper,
            shell.pid(),
            "the shell ran the helper in its own place"
        );
        assert_eq!(process.lineage, [helper, shell.pid()], "{process:?}");
        let group = rustix::process::getpgrp().as_raw_nonzero().get();
        assert_eq!(process.group, Some(group), "{process:?}");
    }

    #[test]
    fn refusals_are_told_at_the_first_then_a_second_later_with_those_between() {
        let at = Duration::from_millis;
        let mut refusals = Refusals::default();
        assert_eq!(refusals.due(at(4_000)), None, "nothing to tell");
        assert!(refusals.refused() <= at(5_000), "the first is due at once");
        assert_eq!(refusals.due(at(5_000)), Some(1));
        assert_eq!(refusals.refused(), at(6_000));
        assert_eq!(refusals.refused(), at(6_000));
        assert_eq!(refusals.due(at(5_999)), None);
        assert_eq!(refusals.due(at(6_000)), Some(2));
        assert_eq!(refusals.due(at(7_000)), None, "told once");
        // One long after is told at once.
        assert!(refusals.refused() < at(60_000));
        assert_eq!(refusals.due(at(60_000)), Some(1));
    }
}
