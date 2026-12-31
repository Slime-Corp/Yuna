//! `wl_output` (version 4) and `xdg-output` (version 3): requests, events and the small dispatch trait
//! implemented by the core. Neither has an error.

use crate::{NewObject, ObjectHandle, ObjectId};

/// The version of `wl_output` Yuna offers.
pub const OUTPUT_VERSION: u32 = 4;

/// The version of `zxdg_output_manager_v1` Yuna offers.
pub const XDG_OUTPUT_VERSION: u32 = 3;

/// Marker type for a newly created `zxdg_output_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XdgOutputInterface;

/// What Yuna keeps with an output's global: the core's number for the output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputGlobal(pub u64);

/// Events on `wl_output`. Some have a version of the object since which they may be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputEvent {
    /// Its place, and what the monitor is. Yuna tells no physical size, no order of its subpixels
    /// and no transform.
    Geometry {
        /// The place of its top-left corner among the outputs.
        position: (i32, i32),
        /// Who made it.
        make: String,
        /// Which model it is.
        model: String,
    },
    /// The mode it is driven at, which is the one it prefers: Yuna announces no other.
    Mode {
        /// In physical pixels.
        size: (i32, i32),
        /// In millihertz.
        refresh: i32,
    },
    /// The scale of its content, a whole number; from version 2.
    Scale(i32),
    /// The events before are to be taken as one change; from version 2.
    Done,
    /// Its name, which no other output has; from version 4.
    Name(String),
    /// What to call it before a person; from version 4.
    Description(String),
}

/// Events on `zxdg_output_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XdgOutputEvent {
    /// The place of its top-left corner, in its client's logical units.
    LogicalPosition(i32, i32),
    /// Its size, in its client's logical units.
    LogicalSize(i32, i32),
    /// The events before are to be taken as one change; before version 3, where `wl_output`'s `done`
    /// says it.
    Done,
    /// Its name; from version 2.
    Name(String),
    /// What to call it before a person; from version 2.
    Description(String),
}

/// Requests on `zxdg_output_manager_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XdgOutputManagerRequest {
    /// The client destroys its handle of the global; the objects it made live on.
    Destroy,
    /// Tell an output's logical place and size.
    GetXdgOutput {
        /// The newly created `zxdg_output_v1`.
        id: NewObject<XdgOutputInterface>,
        /// The `wl_output`.
        output: ObjectId,
    },
}

/// Small dispatch trait for `wl_output` and `xdg-output`, implemented by the core.
///
/// What a request changes is applied before the trait method returns, so that a `wl_display.sync`
/// following the request observes it.
pub trait OutputDispatch {
    /// A client bound the global of `output`: `object` is its `wl_output`.
    fn output_bound(&mut self, output: u64, object: &ObjectHandle);

    /// Called when a `wl_output` is destroyed, by request or as its client left.
    fn output_object_destroyed(&mut self, object: &ObjectId);

    /// Handles a request on a `zxdg_output_manager_v1`.
    fn xdg_output_manager_request(
        &mut self,
        object: &ObjectHandle,
        request: XdgOutputManagerRequest,
    );

    /// Called when a `zxdg_output_v1` is destroyed, by request or as its client left.
    fn xdg_output_destroyed(&mut self, object: &ObjectId);
}
