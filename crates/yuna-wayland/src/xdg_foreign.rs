//! `xdg-foreign-unstable-v2` (version 1): requests, errors and the small dispatch trait implemented by the
//! core. A client exports a window under a handle; another that was given the handle imports it, to make
//! it the parent of one of its own.

use crate::{NewObject, ObjectHandle, ObjectId, ProtocolError};

/// The version of `zxdg_exporter_v2` and of `zxdg_importer_v2` Yuna offers.
pub const VERSION: u32 = 1;

/// Marker type for a newly created `zxdg_exported_v2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportedInterface;

/// Marker type for a newly created `zxdg_imported_v2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportedInterface;

/// Protocol errors on `zxdg_exporter_v2` and on `zxdg_imported_v2`, which name them alike.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ForeignError {
    /// The surface has no `xdg_toplevel`.
    InvalidSurface = 0,
}

impl ForeignError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Requests on `zxdg_exporter_v2`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExporterRequest {
    /// The client destroys its handle of the global.
    Destroy,
    /// Export a window.
    ExportToplevel {
        /// The newly created `zxdg_exported_v2`.
        id: NewObject<ExportedInterface>,
        /// The window's `wl_surface`.
        surface: ObjectId,
    },
}

/// Requests on `zxdg_importer_v2`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImporterRequest {
    /// The client destroys its handle of the global.
    Destroy,
    /// Import a window.
    ImportToplevel {
        /// The newly created `zxdg_imported_v2`.
        id: NewObject<ImportedInterface>,
        /// The handle of its export, as the client gives it: any text.
        handle: String,
    },
}

/// Requests on `zxdg_imported_v2`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportedRequest {
    /// The client destroys the object: the window imported is the parent of none by it any more.
    Destroy,
    /// Make the window imported the parent of one of the client's.
    SetParentOf {
        /// The child's `wl_surface`.
        surface: ObjectId,
    },
}

/// Small dispatch trait for `xdg-foreign-unstable-v2`, implemented by the core, as
/// [`XdgShellDispatch`](crate::xdg_shell::XdgShellDispatch) is.
pub trait ForeignDispatch {
    /// Handles a request on a `zxdg_exporter_v2`.
    fn exporter_request(&mut self, object: &ObjectHandle, request: ExporterRequest);

    /// Handles a request on a `zxdg_importer_v2`.
    fn importer_request(&mut self, object: &ObjectHandle, request: ImporterRequest);

    /// Handles a request on a `zxdg_imported_v2`.
    fn imported_request(&mut self, object: &ObjectHandle, request: ImportedRequest);

    /// Called when a `zxdg_exported_v2` is destroyed, by request or as its client left.
    fn exported_destroyed(&mut self, object: &ObjectId);

    /// Called when a `zxdg_imported_v2` is destroyed, by request or as its client left.
    fn imported_destroyed(&mut self, object: &ObjectId);
}
