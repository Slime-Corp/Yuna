//! `color-representation-v1` (version 1): requests, events, errors and the small dispatch trait
//! implemented by the core.
//!
//! Every value keeps the protocol's numbers: the protocol module says what they mean.

use crate::{NewObject, ObjectHandle, ObjectId, ProtocolError};

/// The version of `wp_color_representation_manager_v1` Yuna offers.
pub const VERSION: u32 = 1;

/// Marker type for a newly created `wp_color_representation_surface_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RepresentationInterface;

/// Protocol errors on `wp_color_representation_manager_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ManagerError {
    /// The surface has a colour representation already.
    SurfaceExists = 1,
}

impl ManagerError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Protocol errors on `wp_color_representation_surface_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum RepresentationError {
    /// An alpha mode that is not offered.
    AlphaMode = 1,
    /// Coefficients and a range that are not offered together.
    Coefficients = 2,
    /// What is set does not go with the format of the surface's buffer.
    PixelFormat = 3,
    /// The surface was destroyed.
    Inert = 4,
    /// No such place of the chroma.
    ChromaLocation = 5,
}

impl RepresentationError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Requests on `wp_color_representation_manager_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManagerRequest {
    /// The client destroys its handle of the global; the objects it made live on.
    Destroy,
    /// Make the colour representation of a surface.
    GetSurface {
        /// The newly created `wp_color_representation_surface_v1`.
        id: NewObject<RepresentationInterface>,
        /// The `wl_surface`.
        surface: ObjectId,
    },
}

/// Events of `wp_color_representation_manager_v1`, all sent as it is bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManagerEvent {
    /// An alpha mode that a client may set.
    SupportedAlphaMode(u32),
    /// Coefficients and a range that a client may set together.
    SupportedCoefficientsAndRange {
        /// The coefficients.
        coefficients: u32,
        /// The range.
        range: u32,
    },
    /// All was told.
    Done,
}

/// Requests on `wp_color_representation_surface_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepresentationRequest {
    /// The client destroys the object: nothing is set from its surface's next commit on.
    Destroy,
    /// How the alpha weighs on the colours.
    SetAlphaMode(u32),
    /// What turns luma and chroma into colours, and which codes hold them.
    SetCoefficientsAndRange {
        /// The coefficients.
        coefficients: u32,
        /// The range.
        range: u32,
    },
    /// Where the chroma that four pixels share was taken.
    SetChromaLocation(u32),
}

/// Small dispatch trait for `color-representation-v1`, implemented by the core.
///
/// Each request is validated by the protocol module and its resulting changes are applied before
/// the trait method returns, so that a `wl_display.sync` following the request observes them.
pub trait ColourRepresentationDispatch {
    /// A client bound the global: it is told what it may set.
    fn representation_manager_bound(&mut self, object: &ObjectHandle);

    /// Handles a request on a `wp_color_representation_manager_v1`.
    fn representation_manager_request(&mut self, object: &ObjectHandle, request: ManagerRequest);

    /// Handles a request on a `wp_color_representation_surface_v1`.
    fn representation_request(&mut self, object: &ObjectHandle, request: RepresentationRequest);

    /// Called when a `wp_color_representation_surface_v1` is destroyed, by request or as its client left.
    fn representation_destroyed(&mut self, object: &ObjectId);
}
