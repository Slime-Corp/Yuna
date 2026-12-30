//! `wp-security-context-v1`, Yuna's own: a sandbox engine, Flatpak, hands Yuna a listening socket
//! for the programs it isolates, and Yuna serves them there as *sandboxed* clients
//! ([ADR-0220](../../../docs/adr/0220-sensitive-protocols-hidden-from-sandboxed-programs-data-control-on-every-seat.md)).
//!
//! A sandboxed client is served as any other of the seat, but never sees the sensitive globals
//! ([`is_trusted`]): those that read or act past its own windows, and this protocol's own, so that
//! no sandbox widens itself.
//!
//! A context's life: `create_listener` gives the socket and a `close_fd`, the metadata names the
//! sandbox, `commit` has Yuna listen from the round's end on (`Compositor::serve_sandboxes`),
//! whether its client stays or not. It ends when the other end of `close_fd` closes, when the
//! socket can accept no more, or with its seat. The programs that connected before
//! its socket or its `close_fd` ended it are served, up to what a seat may hold: their connection was made. A seat has [`MAX_SANDBOXES_PER_SEAT`] at once.
//!
//! The socket is shared with the engine, which could take a connection between Yuna's check and
//! its `accept` once it made the socket block again: the engine is no sandboxed program, and
//! already acts as the user ([debt](../../../docs/debt.md)).

use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixListener;
use std::sync::{Mutex, MutexGuard};

use rustix::net::{AddressFamily, SocketType, sockopt};
use wayland_protocols::wp::security_context::v1::server::wp_security_context_manager_v1::{
    self, WpSecurityContextManagerV1,
};
use wayland_protocols::wp::security_context::v1::server::wp_security_context_v1::{
    self, WpSecurityContextV1,
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::locks::lock;
use crate::state::{Access, ClientState, State};

/// How many sandboxes a seat has at once, those being made included: one for each isolated
/// program that runs. Each holds two descriptors of Yuna's: one past them is inert, its socket
/// closed, so that its programs are refused rather than Yuna left without descriptors.
pub const MAX_SANDBOXES_PER_SEAT: usize = 128;

/// Whether `client` may see the sensitive globals: every client but a sandboxed one, and one
/// Yuna did not insert, which cannot happen.
pub(crate) fn is_trusted(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|state| state.access != Access::Sandboxed)
}

/// Names a sandbox while Yuna runs: never reused.
pub(crate) type SandboxNumber = u64;

/// The seat's sandboxes.
#[derive(Default)]
pub(crate) struct Sandboxes {
    last: SandboxNumber,
    /// How many there are, those being made included, [`MAX_SANDBOXES_PER_SEAT`] at most.
    count: usize,
    /// Those committed in this round, for Yuna's loop to serve.
    pub committed: Vec<Sandbox>,
    /// Those that ended in this round.
    pub ended: Vec<SandboxNumber>,
}

/// A committed sandbox.
pub(crate) struct Sandbox {
    pub number: SandboxNumber,
    pub sockets: Sockets,
}

/// What the engine gave for its sandbox.
pub(crate) struct Sockets {
    /// The socket its programs connect to, listening already, non-blocking.
    pub listener: UnixListener,
    /// It hangs up when Yuna should listen no more.
    pub close: OwnedFd,
}

impl Sandboxes {
    /// Takes a place; false when the seat has [`MAX_SANDBOXES_PER_SEAT`].
    fn take_place(&mut self) -> bool {
        let free = self.count < MAX_SANDBOXES_PER_SEAT;
        if free {
            self.count += 1;
        }
        free
    }

    /// Frees a place, a sandbox gone.
    pub(crate) fn free_place(&mut self) {
        self.count = self.count.saturating_sub(1);
    }

    /// Forgets them all, the seat closed.
    pub(crate) fn forget_all(&mut self) {
        self.count = 0;
        self.committed.clear();
    }
}

/// The manager's and its global's data.
pub(crate) struct Manager;

