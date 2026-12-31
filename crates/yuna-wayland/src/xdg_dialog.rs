//! `xdg-dialog-v1` (version 1): requests, errors and the small dispatch trait implemented by the core.

use crate::{NewObject, ObjectHandle, ObjectId, ProtocolError};

/// The version of `xdg_wm_dialog_v1` Yuna offers.
pub const VERSION: u32 = 1;

/// Marker type for a newly created `xdg_dialog_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DialogInterface;

/// Protocol errors on `xdg_wm_dialog_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ManagerError {
    /// The window has an `xdg_dialog_v1` already.
    AlreadyUsed = 0,
}

impl ManagerError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Requests on `xdg_wm_dialog_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManagerRequest {
    /// The client destroys its handle of the global.
    Destroy,
    /// Say that a window is a dialog.
    GetXdgDialog {
        /// The newly created `xdg_dialog_v1`.
        id: NewObject<DialogInterface>,
        /// The `xdg_toplevel`.
        toplevel: ObjectId,
    },
}

/// Requests on `xdg_dialog_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogRequest {
    /// The client destroys the object: the window is no dialog any more.
    Destroy,
    /// The dialog keeps its user from its parent, or not any more.
    SetModal(bool),
}

/// Small dispatch trait for `xdg-dialog-v1`, implemented by the core, as
/// [`XdgShellDispatch`](crate::xdg_shell::XdgShellDispatch) is.
pub trait DialogDispatch {
    /// Handles a request on an `xdg_wm_dialog_v1`.
    fn dialog_manager_request(&mut self, object: &ObjectHandle, request: ManagerRequest);

    /// Handles a request on an `xdg_dialog_v1`.
    fn dialog_request(&mut self, object: &ObjectHandle, request: DialogRequest);

    /// Called when an `xdg_dialog_v1` is destroyed, by request or as its client left.
    fn dialog_destroyed(&mut self, object: &ObjectId);
}
