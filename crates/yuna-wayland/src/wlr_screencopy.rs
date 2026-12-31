//! `wlr-screencopy-unstable-v1` (version 3): requests, events, errors and the small dispatch trait
//! implemented by the core.

use std::time::Duration;

use yuna_types::PixelRect;

use crate::{NewObject, ObjectHandle, ObjectId, ProtocolError};

/// The version of `zwlr_screencopy_manager_v1` Yuna offers: the protocol's last.
pub const VERSION: u32 = 3;

/// Marker type for a newly created `zwlr_screencopy_frame_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameInterface;

/// Protocol errors on `zwlr_screencopy_frame_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum FrameError {
    /// A frame copied twice.
    AlreadyUsed = 0,
    /// A buffer that is not what the frame was told.
    InvalidBuffer = 1,
}

impl FrameError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// A part of an output, in its logical coordinates, as a client gives it: any numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    /// Its left edge.
    pub x: i32,
    /// Its top edge.
    pub y: i32,
    /// Its width.
    pub width: i32,
    /// Its height.
    pub height: i32,
}

/// Requests on `zwlr_screencopy_manager_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManagerRequest {
    /// The client destroys its handle of the global; the frames it made live on.
    Destroy,
    /// Make a frame of an output.
    CaptureOutput {
        /// The newly created `zwlr_screencopy_frame_v1`.
        id: NewObject<FrameInterface>,
        /// The `wl_output`.
        output: ObjectId,
        /// The part of it wanted; none for all of it.
        region: Option<Region>,
        /// Whether cursors are painted onto the frame.
        with_cursors: bool,
    },
}

/// Requests on `zwlr_screencopy_frame_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameRequest {
    /// The client destroys the object: what it asked is no more wanted.
    Destroy,
    /// Copy, once.
    Copy {
        /// The `wl_buffer` that the pixels go to.
        buffer: ObjectId,
        /// Whether to wait for something new, and to tell what it is.
        with_damage: bool,
    },
}

/// Events on `zwlr_screencopy_frame_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameEvent {
    /// What a `wl_shm` buffer is to be.
    Buffer {
        /// Its format, by its number in `wl_shm`.
        format: u32,
        /// Its width in pixels.
        width: u32,
        /// Its height in pixels.
        height: u32,
        /// The bytes of its rows.
        stride: u32,
    },
    /// What a dmabuf is to be, from version 3.
    LinuxDmabuf {
        /// Its format, by its DRM code.
        format: u32,
        /// Its width in pixels.
        width: u32,
        /// Its height in pixels.
        height: u32,
    },
    /// What buffers are to be was told whole, from version 3.
    BufferDone,
    /// The buffer holds the pixels, upright.
    Ready {
        /// What changed since the client's last copy, in the buffer's pixels: told to a client that asked.
        damage: Vec<PixelRect>,
        /// When the image is presented, on the monotonic clock.
        presented_at: Duration,
    },
    /// The buffer holds nothing to read.
    Failed,
}

/// The kinds of objects whose end the core is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectKind {
    /// A `zwlr_screencopy_manager_v1`.
    Manager,
    /// A `zwlr_screencopy_frame_v1`.
    Frame,
}

/// Small dispatch trait for `wlr-screencopy-unstable-v1`, implemented by the core.
///
/// Each request is validated by the protocol module and its resulting changes are applied before
/// the trait method returns, so that a `wl_display.sync` following the request observes them.
pub trait WlrScreencopyDispatch {
    /// Handles a request on a `zwlr_screencopy_manager_v1`.
    fn screencopy_manager_request(&mut self, object: &ObjectHandle, request: ManagerRequest);

    /// Handles a request on a `zwlr_screencopy_frame_v1`.
    fn screencopy_frame_request(&mut self, object: &ObjectHandle, request: FrameRequest);

    /// Called when an object is destroyed, by request or as its client left.
    fn screencopy_object_destroyed(&mut self, kind: ObjectKind, object: &ObjectId);
}
