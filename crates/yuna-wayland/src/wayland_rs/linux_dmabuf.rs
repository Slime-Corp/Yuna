//! The adaptor of `linux-dmabuf-v1`.

use wayland_protocols::wp::linux_dmabuf::zv1::server::{
    zwp_linux_buffer_params_v1::{self, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_feedback_v1::{self, TrancheFlags, ZwpLinuxDmabufFeedbackV1},
    zwp_linux_dmabuf_v1::{self, ZwpLinuxDmabufV1},
};
use wayland_server::backend::ClientId as BackendClientId;
use wayland_server::protocol::wl_buffer::WlBuffer;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Adaptor, Display, Global, handle_of};
use crate::linux_dmabuf::{
    DmabufRequest, Feedback, FeedbackInterface, FormatEvent, Image, LinuxDmabufDispatch,
    ParamsInterface, ParamsRequest, VERSION,
};
use crate::{NewObject, ObjectId};

/// The version of the `wl_buffer`s that Yuna makes, the one there is.
const BUFFER_VERSION: u32 = 1;

/// The bytes of a format in a feedback's table.
const TABLE_ENTRY: u32 = 16;

impl Display {
    /// Sends a format to `object`, a `zwp_linux_dmabuf_v1`; ignored if the object is already gone.
    pub fn send_dmabuf_format(&self, object: &ObjectId, event: FormatEvent) {
        let Some(dmabuf) = self.resource::<ZwpLinuxDmabufV1>(object) else {
            return;
        };
        match event {
            FormatEvent::Format(format) => dmabuf.format(format),
            FormatEvent::Modifier(format, modifier) => {
                dmabuf.modifier(format, (modifier >> 32) as u32, modifier as u32);
            }
        }
    }

    /// Sends `feedback` whole to `object`, a `zwp_linux_dmabuf_feedback_v1`; ignored if the object is
    /// already gone.
    pub fn send_dmabuf_feedback(&self, object: &ObjectId, feedback: &Feedback<'_>) {
        let Some(object) = self.resource::<ZwpLinuxDmabufFeedbackV1>(object) else {
            return;
        };
        let device = feedback.device.to_ne_bytes();
        if feedback.names_main_device {
            object.main_device(device.to_vec());
        }
        object.format_table(feedback.table, u32::from(feedback.formats) * TABLE_ENTRY);
        object.tranche_target_device(device.to_vec());
        object.tranche_flags(TrancheFlags::from_bits_truncate(feedback.flags));
        let indices = (0..feedback.formats).flat_map(u16::to_ne_bytes);
        object.tranche_formats(indices.collect());
        object.tranche_done();
        object.done();
    }

    /// Makes a `wl_buffer` that holds `buffer`, and gives it to the client of `params`, a
    /// `zwp_linux_buffer_params_v1`; ignored if either is already gone.
    pub fn send_dmabuf_created<D>(&self, params: &ObjectId, buffer: D::Buffer)
    where
        D: LinuxDmabufDispatch + Dispatch<WlBuffer, D::Buffer> + 'static,
    {
        let Some(params) = self.resource::<ZwpLinuxBufferParamsV1>(params) else {
            return;
        };
        let Some(client) = params.client() else {
            return;
        };
        let made =
            client.create_resource::<WlBuffer, D::Buffer, D>(&self.handle, BUFFER_VERSION, buffer);
        if let Ok(made) = made {
            params.created(&made);
        }
    }

    /// Tells the client of `params`, a `zwp_linux_buffer_params_v1`, that its buffer is refused; ignored
    /// if the object is already gone.
    pub fn send_dmabuf_failed(&self, params: &ObjectId) {
        if let Some(params) = self.resource::<ZwpLinuxBufferParamsV1>(params) {
            params.failed();
        }
    }
}

/// Creates the `zwp_linux_dmabuf_v1` global on `display`, shown to every client.
pub fn create_linux_dmabuf_global<D>(display: &DisplayHandle)
where
    D: GlobalDispatch<ZwpLinuxDmabufV1, Global> + 'static,
{
    display.create_global::<D, ZwpLinuxDmabufV1, _>(VERSION, Global::for_all());
}

