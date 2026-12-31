//! `ext-image-copy-capture-v1` and the outputs' half of `ext-image-capture-source-v1` (version 1
//! each): requests, events, errors and the small dispatch trait implemented by the core.

use std::time::Duration;

use yuna_types::PixelRect;

use crate::{NewObject, ObjectHandle, ObjectId, ProtocolError};

/// The version of `ext_output_image_capture_source_manager_v1` and of `ext_image_copy_capture_manager_v1`
/// Yuna offers.
pub const VERSION: u32 = 1;

/// Marker type for a newly created `ext_image_capture_source_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceInterface;

/// Marker type for a newly created `ext_image_copy_capture_session_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionInterface;

/// Marker type for a newly created `ext_image_copy_capture_cursor_session_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorSessionInterface;

/// Marker type for a newly created `ext_image_copy_capture_frame_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameInterface;

/// Protocol errors on `ext_image_copy_capture_manager_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ManagerError {
    /// An option that the protocol does not name.
    InvalidOption = 1,
}

impl ManagerError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Protocol errors on `ext_image_copy_capture_session_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum SessionError {
    /// A frame was asked while the session's last one lives.
    DuplicateFrame = 1,
}

impl SessionError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Protocol errors on `ext_image_copy_capture_cursor_session_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum CursorSessionError {
    /// Its session was asked twice.
    DuplicateSession = 1,
}

impl CursorSessionError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Protocol errors on `ext_image_copy_capture_frame_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum FrameError {
    /// A frame captured without a buffer.
    NoBuffer = 1,
    /// Damage of no size, or that begins before the buffer.
    InvalidBufferDamage = 2,
    /// Something other than its destruction was asked of a frame already captured.
    AlreadyCaptured = 3,
}

impl FrameError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Requests on `ext_output_image_capture_source_manager_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceManagerRequest {
    /// The client destroys its handle of the global; the sources it made live on.
    Destroy,
    /// Make a source of an output's image.
    CreateSource {
        /// The newly created `ext_image_capture_source_v1`.
        id: NewObject<SourceInterface>,
        /// The `wl_output`.
        output: ObjectId,
    },
}

/// The option of a session that has cursors painted onto its frames, in
/// [`ManagerRequest::CreateSession`].
pub const PAINT_CURSORS: u32 = 1;

/// Requests on `ext_image_copy_capture_manager_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManagerRequest {
    /// The client destroys its handle of the global; the sessions it made live on.
    Destroy,
    /// Begin to capture a source.
    CreateSession {
        /// The newly created `ext_image_copy_capture_session_v1`.
        id: NewObject<SessionInterface>,
        /// The `ext_image_capture_source_v1`.
        source: ObjectId,
        /// The options, as the client gives them: any bits.
        options: u32,
    },
    /// Begin to capture the images of the cursor over a source.
    CreatePointerCursorSession {
        /// The newly created `ext_image_copy_capture_cursor_session_v1`.
        id: NewObject<CursorSessionInterface>,
    },
}

/// Requests on `ext_image_copy_capture_cursor_session_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CursorSessionRequest {
    /// The client destroys the object.
    Destroy,
    /// The session of the cursor's images, once.
    GetCaptureSession {
        /// The newly created `ext_image_copy_capture_session_v1`.
        id: NewObject<SessionInterface>,
    },
}

/// Requests on `ext_image_copy_capture_session_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionRequest {
    /// The client destroys the object, which leaves its frame.
    Destroy,
    /// Make a frame, one at a time.
    CreateFrame {
        /// The newly created `ext_image_copy_capture_frame_v1`.
        id: NewObject<FrameInterface>,
    },
}

/// Requests on `ext_image_copy_capture_frame_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameRequest {
    /// The client destroys the object: what it asked is no more wanted.
    Destroy,
    /// Where the pixels go.
    AttachBuffer {
        /// The `wl_buffer`.
        buffer: ObjectId,
    },
    /// What the buffer lacks since it was last captured, as the client gives it: any numbers.
    DamageBuffer {
        /// Its left edge.
        x: i32,
        /// Its top edge.
        y: i32,
        /// Its width.
        width: i32,
        /// Its height.
        height: i32,
    },
    /// Capture, once.
    Capture,
}

/// Events on `ext_image_copy_capture_session_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionEvent {
    /// The size that buffers must have, in pixels.
    BufferSize {
        /// Its width.
        width: u32,
        /// Its height.
        height: u32,
    },
    /// A format that `wl_shm` buffers may have, by its number in `wl_shm`.
    ShmFormat(u32),
    /// What buffers must be was told whole.
    Done,
    /// The session is over.
    Stopped,
}

/// Why a frame failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum FailureReason {
    /// The client may ask again.
    Unknown = 0,
    /// Its buffer is not what the session was last told.
    BufferConstraints = 1,
    /// Its session is over.
    Stopped = 2,
}

/// Events on `ext_image_copy_capture_frame_v1`, one for each object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameEvent {
    /// The buffer holds the pixels, upright.
    Ready {
        /// What changed since the session's last frame, in the buffer's pixels.
        damage: Vec<PixelRect>,
        /// When the image is presented, on the monotonic clock.
        presented_at: Duration,
    },
    /// The buffer holds nothing to read.
    Failed(FailureReason),
}

/// The kinds of objects whose end the core is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectKind {
    /// An `ext_image_capture_source_v1`.
    Source,
    /// An `ext_image_copy_capture_cursor_session_v1`.
    CursorSession,
    /// An `ext_image_copy_capture_session_v1`.
    Session,
    /// An `ext_image_copy_capture_frame_v1`.
    Frame,
}

/// Small dispatch trait for the two protocols, implemented by the core.
///
/// Each request is validated by the protocol module and its resulting changes are applied before
/// the trait method returns, so that a `wl_display.sync` following the request observes them.
pub trait ImageCaptureDispatch {
    /// Handles a request on an `ext_output_image_capture_source_manager_v1`.
    fn capture_source_manager_request(
        &mut self,
        object: &ObjectHandle,
        request: SourceManagerRequest,
    );

    /// Handles a request on an `ext_image_copy_capture_manager_v1`.
    fn capture_manager_request(&mut self, object: &ObjectHandle, request: ManagerRequest);

    /// Handles a request on an `ext_image_copy_capture_cursor_session_v1`.
    fn cursor_session_request(&mut self, object: &ObjectHandle, request: CursorSessionRequest);

    /// Handles a request on an `ext_image_copy_capture_session_v1`.
    fn capture_session_request(&mut self, object: &ObjectHandle, request: SessionRequest);

    /// Handles a request on an `ext_image_copy_capture_frame_v1`.
    fn capture_frame_request(&mut self, object: &ObjectHandle, request: FrameRequest);

    /// Called when an object is destroyed, by request or as its client left.
    fn capture_object_destroyed(&mut self, kind: ObjectKind, object: &ObjectId);
}
