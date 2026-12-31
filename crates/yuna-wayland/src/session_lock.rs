//! `ext-session-lock-v1` (version 1): requests, events, errors and the small dispatch trait
//! implemented by the core.

use crate::{NewObject, ObjectHandle, ObjectId, ProtocolError, Serial};

/// The version of `ext_session_lock_manager_v1` Yuna offers.
pub const VERSION: u32 = 1;

/// The Wayland surface role name assigned to lock surfaces.
pub const SURFACE_ROLE: &str = "ext_session_lock_surface_v1";

/// Marker type for a newly created `ext_session_lock_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockInterface;

/// Marker type for a newly created `ext_session_lock_surface_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockSurfaceInterface;

/// Protocol errors on `ext_session_lock_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum LockError {
    /// The lock was destroyed once `locked` was sent.
    InvalidDestroy = 0,
    /// An unlock was asked, `locked` never sent.
    InvalidUnlock = 1,
    /// The `wl_surface` already has another role.
    Role = 2,
    /// The output already has a lock surface.
    DuplicateOutput = 3,
    /// The `wl_surface` already has a buffer attached or committed.
    AlreadyConstructed = 4,
}

impl LockError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Protocol errors on `ext_session_lock_surface_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum LockSurfaceError {
    /// The surface was committed before its first `ack_configure`.
    CommitBeforeFirstAck = 0,
    /// The surface was committed without a buffer.
    NullBuffer = 1,
    /// The surface has another size than the configure acknowledged last.
    DimensionsMismatch = 2,
    /// The serial acknowledged is of no configure sent, or of one acknowledged already.
    InvalidSerial = 3,
}

impl LockSurfaceError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Requests on `ext_session_lock_manager_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManagerRequest {
    /// The client destroys its handle of the global.
    Destroy,
    /// Lock the session.
    Lock {
        /// The newly created `ext_session_lock_v1`.
        id: NewObject<LockInterface>,
    },
}

/// Requests on `ext_session_lock_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockRequest {
    /// The client destroys the lock without an unlock.
    Destroy,
    /// Create the lock surface of an output.
    GetLockSurface {
        /// The newly created `ext_session_lock_surface_v1`.
        id: NewObject<LockSurfaceInterface>,
        /// The `wl_surface` taking the role.
        surface: ObjectId,
        /// The `wl_output` to show it on.
        output: ObjectId,
    },
    /// Unlock the session, and destroy the lock.
    UnlockAndDestroy,
}

/// Requests on `ext_session_lock_surface_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockSurfaceRequest {
    /// The client destroys the lock surface.
    Destroy,
    /// Acknowledge a `configure` event by serial.
    AckConfigure {
        /// The serial from `configure`.
        serial: Serial,
    },
}

/// Events sent on `ext_session_lock_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockEvent {
    /// The session is locked: no output shows it any more.
    Locked,
    /// The lock was refused, or is over: its client destroys it.
    Finished,
}

/// The event sent on `ext_session_lock_surface_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Configure {
    /// The serial that the client acknowledges.
    pub serial: Serial,
    /// The width that the surface must have, in logical units.
    pub width: u32,
    /// Its height.
    pub height: u32,
}

/// Small dispatch trait for `ext-session-lock-v1`, implemented by the core.
///
/// Each request is validated by the protocol module and its resulting changes are applied before
/// the trait method returns, so that a `wl_display.sync` following the request observes them.
pub trait SessionLockDispatch {
    /// Handles a request on an `ext_session_lock_manager_v1`.
    fn lock_manager_request(&mut self, object: &ObjectHandle, request: ManagerRequest);

    /// Handles a request on an `ext_session_lock_v1`.
    fn lock_request(&mut self, object: &ObjectHandle, request: LockRequest);

    /// Handles a request on an `ext_session_lock_surface_v1`.
    fn lock_surface_request(&mut self, object: &ObjectHandle, request: LockSurfaceRequest);

    /// Called when an `ext_session_lock_v1` is destroyed, by request or as its client left.
    fn lock_destroyed(&mut self, object: &ObjectId);

    /// Called when an `ext_session_lock_surface_v1` is destroyed, by request or as its client left.
    fn lock_surface_destroyed(&mut self, object: &ObjectId);
}
