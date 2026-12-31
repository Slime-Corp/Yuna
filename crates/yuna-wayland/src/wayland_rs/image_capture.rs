//! The adaptor of `ext-image-copy-capture-v1` and of the outputs' half of
//! `ext-image-capture-source-v1`.

use wayland_protocols::ext::image_capture_source::v1::server::{
    ext_image_capture_source_v1::{self, ExtImageCaptureSourceV1},
    ext_output_image_capture_source_manager_v1::{self, ExtOutputImageCaptureSourceManagerV1},
};
use wayland_protocols::ext::image_copy_capture::v1::server::{
    ext_image_copy_capture_cursor_session_v1::{self, ExtImageCopyCaptureCursorSessionV1},
    ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
    ext_image_copy_capture_manager_v1::{self, ExtImageCopyCaptureManagerV1},
    ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
};
use wayland_server::backend::ClientId as BackendClientId;
use wayland_server::protocol::wl_output::Transform;
use wayland_server::protocol::wl_shm::Format;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Adaptor, Display, Global, handle_of};
use crate::image_capture::{
    CursorSessionInterface, CursorSessionRequest, FailureReason, FrameEvent, FrameInterface,
    FrameRequest, ImageCaptureDispatch, ManagerRequest, ObjectKind, SessionEvent, SessionInterface,
    SessionRequest, SourceInterface, SourceManagerRequest, VERSION,
};
use crate::{NewObject, ObjectId};

impl Display {
    /// Sends `event` to `object`, an `ext_image_copy_capture_session_v1`; ignored if the object is
    /// already gone.
    pub fn send_capture_session_event(&self, object: &ObjectId, event: SessionEvent) {
        let Some(session) = self.resource::<ExtImageCopyCaptureSessionV1>(object) else {
            return;
        };
        match event {
            SessionEvent::BufferSize { width, height } => session.buffer_size(width, height),
            SessionEvent::ShmFormat(format) => {
                if let Ok(format) = Format::try_from(format) {
                    session.shm_format(format);
                }
            }
            SessionEvent::Done => session.done(),
            SessionEvent::Stopped => session.stopped(),
        }
    }

    /// Sends `event` to `object`, an `ext_image_copy_capture_frame_v1`; ignored if the object is
    /// already gone.
    pub fn send_capture_frame_event(&self, object: &ObjectId, event: FrameEvent) {
        let Some(frame) = self.resource::<ExtImageCopyCaptureFrameV1>(object) else {
            return;
        };
        match event {
            FrameEvent::Ready {
                damage,
                presented_at: at,
            } => {
                frame.transform(Transform::Normal);
                for rect in damage {
                    let [x, y, width, height] =
                        [rect.x, rect.y, rect.width, rect.height].map(u32::cast_signed);
                    frame.damage(x, y, width, height);
                }
                let seconds = at.as_secs();
                frame.presentation_time((seconds >> 32) as u32, seconds as u32, at.subsec_nanos());
                frame.ready();
            }
            FrameEvent::Failed(reason) => frame.failed(match reason {
                FailureReason::Unknown => ext_image_copy_capture_frame_v1::FailureReason::Unknown,
                FailureReason::BufferConstraints => {
                    ext_image_copy_capture_frame_v1::FailureReason::BufferConstraints
                }
                FailureReason::Stopped => ext_image_copy_capture_frame_v1::FailureReason::Stopped,
            }),
        }
    }
}

/// Creates the `ext_output_image_capture_source_manager_v1` and `ext_image_copy_capture_manager_v1`
/// globals on `display`, shown only to clients for which `can_view` returns `true`.
pub fn create_image_capture_globals<D>(
    display: &DisplayHandle,
    can_view: impl Fn(&Client) -> bool + Clone + Send + Sync + 'static,
) where
    D: GlobalDispatch<ExtOutputImageCaptureSourceManagerV1, Global>
        + GlobalDispatch<ExtImageCopyCaptureManagerV1, Global>
        + 'static,
{
    let global = Global::shown_where(can_view.clone());
    display.create_global::<D, ExtOutputImageCaptureSourceManagerV1, _>(VERSION, global);
    let global = Global::shown_where(can_view);
    display.create_global::<D, ExtImageCopyCaptureManagerV1, _>(VERSION, global);
}

impl<D> GlobalDispatch<ExtOutputImageCaptureSourceManagerV1, Global, D> for Adaptor
where
    D: ImageCaptureDispatch + Dispatch<ExtOutputImageCaptureSourceManagerV1, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ExtOutputImageCaptureSourceManagerV1>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<ExtOutputImageCaptureSourceManagerV1, (), D> for Adaptor
where
    D: ImageCaptureDispatch + Dispatch<ExtImageCaptureSourceV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ExtOutputImageCaptureSourceManagerV1,
        request: ext_output_image_capture_source_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        use ext_output_image_capture_source_manager_v1::Request;
        let request = match request {
            Request::Destroy => SourceManagerRequest::Destroy,
            Request::CreateSource { source, output } => {
                let new = data_init.init(source, ());
                SourceManagerRequest::CreateSource {
                    id: NewObject::<SourceInterface>::new(handle_of(client, &new)),
                    output: ObjectId::from_raw(output.id()),
                }
            }
            _ => return,
        };
        state.capture_source_manager_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<ExtImageCaptureSourceV1, (), D> for Adaptor
