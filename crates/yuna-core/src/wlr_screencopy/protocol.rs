//! `wlr-screencopy-unstable-v1`, a protocol module in Yuna's own shape
//! ([the rules](../../../../docs/rules/protocol-modules.md)): the managers and their frames, until
//! what a frame asks is a capture of the core's.

use rustc_hash::FxHashMap;
use yuna_types::{OutputId, PixelRect};
use yuna_wayland::wlr_screencopy::{
    FrameError, FrameEvent, FrameRequest, ManagerRequest, ObjectKind, Region,
};
use yuna_wayland::{ClientId, ObjectHandle, ObjectId, ProtocolError};

use crate::screencopy::XRGB8888;

/// The one format of the dmabufs frames are copied into, the outputs' own: DRM's code of `XRGB8888`.
pub(crate) const DMABUF_FORMAT: u32 = u32::from_le_bytes(*b"XR24");

/// Read-only view of what the frames need of the core.
pub(crate) trait WlrScreencopyView {
    /// A client's buffer that the core may write a frame into.
    type Buffer;

    /// What a frame of `output`, a `wl_output`, reads of it, a region in logical units or all of it;
    /// none for an output that is gone, or a region that holds no whole pixel of it.
    fn frame_source(
        &self,
        output: &ObjectId,
        region: Option<Region>,
    ) -> Option<(OutputId, PixelRect)>;

    /// Whether frames are copied into dmabufs.
    fn copies_into_dmabufs(&self) -> bool;

    /// `buffer`, for a frame of `part`'s size; none for one the protocol does not allow.
    fn frame_buffer(&self, buffer: &ObjectId, part: PixelRect) -> Option<Self::Buffer>;

    /// Whether `client` may hold one more capture, of either protocol.
    fn has_room(&self, client: &ClientId) -> bool;
}

/// What the core must do for a request handled.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum WlrScreencopyChange<B> {
    /// End the client with this error.
    Refused(ProtocolError),
    /// Tell a new frame what its buffer is to be, or that it failed.
    Began(ObjectId, [Option<FrameEvent>; 3]),
    /// Capture an output, into this buffer.
    Copy(CopyAsked, B),
    /// Tell a frame that it failed.
    Failed(ObjectId),
    /// Forget what `frame` asked, which is gone, and what `manager` last copied, of which nothing is
    /// left.
    Gone {
        frame: Option<ObjectId>,
        manager: Option<ObjectId>,
    },
}

/// A copy that a frame asks.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CopyAsked {
    pub frame: ObjectId,
    pub client: ClientId,
    pub region: CopiedRegion,
    /// The buffer's object, which its client may destroy meanwhile.
    pub buffer: ObjectId,
    pub with_damage: bool,
}

/// What a manager's frames show: those of one region have one history of what was copied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CopiedRegion {
    pub manager: ObjectId,
    pub output: OutputId,
    /// The physical pixels of it shown.
    pub part: PixelRect,
    /// Whether it asks what shows at the pointer.
    pub with_pointer: bool,
}

/// What is left of a manager.
#[derive(Debug, Default)]
struct Manager {
    is_gone: bool,
    /// Its frames alive.
    frames: usize,
}

#[derive(Debug)]
struct Frame {
    manager: ObjectId,
    /// What it reads; nothing when it failed as it was made.
    source: Option<(OutputId, PixelRect)>,
    with_pointer: bool,
    used: bool,
}

/// Every client's managers that have frames, and their frames, by object. Bounded by the objects
/// alive.
#[derive(Debug, Default)]
pub(crate) struct WlrScreencopy {
    /// Each manager that made a frame, for as long as it or one of its frames lives.
    managers: FxHashMap<ObjectId, Manager>,
    frames: FxHashMap<ObjectId, Frame>,
}

