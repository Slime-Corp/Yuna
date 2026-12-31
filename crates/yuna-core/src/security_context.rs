//! `wp-security-context-v1`: a sandbox engine, Flatpak, hands Yuna a listening socket for the
//! programs it isolates, and Yuna serves them there as *sandboxed* clients
//! ([the rules](../../../docs/rules/sandboxes.md)).
//!
//! A sandboxed client is served as any other of the seat, but never sees the sensitive globals
//! ([`is_trusted`](crate::state::is_trusted)): those that read or act past its own windows, and this protocol's own,
//! so that no sandbox widens itself.
//!
//! A context's life: `create_listener` gives the socket and a `close_fd`, the metadata names the
//! sandbox, `commit` has Yuna listen from the round's end on (`Compositor::serve_sandboxes`),
//! whether its client stays or not. It ends when the other end of `close_fd` closes, when the
//! socket can accept no more, or with its seat. The programs that connected before its socket or its
//! `close_fd` ended it are served, up to what a seat may hold: their connection was made.
//!
//! The socket is shared with the engine, which could take a connection between Yuna's check and
//! its `accept` once it made the socket block again: the engine is no sandboxed program, and
//! already acts as the user ([debt](../../../docs/debt.md)).

mod protocol;

use yuna_wayland::security_context::{ContextRequest, ManagerRequest, SecurityContextDispatch};
use yuna_wayland::{ObjectHandle, ObjectId};

use crate::state::State;
pub use protocol::MAX_SANDBOXES_PER_SEAT;
pub(crate) use protocol::{Sandbox, SandboxNumber, Sandboxes};

impl SecurityContextDispatch for State {
    fn security_context_manager_request(&mut self, object: &ObjectHandle, request: ManagerRequest) {
        if let Some(error) = self.sandboxes.handle_manager_request(object, request) {
            self.post(&error);
        }
    }

    fn security_context_request(&mut self, object: &ObjectHandle, request: ContextRequest) {
        if let Some(error) = self.sandboxes.handle_context_request(object, request) {
            self.post(&error);
        }
    }

    fn security_context_destroyed(&mut self, object: &ObjectId) {
        self.sandboxes.context_destroyed(object);
    }
}

yuna_wayland::delegate_security_context!(State);