where
    D: ImageCaptureDispatch + 'static,
{
    fn request(
        _state: &mut D,
        _client: &Client,
        _resource: &ExtImageCaptureSourceV1,
        _request: ext_image_capture_source_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        // Its destruction alone, told by `destroyed`.
    }

    fn destroyed(
        state: &mut D,
        _client: BackendClientId,
        resource: &ExtImageCaptureSourceV1,
        _data: &(),
    ) {
        state.capture_object_destroyed(ObjectKind::Source, &ObjectId::from_raw(resource.id()));
    }
}

impl<D> GlobalDispatch<ExtImageCopyCaptureManagerV1, Global, D> for Adaptor
where
    D: ImageCaptureDispatch + Dispatch<ExtImageCopyCaptureManagerV1, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ExtImageCopyCaptureManagerV1>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<ExtImageCopyCaptureManagerV1, (), D> for Adaptor
where
    D: ImageCaptureDispatch
        + Dispatch<ExtImageCopyCaptureSessionV1, ()>
        + Dispatch<ExtImageCopyCaptureCursorSessionV1, ()>
        + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ExtImageCopyCaptureManagerV1,
        request: ext_image_copy_capture_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        use ext_image_copy_capture_manager_v1::Request;
        let request = match request {
            Request::Destroy => ManagerRequest::Destroy,
            Request::CreateSession {
                session,
                source,
                options,
            } => {
                let new = data_init.init(session, ());
                ManagerRequest::CreateSession {
                    id: NewObject::<SessionInterface>::new(handle_of(client, &new)),
                    source: ObjectId::from_raw(source.id()),
                    options: u32::from(options),
                }
            }
            Request::CreatePointerCursorSession { session, .. } => {
                let new = data_init.init(session, ());
                ManagerRequest::CreatePointerCursorSession {
                    id: NewObject::<CursorSessionInterface>::new(handle_of(client, &new)),
                }
            }
            _ => return,
        };
        state.capture_manager_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<ExtImageCopyCaptureCursorSessionV1, (), D> for Adaptor
where
    D: ImageCaptureDispatch + Dispatch<ExtImageCopyCaptureSessionV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ExtImageCopyCaptureCursorSessionV1,
        request: ext_image_copy_capture_cursor_session_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        use ext_image_copy_capture_cursor_session_v1::Request;
        let request = match request {
            Request::Destroy => CursorSessionRequest::Destroy,
            Request::GetCaptureSession { session } => {
                let new = data_init.init(session, ());
                CursorSessionRequest::GetCaptureSession {
                    id: NewObject::<SessionInterface>::new(handle_of(client, &new)),
                }
            }
            _ => return,
        };
        state.cursor_session_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: BackendClientId,
        resource: &ExtImageCopyCaptureCursorSessionV1,
        _data: &(),
    ) {
        let object = ObjectId::from_raw(resource.id());
        state.capture_object_destroyed(ObjectKind::CursorSession, &object);
    }
}

impl<D> Dispatch<ExtImageCopyCaptureSessionV1, (), D> for Adaptor
where
    D: ImageCaptureDispatch + Dispatch<ExtImageCopyCaptureFrameV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ExtImageCopyCaptureSessionV1,
        request: ext_image_copy_capture_session_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        use ext_image_copy_capture_session_v1::Request;
        let request = match request {
            Request::Destroy => SessionRequest::Destroy,
            Request::CreateFrame { frame } => {
                let new = data_init.init(frame, ());
                SessionRequest::CreateFrame {
                    id: NewObject::<FrameInterface>::new(handle_of(client, &new)),
                }
            }
            _ => return,
        };
        state.capture_session_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: BackendClientId,
        resource: &ExtImageCopyCaptureSessionV1,
        _data: &(),
    ) {
        state.capture_object_destroyed(ObjectKind::Session, &ObjectId::from_raw(resource.id()));
    }
}

impl<D> Dispatch<ExtImageCopyCaptureFrameV1, (), D> for Adaptor
where
    D: ImageCaptureDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ExtImageCopyCaptureFrameV1,
        request: ext_image_copy_capture_frame_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        use ext_image_copy_capture_frame_v1::Request;
        let request = match request {
            Request::Destroy => FrameRequest::Destroy,
            Request::AttachBuffer { buffer } => FrameRequest::AttachBuffer {
                buffer: ObjectId::from_raw(buffer.id()),
            },
            Request::DamageBuffer {
                x,
                y,
                width,
                height,
            } => FrameRequest::DamageBuffer {
                x,
                y,
                width,
                height,
            },
            Request::Capture => FrameRequest::Capture,
            _ => return,
        };
        state.capture_frame_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: BackendClientId,
        resource: &ExtImageCopyCaptureFrameV1,
        _data: &(),
    ) {
        state.capture_object_destroyed(ObjectKind::Frame, &ObjectId::from_raw(resource.id()));
    }
}

/// Wires the images' captures' six interfaces on `$state` through [`Adaptor`], so that `$state`
/// only implements [`ImageCaptureDispatch`].
#[macro_export]
macro_rules! delegate_image_capture {
    ($state:ty) => {
        $crate::__delegate!($state, global ExtOutputImageCaptureSourceManagerV1, $crate::Global);
        $crate::__delegate!($state, object ExtOutputImageCaptureSourceManagerV1);
        $crate::__delegate!($state, object ExtImageCaptureSourceV1);
        $crate::__delegate!($state, global ExtImageCopyCaptureManagerV1, $crate::Global);
        $crate::__delegate!($state, object ExtImageCopyCaptureManagerV1);
        $crate::__delegate!($state, object ExtImageCopyCaptureCursorSessionV1);
        $crate::__delegate!($state, object ExtImageCopyCaptureSessionV1);
        $crate::__delegate!($state, object ExtImageCopyCaptureFrameV1);
    };
}
