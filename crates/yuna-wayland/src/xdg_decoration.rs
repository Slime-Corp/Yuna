//! `xdg-decoration-unstable-v1` (version 2): requests, errors and the small dispatch trait implemented
//! by the core. Its one event goes with the window's configure
//! ([`ToplevelConfigure::decoration`](crate::xdg_shell::ToplevelConfigure::decoration)).

use crate::{NewObject, ObjectHandle, ObjectId, ProtocolError};

/// The version of `zxdg_decoration_manager_v1` Yuna offers.
pub const VERSION: u32 = 2;

/// The version from which a window that has a buffer may be given a decoration.
pub const AFTER_A_BUFFER_SINCE: u32 = 2;

/// Marker type for a newly created `zxdg_toplevel_decoration_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecorationInterface;

/// Protocol errors on `zxdg_toplevel_decoration_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum DecorationError {
    /// The window has a buffer already.
    UnconfiguredBuffer = 0,
    /// The window has a decoration object already.
    AlreadyConstructed = 1,
    /// The `xdg_toplevel` was destroyed before the decoration object.
    Orphaned = 2,
    /// The mode is none that the protocol names.
    InvalidMode = 3,
}

impl DecorationError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Requests on `zxdg_decoration_manager_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManagerRequest {
    /// The client destroys its handle of the global.
    Destroy,
    /// Create the decoration of a window.
    GetToplevelDecoration {
        /// The newly created `zxdg_toplevel_decoration_v1`.
        id: NewObject<DecorationInterface>,
        /// The `xdg_toplevel`.
        toplevel: ObjectId,
    },
}

/// Requests on `zxdg_toplevel_decoration_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecorationRequest {
    /// The client destroys the decoration.
    Destroy,
    /// The mode the client prefers, by its number in the protocol.
    SetMode {
        /// `zxdg_toplevel_decoration_v1.mode`.
        mode: u32,
    },
    /// The client prefers none.
    UnsetMode,
}

/// Small dispatch trait for `xdg-decoration-unstable-v1`, implemented by the core, as
/// [`XdgShellDispatch`](crate::xdg_shell::XdgShellDispatch) is.
pub trait DecorationDispatch {
    /// Handles a request on a `zxdg_decoration_manager_v1`.
    fn decoration_manager_request(&mut self, object: &ObjectHandle, request: ManagerRequest);

    /// Handles a request on a `zxdg_toplevel_decoration_v1`.
    fn decoration_request(&mut self, object: &ObjectHandle, request: DecorationRequest);

    /// Called when a `zxdg_toplevel_decoration_v1` is destroyed, by request or as its client left.
    fn decoration_destroyed(&mut self, object: &ObjectId);
}
