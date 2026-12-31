//! `linux-dmabuf-v1` (version 6): requests, events, errors and the small dispatch trait implemented by
//! the core.

use std::os::fd::{BorrowedFd, OwnedFd};

use crate::{NewObject, ObjectHandle, ObjectId, ProtocolError};

/// The version of `zwp_linux_dmabuf_v1` Yuna offers.
pub const VERSION: u32 = 6;

/// The most planes a buffer has, which no format of DRM's passes.
pub const MOST_PLANES: usize = 4;

/// Marker type for a newly created `zwp_linux_buffer_params_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParamsInterface;

/// Marker type for a newly created `zwp_linux_dmabuf_feedback_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeedbackInterface;

/// Protocol errors on `zwp_linux_buffer_params_v1`. The one it lacks, `invalid_wl_buffer`, would end a
/// client whose buffer is refused through no fault of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ParamsError {
    /// Something other than its destruction was asked of an object that made a buffer already.
    AlreadyUsed = 0,
    /// A plane past the most a buffer has.
    PlaneIndex = 1,
    /// A plane given twice.
    PlaneSet = 2,
    /// A buffer without a plane, or that lacks one before its last.
    Incomplete = 3,
    /// A format that is not offered, or planes of several modifiers.
    InvalidFormat = 4,
    /// A width or a height that is not positive.
    InvalidDimensions = 5,
    /// A plane that does not lie in its file.
    OutOfBounds = 6,
    /// A device's number of another size than a `dev_t`.
    InvalidDeviceSize = 8,
}

impl ParamsError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Requests on `zwp_linux_dmabuf_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DmabufRequest {
    /// The client destroys its handle of the global; what it made lives on.
    Destroy,
    /// Begin to describe a buffer.
    CreateParams {
        /// The newly created `zwp_linux_buffer_params_v1`.
        id: NewObject<ParamsInterface>,
    },
    /// Tell how buffers are best made, for any surface.
    GetDefaultFeedback {
        /// The newly created `zwp_linux_dmabuf_feedback_v1`.
        id: NewObject<FeedbackInterface>,
    },
    /// Tell how the buffers of one surface are best made.
    GetSurfaceFeedback {
        /// The newly created `zwp_linux_dmabuf_feedback_v1`.
        id: NewObject<FeedbackInterface>,
        /// The `wl_surface`.
        surface: ObjectId,
    },
}

/// The image that a client says its planes hold: any numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Image {
    /// Its width, in pixels.
    pub width: i32,
    /// Its height, in pixels.
    pub height: i32,
    /// Its format, one of DRM's codes.
    pub format: u32,
    /// The bits of `zwp_linux_buffer_params_v1.flags`: turned upside down, interlaced.
    pub flags: u32,
}

/// Requests on `zwp_linux_buffer_params_v1`, but the one that makes a buffer at once
/// ([`LinuxDmabufDispatch::dmabuf_created_at_once`]).
#[derive(Debug)]
pub enum ParamsRequest {
    /// The client destroys the object: the buffer it made lives on.
    Destroy,
    /// A plane of the buffer.
    Add {
        /// The file that names its memory.
        file: OwnedFd,
        /// Which plane it is, from 0.
        index: u32,
        /// Where it starts in the file, in bytes.
        offset: u32,
        /// From one row to the next, in bytes.
        stride: u32,
        /// How its pixels lie in memory, one of DRM's modifiers.
        modifier: u64,
    },
    /// The device that is to read the buffer, a `dev_t` as the client gives it: any bytes.
    SetSamplingDevice(Vec<u8>),
    /// Make the buffer, and tell its client ([`Display::send_dmabuf_created`],
    /// [`Display::send_dmabuf_failed`]).
    ///
    /// [`Display::send_dmabuf_created`]: crate::Display::send_dmabuf_created
    /// [`Display::send_dmabuf_failed`]: crate::Display::send_dmabuf_failed
    Create(Image),
}

/// The flag of a tranche whose device reads the buffers, from version 6.
pub const SAMPLING: u32 = 2;

/// What a `zwp_linux_dmabuf_feedback_v1` tells: one tranche, whose formats are all those of the table.
#[derive(Debug, Clone, Copy)]
pub struct Feedback<'a> {
    /// Whether the device is told as the main one too, which version 6 no longer does.
    pub names_main_device: bool,
    /// The table of formats: for each, its code in 4 bytes, 4 bytes of nothing, and its modifier in 8,
    /// in the machine's order.
    pub table: BorrowedFd<'a>,
    /// How many formats it lists.
    pub formats: u16,
    /// The device, a `dev_t`.
    pub device: u64,
    /// The tranche's flags: [`SAMPLING`] from version 6, none before.
    pub flags: u32,
}

/// A format told to a client bound before version 4, which has no feedback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatEvent {
    /// To one bound before version 3: a format, whose modifier its driver knows.
    Format(u32),
    /// A format and its modifier.
    Modifier(u32, u64),
}

/// Small dispatch trait for `linux-dmabuf`, implemented by the core.
///
/// Each request is validated by the protocol module and its resulting changes are applied before
/// the trait method returns, so that a `wl_display.sync` following the request observes them.
pub trait LinuxDmabufDispatch {
    /// What the core keeps with the `wl_buffer` of a dmabuf, until its own store holds buffers (M2.16):
    /// the one object of Yuna's modules that carries more than its handle.
    type Buffer: Send + Sync + 'static;

    /// Called when a client binds the global.
    fn linux_dmabuf_bound(&mut self, object: &ObjectHandle);

    /// Handles a request on a `zwp_linux_dmabuf_v1`.
    fn linux_dmabuf_request(&mut self, object: &ObjectHandle, request: DmabufRequest);

    /// Handles a request on a `zwp_linux_buffer_params_v1`.
    fn dmabuf_params_request(&mut self, params: &ObjectHandle, request: ParamsRequest);

    /// Handles the request of a `zwp_linux_buffer_params_v1` whose client gives the new `wl_buffer` its
    /// name and does not wait: what the buffer holds. None once an error ended the client.
    fn dmabuf_created_at_once(
        &mut self,
        params: &ObjectHandle,
        image: Image,
    ) -> Option<Self::Buffer>;

    /// Called when a `zwp_linux_buffer_params_v1` is destroyed, by request or as its client left.
    fn dmabuf_params_destroyed(&mut self, params: &ObjectId);
}
