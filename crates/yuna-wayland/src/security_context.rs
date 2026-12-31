//! `wp-security-context-v1` (version 1): requests, errors and the small dispatch trait implemented by
//! the core. It sends no event.

use std::os::fd::OwnedFd;

use crate::{NewObject, ObjectHandle, ObjectId, ProtocolError};

/// The version of `wp_security_context_manager_v1` Yuna offers.
pub const VERSION: u32 = 1;

/// Marker type for a newly created `wp_security_context_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextInterface;

/// Protocol errors on `wp_security_context_manager_v1`.
///
/// Its other one, `nested`, is never posted: a sandboxed client does not see the manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ManagerError {
    /// What was given is not a Unix stream socket that listens.
    InvalidListenFd = 1,
}

impl ManagerError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Protocol errors on `wp_security_context_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ContextError {
    /// Something other than its destruction was asked of a context already committed.
    AlreadyUsed = 1,
    /// A name of the sandbox was set twice.
    AlreadySet = 2,
}

impl ContextError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Requests on `wp_security_context_manager_v1`.
#[derive(Debug)]
pub enum ManagerRequest {
    /// The client destroys its handle of the global; the contexts it made live on.
    Destroy,
    /// Make the context of a sandbox.
    CreateListener {
        /// The newly created `wp_security_context_v1`.
        id: NewObject<ContextInterface>,
        /// The socket that the sandbox's programs connect to, as the client gives it: any descriptor.
        listen_fd: OwnedFd,
        /// It hangs up when the compositor should listen no more.
        close_fd: OwnedFd,
    },
}

/// Requests on `wp_security_context_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextRequest {
    /// The client destroys the object; a sandbox already committed lives on.
    Destroy,
    /// Who makes the sandbox.
    SetSandboxEngine {
        /// Its name, such as `org.flatpak`.
        name: String,
    },
    /// The program that the sandbox isolates.
    SetAppId {
        /// Its id, in the engine's own terms.
        app_id: String,
    },
    /// Which of that program's sandboxes it is.
    SetInstanceId {
        /// Its id, in the engine's own terms.
        instance_id: String,
    },
    /// Listen on the socket, under the names set.
    Commit,
}

/// Small dispatch trait for `wp-security-context-v1`, implemented by the core.
///
/// Each request is validated by the protocol module and its resulting changes are applied before
/// the trait method returns, so that a `wl_display.sync` following the request observes them.
pub trait SecurityContextDispatch {
    /// Handles a request on a `wp_security_context_manager_v1`.
    fn security_context_manager_request(&mut self, object: &ObjectHandle, request: ManagerRequest);

    /// Handles a request on a `wp_security_context_v1`.
    fn security_context_request(&mut self, object: &ObjectHandle, request: ContextRequest);

    /// Called when a `wp_security_context_v1` is destroyed, by request or as its client left.
    fn security_context_destroyed(&mut self, object: &ObjectId);
}
