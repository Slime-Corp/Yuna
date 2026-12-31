//! The IPC socket's server on the owner's seat: the seat's [`Socket`], and the log of events its
//! subscribers read. An agent's seat has its own server (`yuna_mcp`), whose log always runs.
//!
//! **Events are built while one subscribes.** The first subscriber has the compositor watch its
//! events (`Compositor::watch_events`), and the build that tells every window, output and workspace
//! there is then is dropped: no reader has a cursor before it. Each round's end, the server logs
//! what the compositor built in its seat's log ([`EventLog`]); when the last subscriber leaves, it
//! stops watching (`Compositor::unwatch_events`), and nothing is marked or built, and it forgets
//! the events the log kept ([`EventLog::forget_kept`]), its numbering kept. No cursor reads them
//! any more: a new subscriber's starts at its state, at the log's newest event.

use std::ffi::OsStr;
use std::path::Path;

use yuna_types::SeatId;

use super::configuration::Configuration;
use super::log::{self, EventLog};
use super::socket::Socket;
use yuna_core::Compositor;
use yuna_core::Error;

/// The IPC socket of a seat that no agent holds, and its subscribers' log.
pub struct Server {
    seat: SeatId,
    socket: Socket,
    /// The seat's log of events, which its subscribers read: written while one subscribes.
    log: EventLog,
    /// Whether it has the compositor watch its events: while a connection subscribes.
    watching: bool,
}

impl Server {
    /// Listens for `seat` on `yuna-N` in `runtime_dir`, `XDG_RUNTIME_DIR`, beside
    /// `wayland_socket`, its Wayland socket's name, `wayland-N`, which the compositor has bound
    /// there: so this Yuna holds its lock, and removes a socket file a killed Yuna left at
    /// `yuna-N`. Refused for another name, a folder that is not an absolute path, and when the
    /// socket cannot be made, a file that is not a socket there included, which is left as it is.
    pub fn listen(
        compositor: &Compositor,
        seat: SeatId,
        runtime_dir: &Path,
        wayland_socket: &OsStr,
    ) -> Result<Server, Error> {
        let mut log = EventLog::default();
        log.add_seat(seat);
        Ok(Server {
            seat,
            socket: Socket::listen_beside(compositor, seat, runtime_dir, wayland_socket)?,
            log,
            watching: false,
        })
    }

    /// Has the `configuration` read answer this, what Yuna read as it started.
    pub fn tell_configuration(&mut self, configuration: Configuration) {
        self.socket.tell_configuration(configuration);
    }

    /// The socket's path, for `YUNA_SOCKET`.
    pub fn path(&self) -> &Path {
        self.socket.path()
    }

    /// Serves what came in the round that ended, through `compositor`; then,
    /// while a connection subscribes, logs the compositor's events and sends each subscriber what
    /// is due. Nothing is done when nothing came and nobody subscribes.
    pub fn serve(&mut self, compositor: &mut Compositor) {
        // It gives no call: the socket refuses them.
        let _ = self.socket.serve(compositor);
        if !self.watching && self.socket.has_subscribers() {
            self.watching = true;
            compositor.watch_events();
            // The build that tells every window, output and workspace there is: no subscriber has
            // a cursor before it, and the state tells them.
            let _ = compositor.take_events();
        }
        if !self.watching {
            return;
        }
        self.record_events(compositor);
        self.socket.feed_subscribers(compositor, &self.log);
        if !self.socket.has_subscribers() {
            compositor.unwatch_events();
            self.watching = false;
            self.log.forget_kept(self.seat);
            tracing::debug!(
                seat = self.seat.0,
                "the last subscriber left: events unwatched, the log forgotten"
            );
        }
    }

    /// Logs the events the compositor built since the last time, in the seat's log. The compositor
    /// builds them from what changed alone, so that a round in which clients only drew builds
    /// nothing.
    fn record_events(&mut self, compositor: &mut Compositor) {
        let events = compositor.take_events();
        if events.is_empty() {
            return;
        }
        let outputs = log::outputs_described_for(&events, compositor);
        let time_ns = compositor.now().as_nanos() as u64;
        for event in events {
            self.log
                .record_compositor_event(time_ns, event, None, &outputs);
        }
    }
}
