//! `wp_viewporter` (version 1): requests, errors and the small dispatch trait implemented by the core.
//! It sends no event.

use crate::{NewObject, ObjectHandle, ObjectId, ProtocolError};

/// The version of `wp_viewporter` Yuna offers.
pub const VERSION: u32 = 1;

/// Marker type for a newly created `wp_viewport`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewportInterface;

/// Protocol errors on `wp_viewporter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ViewporterError {
    /// The surface has a viewport already.
    ViewportExists = 0,
}

impl ViewporterError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Protocol errors on `wp_viewport`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ViewportError {
    /// A size that is negative or zero, or a corner that is negative.
    BadValue = 0,
    /// A source whose size is not whole, with no destination.
    BadSize = 1,
    /// A source that reaches out of the buffer.
    OutOfBuffer = 2,
    /// The surface was destroyed.
    NoSurface = 3,
}

impl ViewportError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Requests on `wp_viewporter`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewporterRequest {
    /// The client destroys its handle of the global; the viewports it made live on.
    Destroy,
    /// Make the viewport of a surface.
    GetViewport {
        /// The newly created `wp_viewport`.
        id: NewObject<ViewportInterface>,
        /// The `wl_surface`.
        surface: ObjectId,
    },
}

/// Requests on `wp_viewport`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ViewportRequest {
    /// The client destroys the object: its surface has no viewport from its next commit on.
    Destroy,
    /// The part of the buffer shown, in surface units; -1 four times unsets it.
    SetSource {
        /// Its left edge.
        x: f64,
        /// Its top edge.
        y: f64,
        /// Its width.
        width: f64,
        /// Its height.
        height: f64,
    },
    /// The size of the surface; -1 twice unsets it.
    SetDestination {
        /// Its width.
        width: i32,
        /// Its height.
        height: i32,
    },
}

/// Small dispatch trait for `wp_viewporter`, implemented by the core.
///
/// Each request is validated by the protocol module and its resulting changes are applied before
/// the trait method returns, so that a `wl_display.sync` following the request observes them.
pub trait ViewporterDispatch {
    /// Handles a request on a `wp_viewporter`.
    fn viewporter_request(&mut self, object: &ObjectHandle, request: ViewporterRequest);

    /// Handles a request on a `wp_viewport`.
    fn viewport_request(&mut self, object: &ObjectHandle, request: ViewportRequest);

    /// Called when a `wp_viewport` is destroyed, by request or as its client left.
    fn viewport_destroyed(&mut self, object: &ObjectId);
}