/// Creates the global.
pub(crate) fn manager_global(display: &DisplayHandle) {
    display.create_global::<State, WpSecurityContextManagerV1, _>(1, Manager);
}

/// A context's data: how far it is made.
pub(crate) struct Context {
    making: Mutex<Making>,
}

/// A context being made.
struct Making {
    /// Its sockets, until it is committed; none for one past its seat's bound.
    sockets: Option<Sockets>,
    committed: bool,
    /// The sandbox's engine, application and instance, for the log.
    names: [Option<String>; 3],
}

impl Context {
    fn lock(&self) -> MutexGuard<'_, Making> {
        lock(&self.making)
    }
}

/// Whether `socket` is what the protocol asks: a Unix stream socket that listens.
fn listens(socket: &OwnedFd) -> bool {
    let socket = socket.as_fd();
    sockopt::socket_domain(socket) == Ok(AddressFamily::UNIX)
        && sockopt::socket_type(socket) == Ok(SocketType::STREAM)
        && sockopt::socket_acceptconn(socket) == Ok(true)
}

impl GlobalDispatch<WpSecurityContextManagerV1, Manager> for State {
    fn bind(
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<WpSecurityContextManagerV1>,
        _global: &Manager,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, Manager);
    }

    fn can_view(client: Client, _global: &Manager) -> bool {
        is_trusted(&client)
    }
}

impl Dispatch<WpSecurityContextManagerV1, Manager> for State {
    fn request(
        state: &mut State,
        _client: &Client,
        manager: &WpSecurityContextManagerV1,
        request: wp_security_context_manager_v1::Request,
        _data: &Manager,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let wp_security_context_manager_v1::Request::CreateListener {
            id,
            listen_fd,
            close_fd,
        } = request
        else {
            return;
        };
        if !listens(&listen_fd) {
            manager.post_error(
                wp_security_context_manager_v1::Error::InvalidListenFd,
                "listen_fd is not a Unix stream socket that listens",
            );
            return;
        }
        let sockets = state.sandboxes.take_place().then(|| Sockets {
            listener: UnixListener::from(listen_fd),
            close: close_fd,
        });
        if sockets.is_none() {
            tracing::warn!(
                bound = MAX_SANDBOXES_PER_SEAT,
                "a sandbox is refused: its seat has too many"
            );
        }
        let making = Mutex::new(Making {
            sockets,
            committed: false,
            names: [None, None, None],
        });
        data_init.init(id, Context { making });
    }
}

impl Dispatch<WpSecurityContextV1, Context> for State {
    fn request(
        state: &mut State,
        _client: &Client,
        object: &WpSecurityContextV1,
        request: wp_security_context_v1::Request,
        context: &Context,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        use wp_security_context_v1::Request;
        if matches!(request, Request::Destroy) {
            return;
        }
        let mut making = context.lock();
        if making.committed {
            object.post_error(
                wp_security_context_v1::Error::AlreadyUsed,
                "the security context is committed already",
            );
            return;
        }
        let (named, name) = match request {
            Request::SetSandboxEngine { name } => (0, name),
            Request::SetAppId { app_id } => (1, app_id),
            Request::SetInstanceId { instance_id } => (2, instance_id),
            Request::Commit => {
                making.committed = true;
                if let Some(sockets) = making.sockets.take() {
                    let [engine, app, instance] = &making.names;
                    tracing::info!(?engine, ?app, ?instance, "a sandbox is served");
                    state.sandboxes.last += 1;
                    let number = state.sandboxes.last;
                    state.sandboxes.committed.push(Sandbox { number, sockets });
                }
                return;
            }
            _ => return,
        };
        if making.names[named].replace(name).is_some() {
            object.post_error(
                wp_security_context_v1::Error::AlreadySet,
                "this name of the sandbox is set already",
            );
        }
    }

    /// Never committed, its place is free again; committed, it is served on.
    fn destroyed(
        state: &mut State,
        _client: ClientId,
        _object: &WpSecurityContextV1,
        context: &Context,
    ) {
        if context.lock().sockets.take().is_some() {
            state.sandboxes.free_place();
        }
    }
}
