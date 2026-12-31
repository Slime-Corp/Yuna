//! `wp_linux_drm_syncobj_v1` (version 1): requests, errors and the small dispatch trait implemented by
//! the core. It sends no event.

use std::os::fd::OwnedFd;

use crate::{NewObject, ObjectHandle, ObjectId, ProtocolError};

/// The version of `wp_linux_drm_syncobj_manager_v1` Yuna offers.
pub const VERSION: u32 = 1;

/// Marker type for a newly created `wp_linux_drm_syncobj_surface_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncobjSurfaceInterface;

/// Marker type for a newly created `wp_linux_drm_syncobj_timeline_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimelineInterface;

/// Protocol errors on `wp_linux_drm_syncobj_manager_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ManagerError {
    /// The surface has a synchronisation object already.
    SurfaceExists = 0,
    /// The file is no timeline.
    InvalidTimeline = 1,
}

impl ManagerError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Protocol errors on `wp_linux_drm_syncobj_surface_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum SyncobjSurfaceError {
    /// The surface was destroyed.
    NoSurface = 1,
    /// The buffer committed is no dmabuf.
    UnsupportedBuffer = 2,
    /// A point committed without a buffer.
    NoBuffer = 3,
    /// A buffer committed without the point that says when it is drawn.
    NoAcquirePoint = 4,
    /// A buffer committed without the point that gives it back.
    NoReleasePoint = 5,
    /// Of one timeline, a release point that is not after the acquire point.
    ConflictingPoints = 6,
}

impl SyncobjSurfaceError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Requests on `wp_linux_drm_syncobj_manager_v1`.
#[derive(Debug)]
pub enum ManagerRequest {
    /// The client destroys its handle of the global; the objects it made live on.
    Destroy,
    /// Make the object that gives the points of a surface's buffers.
    GetSurface {
        /// The newly created `wp_linux_drm_syncobj_surface_v1`.
        id: NewObject<SyncobjSurfaceInterface>,
        /// The `wl_surface`.
        surface: ObjectId,
    },
    /// Take a timeline of the client's.
    ImportTimeline {
        /// The newly created `wp_linux_drm_syncobj_timeline_v1`.
        id: NewObject<TimelineInterface>,
        /// The file that names it.
        file: OwnedFd,
    },
}

/// Which of its two points a client gives a buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointKind {
    /// Reached once the buffer is drawn.
    Acquire,
    /// Reached by Yuna once it no longer reads the buffer.
    Release,
}

/// Requests on `wp_linux_drm_syncobj_surface_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncobjSurfaceRequest {
    /// The client destroys the object, and the points it gave since the last commit with it.
    Destroy,
    /// A point of the buffer that the next commit attaches.
    SetPoint {
        /// Which.
        kind: PointKind,
        /// The `wp_linux_drm_syncobj_timeline_v1`.
        timeline: ObjectId,
        /// Its place on the timeline.
        point: u64,
    },
}

/// Small dispatch trait for `wp_linux_drm_syncobj_v1`, implemented by the core.
///
/// Each request is validated by the protocol module and its resulting changes are applied before
/// the trait method returns, so that a `wl_display.sync` following the request observes them.
pub trait DrmSyncobjDispatch {
    /// Handles a request on a `wp_linux_drm_syncobj_manager_v1`.
    fn syncobj_manager_request(&mut self, object: &ObjectHandle, request: ManagerRequest);

    /// Handles a request on a `wp_linux_drm_syncobj_surface_v1`.
    fn syncobj_surface_request(&mut self, object: &ObjectHandle, request: SyncobjSurfaceRequest);

    /// Called when a `wp_linux_drm_syncobj_surface_v1` is destroyed, by request or as its client left.
    fn syncobj_surface_destroyed(&mut self, object: &ObjectId);

    /// Called when a `wp_linux_drm_syncobj_timeline_v1` is destroyed, by its one request or as its
    /// client left.
    fn syncobj_timeline_destroyed(&mut self, object: &ObjectId);
}
