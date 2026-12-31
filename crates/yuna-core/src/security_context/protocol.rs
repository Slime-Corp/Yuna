//! `wp-security-context-v1`, a protocol module in Yuna's own shape
//! ([the rules](../../../../docs/rules/protocol-modules.md)): the sandboxes being made, and those
//! that Yuna's loop is to serve or that it saw end.

use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixListener;

use rustc_hash::FxHashMap;
use rustix::net::{AddressFamily, SocketType, sockopt};
use yuna_wayland::security_context::{ContextError, ContextRequest, ManagerError, ManagerRequest};
use yuna_wayland::{ObjectHandle, ObjectId, ProtocolError};

/// How many sandboxes a seat has at once, those being made included: one for each isolated
/// program that runs. Each holds two descriptors of Yuna's: one past them is inert, its socket
/// closed, so that its programs are refused rather than Yuna left without descriptors.
pub const MAX_SANDBOXES_PER_SEAT: usize = 128;

/// Names a sandbox while Yuna runs: never reused.
pub(crate) type SandboxNumber = u64;

/// The seat's sandboxes.
#[derive(Debug, Default)]
pub(crate) struct Sandboxes {
    /// The contexts, until their objects go.
    contexts: FxHashMap<ObjectId, Context>,
    last: SandboxNumber,
    /// How many sandboxes there are, those being made included, [`MAX_SANDBOXES_PER_SEAT`] at most.
    count: usize,
    /// Those committed in this round, for Yuna's loop to serve.
    pub committed: Vec<Sandbox>,
    /// Those that ended in this round.
    pub ended: Vec<SandboxNumber>,
}

/// A committed sandbox.
#[derive(Debug)]
pub(crate) struct Sandbox {
    pub number: SandboxNumber,
    pub sockets: Sockets,
}

/// What the engine gave for its sandbox.
#[derive(Debug)]
pub(crate) struct Sockets {
    /// The socket its programs connect to, listening already, non-blocking.
    pub listener: UnixListener,
    /// It hangs up when Yuna should listen no more.
    pub close: OwnedFd,
}

/// How far a context is made.
#[derive(Debug)]
struct Context {
    /// Its sockets, until it is committed; none for one past its seat's bound.
    sockets: Option<Sockets>,
    committed: bool,
    /// The sandbox's engine, application and instance, for the log.
    names: [Option<String>; 3],
}

impl Sandboxes {
    /// The error to post, if any.
    pub(crate) fn handle_manager_request(
        &mut self,
        object: &ObjectHandle,
        request: ManagerRequest,
    ) -> Option<ProtocolError> {
        let ManagerRequest::CreateListener {
            id,
            listen_fd,
            close_fd,
        } = request
        else {
            return None;
        };
        if !listens(&listen_fd) {
            return Some(ManagerError::InvalidListenFd.on(
                object.id().clone(),
                "listen_fd is not a Unix stream socket that listens",
            ));
        }
        let sockets = self.take_place().then(|| Sockets {
            listener: UnixListener::from(listen_fd),
            close: close_fd,
        });
        if sockets.is_none() {
            tracing::warn!(
                bound = MAX_SANDBOXES_PER_SEAT,
                "a sandbox is refused: its seat has too many"
            );
        }
        let context = Context {
            sockets,
            committed: false,
            names: [None, None, None],
        };
        self.contexts.insert(id.id().clone(), context);
        None
    }

    /// The error to post, if any.
    pub(crate) fn handle_context_request(
        &mut self,
        object: &ObjectHandle,
        request: ContextRequest,
    ) -> Option<ProtocolError> {
        if request == ContextRequest::Destroy {
            return None;
        }
        let context = self.contexts.get_mut(object.id())?;
        if context.committed {
            return Some(ContextError::AlreadyUsed.on(
                object.id().clone(),
                "the security context is committed already",
            ));
        }
        let (named, name) = match request {
            ContextRequest::SetSandboxEngine { name } => (0, name),
            ContextRequest::SetAppId { app_id } => (1, app_id),
            ContextRequest::SetInstanceId { instance_id } => (2, instance_id),
            ContextRequest::Commit => {
                context.committed = true;
                if let Some(sockets) = context.sockets.take() {
                    let [engine, app, instance] = &context.names;
                    tracing::info!(?engine, ?app, ?instance, "a sandbox is served");
                    self.last += 1;
                    let number = self.last;
                    self.committed.push(Sandbox { number, sockets });
                }
                return None;
            }
            ContextRequest::Destroy => return None,
        };
        context.names[named].replace(name).map(|_| {
            ContextError::AlreadySet.on(
                object.id().clone(),
                "this name of the sandbox is set already",
            )
        })
    }