impl WlrScreencopy {
    pub(crate) fn handle_manager_request<V: WlrScreencopyView>(
        &mut self,
        view: &V,
        manager: &ObjectHandle,
        request: ManagerRequest,
    ) -> Option<WlrScreencopyChange<V::Buffer>> {
        let (id, output, region, with_pointer) = match request {
            // Its frames stay.
            ManagerRequest::Destroy => return None,
            ManagerRequest::CaptureOutput {
                id,
                output,
                region,
                with_cursors,
            } => (id, output, region, with_cursors),
        };
        let source = view.frame_source(&output, region);
        let kept = self.managers.entry(manager.id().clone()).or_default();
        kept.frames += 1;
        let frame = Frame {
            manager: manager.id().clone(),
            source,
            with_pointer,
            used: false,
        };
        self.frames.insert(id.id().clone(), frame);
        let told = match source {
            None => [Some(FrameEvent::Failed), None, None],
            Some((_, PixelRect { width, height, .. })) => {
                let tells_dmabufs = id.version() >= 3;
                let dmabuf = FrameEvent::LinuxDmabuf {
                    format: DMABUF_FORMAT,
                    width,
                    height,
                };
                let takes_dmabufs = tells_dmabufs && view.copies_into_dmabufs();
                [
                    Some(FrameEvent::Buffer {
                        format: XRGB8888,
                        width,
                        height,
                        stride: width * 4,
                    }),
                    takes_dmabufs.then_some(dmabuf),
                    tells_dmabufs.then_some(FrameEvent::BufferDone),
                ]
            }
        };
        Some(WlrScreencopyChange::Began(id.id().clone(), told))
    }

    pub(crate) fn handle_frame_request<V: WlrScreencopyView>(
        &mut self,
        view: &V,
        object: &ObjectHandle,
        request: FrameRequest,
    ) -> Option<WlrScreencopyChange<V::Buffer>> {
        let FrameRequest::Copy {
            buffer: into,
            with_damage,
        } = request
        else {
            return None;
        };
        let refuse = |error: FrameError, why| {
            let error = error.on(object.id().clone(), why);
            Some(WlrScreencopyChange::Refused(error))
        };
        let frame = self.frames.get_mut(object.id())?;
        if std::mem::replace(&mut frame.used, true) {
            return refuse(FrameError::AlreadyUsed, "the frame was copied already");
        }
        let Some((output, part)) = frame.source else {
            return Some(WlrScreencopyChange::Failed(object.id().clone()));
        };
        let Some(buffer) = view.frame_buffer(&into, part) else {
            let why = "the buffer must have the size and a format that the frame was told";
            return refuse(FrameError::InvalidBuffer, why);
        };
        if !view.has_room(object.client()) {
            return Some(WlrScreencopyChange::Failed(object.id().clone()));
        }
        let asked = CopyAsked {
            frame: object.id().clone(),
            client: object.client().clone(),
            region: CopiedRegion {
                manager: frame.manager.clone(),
                output,
                part,
                with_pointer: frame.with_pointer,
            },
            buffer: into,
            with_damage,
        };
        Some(WlrScreencopyChange::Copy(asked, buffer))
    }

    /// An object is gone, by request or as its client left.
    pub(crate) fn object_destroyed<B>(
        &mut self,
        kind: ObjectKind,
        object: &ObjectId,
    ) -> Option<WlrScreencopyChange<B>> {
        let (frame, manager) = match kind {
            ObjectKind::Manager => {
                self.managers.get_mut(object)?.is_gone = true;
                (None, object.clone())
            }
            ObjectKind::Frame => {
                let frame = self.frames.remove(object)?;
                self.managers.get_mut(&frame.manager)?.frames -= 1;
                (frame.used.then(|| object.clone()), frame.manager)
            }
        };
        let left = &self.managers[&manager];
        let is_over = left.is_gone && left.frames == 0;
        if is_over {
            self.managers.remove(&manager);
        }
        (is_over || frame.is_some()).then_some(WlrScreencopyChange::Gone {
            frame,
            manager: is_over.then_some(manager),
        })
    }

    /// How many managers and frames it keeps a record of.
    pub(crate) fn records(&self) -> usize {
        self.managers.len() + self.frames.len()
    }
}

#[cfg(test)]
mod tests;
