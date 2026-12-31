//! The adaptor of `wp_linux_drm_syncobj_v1`.

use wayland_protocols::wp::linux_drm_syncobj::v1::server::{
    wp_linux_drm_syncobj_manager_v1::{self, WpLinuxDrmSyncobjManagerV1},
    wp_linux_drm_syncobj_surface_v1::{self, WpLinuxDrmSyncobjSurfaceV1},
    wp_linux_drm_syncobj_timeline_v1::{self, WpLinuxDrmSyncobjTimelineV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Adaptor, Global, handle_of};
use crate::drm_syncobj::{
    DrmSyncobjDispatch, ManagerRequest, PointKind, SyncobjSurfaceInterface, SyncobjSurfaceRequest,
    TimelineInterface, VERSION,
};
use crate::{NewObject, ObjectId};

/// Creates the `wp_linux_drm_syncobj_manager_v1` global on `display`, shown to every client.
pub fn create_drm_syncobj_global<D>(display: &DisplayHandle)
where
    D: GlobalDispatch<WpLinuxDrmSyncobjManagerV1, Global> + 'static,
{
    display.create_global::<D, WpLinuxDrmSyncobjManagerV1, _>(VERSION, Global::for_all());
}

impl<D> GlobalDispatch<WpLinuxDrmSyncobjManagerV1, Global, D> for Adaptor
where
    D: DrmSyncobjDispatch + Dispatch<WpLinuxDrmSyncobjManagerV1, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<WpLinuxDrmSyncobjManagerV1>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<WpLinuxDrmSyncobjManagerV1, (), D> for Adaptor
where
    D: DrmSyncobjDispatch
        + Dispatch<WpLinuxDrmSyncobjSurfaceV1, ()>
        + Dispatch<WpLinuxDrmSyncobjTimelineV1, ()>
        + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WpLinuxDrmSyncobjManagerV1,
        request: wp_linux_drm_syncobj_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        use wp_linux_drm_syncobj_manager_v1::Request;
        let request = match request {
            Request::Destroy => ManagerRequest::Destroy,
            Request::GetSurface { id, surface } => {
                let new = data_init.init(id, ());
                ManagerRequest::GetSurface {
                    id: NewObject::<SyncobjSurfaceInterface>::new(handle_of(client, &new)),
                    surface: ObjectId::from_raw(surface.id()),
                }
            }
            Request::ImportTimeline { id, fd } => {
                let new = data_init.init(id, ());
                ManagerRequest::ImportTimeline {
                    id: NewObject::<TimelineInterface>::new(handle_of(client, &new)),
                    file: fd,
                }
            }
            _ => return,
        };
        state.syncobj_manager_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<WpLinuxDrmSyncobjSurfaceV1, (), D> for Adaptor
where
    D: DrmSyncobjDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WpLinuxDrmSyncobjSurfaceV1,
        request: wp_linux_drm_syncobj_surface_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        use wp_linux_drm_syncobj_surface_v1::Request;
        let (kind, timeline, high, low) = match request {
            Request::SetAcquirePoint {
                timeline,
                point_hi,
                point_lo,
            } => (PointKind::Acquire, timeline, point_hi, point_lo),
            Request::SetReleasePoint {
                timeline,
                point_hi,
                point_lo,
            } => (PointKind::Release, timeline, point_hi, point_lo),
            Request::Destroy => {
                let request = SyncobjSurfaceRequest::Destroy;
                return state.syncobj_surface_request(&handle_of(client, resource), request);
            }
            _ => return,
        };
        let request = SyncobjSurfaceRequest::SetPoint {
            kind,
            timeline: ObjectId::from_raw(timeline.id()),
            point: u64::from(high) << 32 | u64::from(low),
        };
        state.syncobj_surface_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: wayland_server::backend::ClientId,
        resource: &WpLinuxDrmSyncobjSurfaceV1,
        _data: &(),
    ) {
        state.syncobj_surface_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

impl<D> Dispatch<WpLinuxDrmSyncobjTimelineV1, (), D> for Adaptor
where
    D: DrmSyncobjDispatch + 'static,
{
    fn request(
        _state: &mut D,
        _client: &Client,
        _resource: &WpLinuxDrmSyncobjTimelineV1,
        _request: wp_linux_drm_syncobj_timeline_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        // Its one request destroys it.
    }

    fn destroyed(
        state: &mut D,
        _client: wayland_server::backend::ClientId,
        resource: &WpLinuxDrmSyncobjTimelineV1,
        _data: &(),
    ) {
        state.syncobj_timeline_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

/// Wires the three interfaces of `wp_linux_drm_syncobj_v1` on `$state` through [`Adaptor`], so that
/// `$state` only implements [`DrmSyncobjDispatch`].
#[macro_export]
macro_rules! delegate_drm_syncobj {
    ($state:ty) => {
        $crate::__delegate!($state, global WpLinuxDrmSyncobjManagerV1, $crate::Global);
        $crate::__delegate!($state, object WpLinuxDrmSyncobjManagerV1);
        $crate::__delegate!($state, object WpLinuxDrmSyncobjSurfaceV1);
        $crate::__delegate!($state, object WpLinuxDrmSyncobjTimelineV1);
    };
}
