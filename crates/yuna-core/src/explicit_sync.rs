//! `wp_linux_drm_syncobj_v1`: a client tells by itself when its buffers are drawn, and is told by itself
//! when they are given back ([the rules](../../../docs/rules/explicit-synchronisation.md)).
//!
//! The requests and each surface's points are `protocol.rs`'s, the kernel's timelines `timelines.rs`'s. A
//! commit waits for its buffer's acquire point as for a dma-buf's fence (`waits.rs`). Release points are
//! reached at the end of each round ([`State::give_back_by_points`]), once the renderer has let go of the
//! buffers they give back.

mod protocol;
mod timelines;

use std::os::fd::OwnedFd;
use std::rc::Rc;

use smithay::wayland::dmabuf::get_dmabuf;
use wayland_server::DisplayHandle;
use wayland_server::protocol::wl_buffer::WlBuffer;
use wayland_server::protocol::wl_surface::WlSurface;
use yuna_types::DeviceId;
use yuna_wayland::drm_syncobj::{
    DrmSyncobjDispatch, ManagerError, ManagerRequest, SyncobjSurfaceRequest,
};
use yuna_wayland::{ObjectHandle, ObjectId, ProtocolError};

use crate::dmabuf::Offer;
use crate::state::State;
use protocol::Attached;
pub use timelines::TimelineDevice;
use timelines::{RenderNode, Timeline};

/// A buffer's release point: reached once nobody holds it.
pub(crate) type Release = protocol::Release<Rc<Timeline>>;

/// The points of every client's buffers, and what takes their timelines.
#[derive(Default)]
pub(crate) struct ExplicitSync {
    protocol: protocol::ExplicitSync<Rc<Timeline>>,
    /// None where nothing takes them: there is no global then.
    device: Option<Rc<dyn TimelineDevice>>,
}

impl ExplicitSync {
    /// Offered on `display` where clients' dmabufs are, `dmabufs`, for a GPU whose timelines tell when
    /// they reach a point.
    pub(crate) fn new(display: &DisplayHandle, dmabufs: Offer) -> ExplicitSync {
        let mut explicit_sync = ExplicitSync::default();
        let (DeviceId::Gpu { major, minor }, 1..) = (dmabufs.device, dmabufs.formats) else {
            return explicit_sync;
        };
        match RenderNode::open(major, minor) {
            Ok(Some(node)) => explicit_sync.offer(display, Rc::new(node)),
            Ok(None) => tracing::info!(
                "the GPU's timelines tell no point: clients' buffers are waited for by their fences alone"
            ),
            Err(error) => tracing::warn!(
                %error,
                "the GPU's render node cannot be opened for clients' timelines: their buffers are \
                 waited for by their fences alone"
            ),
        }
        explicit_sync
    }

    /// Offers the protocol on `display`, `device` taking the timelines.
    pub(crate) fn offer(&mut self, display: &DisplayHandle, device: Rc<dyn TimelineDevice>) {
        if self.device.replace(device).is_none() {
            yuna_wayland::create_drm_syncobj_global::<State>(display);
        }
    }

    /// Holds the release point of the buffer that `surface` shows, if it has one.
    pub(crate) fn hold_shown(&self, surface: &ObjectId) -> Option<Rc<Release>> {
        self.protocol.hold_shown(surface)
    }

    /// See [`protocol::ExplicitSync::surface_applied`].
    pub(crate) fn surface_applied(
        &mut self,
        surface: &ObjectId,
        commit: impl FnOnce() -> yuna_surfaces::UpdateNumber,
    ) {
        self.protocol.surface_applied(surface, commit);
    }

    pub(crate) fn surface_destroyed(&mut self, surface: &ObjectId) {
        self.protocol.surface_destroyed(surface);
    }

    /// How many surfaces, objects of theirs and timelines are kept.
    pub(crate) fn records(&self) -> (usize, usize, usize) {
        self.protocol.records()
    }
}

/// What a commit asked waits for.
pub(crate) enum Awaited {
    /// The fences of its buffer, if it has a new one.
    ItsFences,
    /// Its acquire point, perhaps reached already.
    Point(OwnedFd),
    /// Nothing: its point cannot be waited for.
    Nothing,
}

impl State {
    /// The client of `surface` asks for a commit that attaches `buffer`, or takes off the one before
    /// (`removed`): what it waits for, or a protocol error.
    pub(crate) fn explicit_sync_pre_commit(
        &mut self,
        surface: &WlSurface,
        buffer: Option<&WlBuffer>,
        removed: bool,
    ) -> Result<Awaited, ProtocolError> {
        let attached = match buffer {
            Some(buffer) if get_dmabuf(buffer).is_ok() => Attached::Dmabuf,
            Some(_) => Attached::Other,
            None if removed => Attached::Removed,
            None => Attached::Nothing,
        };
        let id = ObjectId::from_raw(wayland_server::Resource::id(surface));
        let commit = || crate::waits::next_commit(surface);
        let protocol = &mut self.explicit_sync.protocol;
        let Some(acquire) = protocol.pre_commit(&id, attached, commit)? else {
            return Ok(Awaited::ItsFences);
        };
        Ok(match acquire.timeline.reached(acquire.value) {
            Ok(reached) => Awaited::Point(reached),
            Err(error) => {
                tracing::warn!(%error, "a client's acquire point cannot be waited for: taken as reached");
                Awaited::Nothing
            }
        })
    }

    /// Reaches the release points of the buffers that nothing reads any more, once the renderer has let
    /// go of what it imported of them.
    pub(crate) fn give_back_by_points(&mut self) {
        for release in self.explicit_sync.protocol.take_given_back() {
            if let Err(error) = release.timeline.reach(release.value) {
                tracing::warn!(%error, "a client's release point cannot be reached: it may wait for its buffer");
            }
        }
    }
}

impl DrmSyncobjDispatch for State {
    fn syncobj_manager_request(&mut self, object: &ObjectHandle, request: ManagerRequest) {
        let explicit_sync = &mut self.explicit_sync;
        let error = match request {
            ManagerRequest::Destroy => None,
            ManagerRequest::GetSurface { id, surface } => explicit_sync
                .protocol
                .surface_object_created(object, id.id(), surface),
            ManagerRequest::ImportTimeline { id, file } => {
                let timeline = explicit_sync
                    .device
                    .as_ref()
                    .map(|device| Timeline::import(device, file));
                match timeline {
                    Some(Ok(timeline)) => {
                        let timeline = Rc::new(timeline);
                        explicit_sync
                            .protocol
                            .timeline_created(id.id().clone(), timeline);
                        None
                    }
                    // Without a device, there is no global.
                    Some(Err(_)) | None => Some(ManagerError::InvalidTimeline.on(
                        object.id().clone(),
                        "the file is no timeline that Yuna can take",
                    )),
                }
            }
        };
        if let Some(error) = error {
            self.post(&error);
        }
    }

    fn syncobj_surface_request(&mut self, object: &ObjectHandle, request: SyncobjSurfaceRequest) {
        let protocol = &mut self.explicit_sync.protocol;
        let error = protocol.handle_surface_request(object, request);
        if let Some(error) = error {
            self.post(&error);
        }
    }

    fn syncobj_surface_destroyed(&mut self, object: &ObjectId) {
        self.explicit_sync.protocol.surface_object_destroyed(object);
    }

    fn syncobj_timeline_destroyed(&mut self, object: &ObjectId) {
        self.explicit_sync.protocol.timeline_destroyed(object);
    }
}

yuna_wayland::delegate_drm_syncobj!(State);