    /// A context's object is destroyed. Never committed, its place is free again; committed, its
    /// sandbox is served on.
    pub(crate) fn context_destroyed(&mut self, object: &ObjectId) {
        let context = self.contexts.remove(object);
        if context.is_some_and(|context| context.sockets.is_some()) {
            self.free_place();
        }
    }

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
        self.contexts.clear();
        self.count = 0;
        self.committed.clear();
    }
}

/// Whether `socket` is what the protocol asks: a Unix stream socket that listens.
fn listens(socket: &OwnedFd) -> bool {
    let socket = socket.as_fd();
    sockopt::socket_domain(socket) == Ok(AddressFamily::UNIX)
        && sockopt::socket_type(socket) == Ok(SocketType::STREAM)
        && sockopt::socket_acceptconn(socket) == Ok(true)
}

#[cfg(test)]
mod tests {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::SocketAddr;

    use yuna_wayland::NewObject;

    use super::*;

    fn object(id: u32) -> ObjectHandle {
        ObjectHandle::synthetic(1, id, 1)
    }

    /// Makes a context, the object `id`, of a socket that listens at a name of its own.
    fn make(sandboxes: &mut Sandboxes, test: &str, id: u32) {
        let name = format!("yuna-unit-{test}-{}-{id}", std::process::id());
        let address = SocketAddr::from_abstract_name(name).expect("an address");
        let listener = UnixListener::bind_addr(&address).expect("a listening socket");
        let (close, _) = std::io::pipe().expect("a pipe");
        let request = ManagerRequest::CreateListener {
            id: NewObject::new(object(id)),
            listen_fd: listener.into(),
            close_fd: close.into(),
        };
        assert_eq!(sandboxes.handle_manager_request(&object(2), request), None);
    }

    fn ask(sandboxes: &mut Sandboxes, id: u32, request: ContextRequest) -> Option<u32> {
        let error = sandboxes.handle_context_request(&object(id), request)?;
        assert_eq!(&error.object, object(id).id());
        Some(error.code)
    }

    fn app(name: &str) -> ContextRequest {
        ContextRequest::SetAppId {
            app_id: name.to_owned(),
        }
    }

    #[test]
    fn a_context_is_committed_once_with_each_name_once() {
        let mut sandboxes = Sandboxes::default();
        make(&mut sandboxes, "once", 3);
        make(&mut sandboxes, "once", 4);
        assert_eq!(ask(&mut sandboxes, 3, app("a")), None);
        assert_eq!(ask(&mut sandboxes, 4, app("a")), None, "another context's");
        assert_eq!(ask(&mut sandboxes, 4, app("b")), Some(2));
        assert_eq!(ask(&mut sandboxes, 3, ContextRequest::Commit), None);
        assert_eq!(sandboxes.committed.len(), 1);
        for late in [app("a"), ContextRequest::Commit] {
            assert_eq!(ask(&mut sandboxes, 3, late), Some(1));
        }
        assert_eq!(ask(&mut sandboxes, 3, ContextRequest::Destroy), None);
    }

    #[test]
    fn a_context_gone_frees_its_place_unless_its_sandbox_is_served() {
        let mut sandboxes = Sandboxes::default();
        make(&mut sandboxes, "place", 3);
        make(&mut sandboxes, "place", 4);
        ask(&mut sandboxes, 3, ContextRequest::Commit);
        for id in [3, 4] {
            sandboxes.context_destroyed(object(id).id());
        }
        assert_eq!(sandboxes.count, 1);
        assert!(sandboxes.contexts.is_empty());

        // One past the bound holds no socket and no place.
        for id in 5..(5 + MAX_SANDBOXES_PER_SEAT as u32) {
            make(&mut sandboxes, "place", id);
        }
        let last = 4 + MAX_SANDBOXES_PER_SEAT as u32;
        assert_eq!(sandboxes.count, MAX_SANDBOXES_PER_SEAT);
        sandboxes.committed.clear();
        assert_eq!(ask(&mut sandboxes, last, ContextRequest::Commit), None);
        assert!(sandboxes.committed.is_empty());
        sandboxes.context_destroyed(object(last).id());
        assert_eq!(sandboxes.count, MAX_SANDBOXES_PER_SEAT);
    }
}
