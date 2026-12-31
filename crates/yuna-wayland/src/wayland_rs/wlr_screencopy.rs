//! The adaptor of `wlr-screencopy-unstable-v1`.

use wayland_protocols_wlr::screencopy::v1::server::{
    zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::{self, ZwlrScreencopyManagerV1},
};
use wayland_server::backend::ClientId as BackendClientId;
use wayland_server::protocol::wl_shm::Format;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Adaptor, Display, Global, handle_of};
use crate::wlr_screencopy::{
    FrameEvent, FrameInterface, FrameRequest, ManagerRequest, ObjectKind, Region, VERSION,
    WlrScreencopyDispatch,
};
use crate::{NewObject, ObjectId};

impl Display {
    /// Sends `event` to `object`, a `zwlr_screencopy_frame_v1`; ignored if the object is already gone.
    pub fn send_screencopy_frame_event(&self, object: &ObjectId, event: FrameEvent) {
        let Some(frame) = self.resource::<ZwlrScreencopyFrameV1>(object) else {
            return;
        };
        match event {
            FrameEvent::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                if let Ok(format) = Format::try_from(format) {
                    frame.buffer(format, width, height, stride);
                }
            }
            FrameEvent::LinuxDmabuf {
                format,
                width,
                height,
            } => frame.linux_dmabuf(format, width, height),
            FrameEvent::BufferDone => frame.buffer_done(),
            FrameEvent::Ready {
                damage,
                presented_at: at,
            } => {
                frame.flags(zwlr_screencopy_frame_v1::Flags::empty());
                for rect in damage {
                    frame.damage(rect.x, rect.y, rect.width, rect.height);
                }
                let seconds = at.as_secs();
                frame.ready((seconds >> 32) as u32, seconds as u32, at.subsec_nanos());
            }
            FrameEvent::Failed => frame.failed(),
        }
    }
}

/// Creates the `zwlr_screencopy_manager_v1` global on `display`, shown only to clients for which
/// `can_view` returns `true`.
pub fn create_wlr_screencopy_global<D>(
    display: &DisplayHandle,
    can_view: impl Fn(&Client) -> bool + Send + Sync + 'static,
) where
    D: GlobalDispatch<ZwlrScreencopyManagerV1, Global> + 'static,
{
    let global = Global::shown_where(can_view);
    display.create_global::<D, ZwlrScreencopyManagerV1, _>(VERSION, global);
}

impl<D> GlobalDispatch<ZwlrScreencopyManagerV1, Global, D> for Adaptor
where
    D: WlrScreencopyDispatch + Dispatch<ZwlrScreencopyManagerV1, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrScreencopyManagerV1>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<ZwlrScreencopyManagerV1, (), D> for Adaptor
where
    D: WlrScreencopyDispatch + Dispatch<ZwlrScreencopyFrameV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ZwlrScreencopyManagerV1,
        request: zwlr_screencopy_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        use zwlr_screencopy_manager_v1::Request;
        let (frame, output, region, overlay_cursor) = match request {
            Request::CaptureOutput {
                frame,
                overlay_cursor,
                output,
            } => (frame, output, None, overlay_cursor),
            Request::CaptureOutputRegion {
                frame,
                overlay_cursor,
                output,
                x,
                y,
                width,
                height,
            } => {
                let region = Region {
                    x,
                    y,
                    width,
                    height,
                };
                (frame, output, Some(region), overlay_cursor)
            }
            Request::Destroy => {
                let manager = handle_of(client, resource);
                return state.screencopy_manager_request(&manager, ManagerRequest::Destroy);
            }
            _ => return,
        };
        let new = data_init.init(frame, ());
        let request = ManagerRequest::CaptureOutput {
            id: NewObject::<FrameInterface>::new(handle_of(client, &new)),
            output: ObjectId::from_raw(output.id()),
            region,
            with_cursors: overlay_cursor != 0,
        };
        state.screencopy_manager_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: BackendClientId,
        resource: &ZwlrScreencopyManagerV1,
        _data: &(),
    ) {
        state.screencopy_object_destroyed(ObjectKind::Manager, &ObjectId::from_raw(resource.id()));
    }
}

impl<D> Dispatch<ZwlrScreencopyFrameV1, (), D> for Adaptor
where
    D: WlrScreencopyDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ZwlrScreencopyFrameV1,
        request: zwlr_screencopy_frame_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        use zwlr_screencopy_frame_v1::Request;
        let (buffer, with_damage) = match request {
            Request::Copy { buffer } => (buffer, false),
            Request::CopyWithDamage { buffer } => (buffer, true),
            Request::Destroy => {
                let frame = handle_of(client, resource);
                return state.screencopy_frame_request(&frame, FrameRequest::Destroy);
            }
            _ => return,
        };
        let request = FrameRequest::Copy {
            buffer: ObjectId::from_raw(buffer.id()),
            with_damage,
        };
        state.screencopy_frame_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: BackendClientId,
        resource: &ZwlrScreencopyFrameV1,
        _data: &(),
    ) {
        state.screencopy_object_destroyed(ObjectKind::Frame, &ObjectId::from_raw(resource.id()));
    }
}

/// Wires wlr-screencopy's two interfaces on `$state` through [`Adaptor`], so that `$state` only
/// implements [`WlrScreencopyDispatch`].
#[macro_export]
macro_rules! delegate_wlr_screencopy {
    ($state:ty) => {
        $crate::__delegate!($state, global ZwlrScreencopyManagerV1, $crate::Global);
        $crate::__delegate!($state, object ZwlrScreencopyManagerV1);
        $crate::__delegate!($state, object ZwlrScreencopyFrameV1);
    };
}