impl<D> GlobalDispatch<ZwpLinuxDmabufV1, Global, D> for Adaptor
where
    D: LinuxDmabufDispatch + Dispatch<ZwpLinuxDmabufV1, ()> + 'static,
{
    fn bind(
        state: &mut D,
        _display: &DisplayHandle,
        client: &Client,
        resource: New<ZwpLinuxDmabufV1>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        let object = data_init.init(resource, ());
        state.linux_dmabuf_bound(&handle_of(client, &object));
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<ZwpLinuxDmabufV1, (), D> for Adaptor
where
    D: LinuxDmabufDispatch
        + Dispatch<ZwpLinuxBufferParamsV1, ()>
        + Dispatch<ZwpLinuxDmabufFeedbackV1, ()>
        + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ZwpLinuxDmabufV1,
        request: zwp_linux_dmabuf_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        use zwp_linux_dmabuf_v1::Request;
        let request = match request {
            Request::Destroy => DmabufRequest::Destroy,
            Request::CreateParams { params_id } => {
                let new = data_init.init(params_id, ());
                DmabufRequest::CreateParams {
                    id: NewObject::<ParamsInterface>::new(handle_of(client, &new)),
                }
            }
            Request::GetDefaultFeedback { id } => {
                let new = data_init.init(id, ());
                DmabufRequest::GetDefaultFeedback {
                    id: NewObject::<FeedbackInterface>::new(handle_of(client, &new)),
                }
            }
            Request::GetSurfaceFeedback { id, surface } => {
                let new = data_init.init(id, ());
                DmabufRequest::GetSurfaceFeedback {
                    id: NewObject::<FeedbackInterface>::new(handle_of(client, &new)),
                    surface: ObjectId::from_raw(surface.id()),
                }
            }
            _ => return,
        };
        state.linux_dmabuf_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<ZwpLinuxBufferParamsV1, (), D> for Adaptor
where
    D: LinuxDmabufDispatch + Dispatch<WlBuffer, D::Buffer> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ZwpLinuxBufferParamsV1,
        request: zwp_linux_buffer_params_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        use zwp_linux_buffer_params_v1::Request;
        let handle = handle_of(client, resource);
        let request = match request {
            Request::Destroy => ParamsRequest::Destroy,
            Request::Add {
                fd,
                plane_idx,
                offset,
                stride,
                modifier_hi,
                modifier_lo,
            } => ParamsRequest::Add {
                file: fd,
                index: plane_idx,
                offset,
                stride,
                modifier: u64::from(modifier_hi) << 32 | u64::from(modifier_lo),
            },
            Request::SetSamplingDevice { device } => ParamsRequest::SetSamplingDevice(device),
            Request::Create {
                width,
                height,
                format,
                flags,
            } => ParamsRequest::Create(Image {
                width,
                height,
                format,
                flags: u32::from(flags),
            }),
            Request::CreateImmed {
                buffer_id,
                width,
                height,
                format,
                flags,
            } => {
                let image = Image {
                    width,
                    height,
                    format,
                    flags: u32::from(flags),
                };
                // Without a buffer, the client was ended by an error: the library then lets the new
                // object go, where it would panic for a client that lives.
                if let Some(buffer) = state.dmabuf_created_at_once(&handle, image) {
                    data_init.init(buffer_id, buffer);
                }
                return;
            }
            _ => return,
        };
        state.dmabuf_params_request(&handle, request);
    }

    fn destroyed(
        state: &mut D,
        _client: BackendClientId,
        resource: &ZwpLinuxBufferParamsV1,
        _data: &(),
    ) {
        state.dmabuf_params_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

impl<D> Dispatch<ZwpLinuxDmabufFeedbackV1, (), D> for Adaptor
where
    D: LinuxDmabufDispatch + 'static,
{
    fn request(
        _state: &mut D,
        _client: &Client,
        _resource: &ZwpLinuxDmabufFeedbackV1,
        _request: zwp_linux_dmabuf_feedback_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        // Its destruction alone: it was told all it is told as it was made.
    }
}

/// Wires `linux-dmabuf`'s interfaces on `$state` through [`Adaptor`], so that `$state` only implements
/// [`LinuxDmabufDispatch`], and `Dispatch` for the `wl_buffer`s that hold its
/// [`LinuxDmabufDispatch::Buffer`].
#[macro_export]
macro_rules! delegate_linux_dmabuf {
    ($state:ty) => {
        $crate::__delegate!($state, global ZwpLinuxDmabufV1, $crate::Global);
        $crate::__delegate!($state, object ZwpLinuxDmabufV1);
        $crate::__delegate!($state, object ZwpLinuxBufferParamsV1);
        $crate::__delegate!($state, object ZwpLinuxDmabufFeedbackV1);
    };
}
