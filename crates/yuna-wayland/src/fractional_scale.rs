//! `wp_fractional_scale_v1` (version 1): requests, errors and the small dispatch trait implemented by
//! the core. Its one event tells a surface the scale that it had better draw at.

use crate::{NewObject, ObjectHandle, ObjectId, ProtocolError};

/// The version of `wp_fractional_scale_manager_v1` Yuna offers.
pub const VERSION: u32 = 1;

/// Marker type for a newly created `wp_fractional_scale_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FractionalScaleInterface;

/// Protocol errors on `wp_fractional_scale_manager_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ManagerError {
    /// The surface has a fractional scale object already.
    FractionalScaleExists = 0,
}

impl ManagerError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Requests on `wp_fractional_scale_manager_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManagerRequest {
    /// The client destroys its handle of the global; the objects it made live on.
    Destroy,
    /// Make the object that tells a surface its scale.
    GetFractionalScale {
        /// The newly created `wp_fractional_scale_v1`.
        id: NewObject<FractionalScaleInterface>,
        /// The `wl_surface`.
        surface: ObjectId,
    },
}

/// Small dispatch trait for `wp_fractional_scale_v1`, implemented by the core.
///
/// Each request is validated by the protocol module and its resulting changes are applied before
/// the trait method returns, so that a `wl_display.sync` following the request observes them.
pub trait FractionalScaleDispatch {
    /// Handles a request on a `wp_fractional_scale_manager_v1`.
    fn fractional_scale_request(&mut self, object: &ObjectHandle, request: ManagerRequest);

    /// Called when a `wp_fractional_scale_v1` is destroyed, by its one request or as its client left.
    fn fractional_scale_destroyed(&mut self, object: &ObjectId);
}
