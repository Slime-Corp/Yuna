//! The adaptor of `wl_output` and `xdg-output`.

use wayland_protocols::xdg::xdg_output::zv1::server::{
    zxdg_output_manager_v1::{self, ZxdgOutputManagerV1},
    zxdg_output_v1::{self, ZxdgOutputV1},
};
use wayland_server::backend::GlobalId;
use wayland_server::protocol::wl_output::{self, Subpixel, Transform, WlOutput};
use wayland_server::protocol::wl_surface::WlSurface;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Adaptor, Display, Global, handle_of};
use crate::output::{
    OUTPUT_VERSION, OutputDispatch, OutputEvent, OutputGlobal, XDG_OUTPUT_VERSION, XdgOutputEvent,
    XdgOutputInterface, XdgOutputManagerRequest,
};
use crate::{NewObject, ObjectId};

impl Display {
    /// Sends `event` to `object`, a `wl_output`; ignored if the object is already gone.
    pub fn send_output_event(&self, object: &ObjectId, event: OutputEvent) {
        let Some(output) = self.resource::<WlOutput>(object) else {
            return;
        };
        match event {
            OutputEvent::Geometry {
                position: (x, y),
                make,
                model,
            } => output.geometry(
                x,
                y,
                0,
                0,
                Subpixel::Unknown,
                make,
                model,
                Transform::Normal,
            ),
            OutputEvent::Mode {
                size: (width, height),
                refresh,
            } => {
                let flags = wl_output::Mode::Current | wl_output::Mode::Preferred;
                output.mode(flags, width, height, refresh);
            }
            OutputEvent::Scale(scale) => output.scale(scale),
            OutputEvent::Done => output.done(),
            OutputEvent::Name(name) => output.name(name),
            OutputEvent::Description(description) => output.description(description),
        }
    }

    /// Sends `event` to `object`, a `zxdg_output_v1`; ignored if the object is already gone.
    pub fn send_xdg_output_event(&self, object: &ObjectId, event: XdgOutputEvent) {
        let Some(output) = self.resource::<ZxdgOutputV1>(object) else {
            return;
        };
        match event {
            XdgOutputEvent::LogicalPosition(x, y) => output.logical_position(x, y),
            XdgOutputEvent::LogicalSize(width, height) => output.logical_size(width, height),
            XdgOutputEvent::Done => output.done(),
            XdgOutputEvent::Name(name) => output.name(name),
            XdgOutputEvent::Description(description) => output.description(description),
        }
    }

    /// Tells `surface` that it shows on `output`, a `wl_output` of its client; ignored if either is
    /// already gone.
    pub fn send_surface_enter(&self, surface: &ObjectId, output: &ObjectId) {
        if let (Some(surface), Some(output)) =
            (self.resource::<WlSurface>(surface), self.resource(output))
        {
            surface.enter(&output);
        }
    }

    /// Tells `surface` that it shows on `output` no more; ignored if either is already gone.
    pub fn send_surface_leave(&self, surface: &ObjectId, output: &ObjectId) {
        if let (Some(surface), Some(output)) =
            (self.resource::<WlSurface>(surface), self.resource(output))
        {
            surface.leave(&output);
        }
    }
}

/// Creates the `wl_output` global of the output that the core numbers `output`, shown to every
/// client.
pub fn create_output_global<D>(display: &DisplayHandle, output: u64) -> GlobalId
where
    D: GlobalDispatch<WlOutput, OutputGlobal> + 'static,
{
    display.create_global::<D, WlOutput, _>(OUTPUT_VERSION, OutputGlobal(output))
}

/// Creates the `zxdg_output_manager_v1` global on `display`, shown to every client.
pub fn create_xdg_output_global<D>(display: &DisplayHandle)
where
    D: GlobalDispatch<ZxdgOutputManagerV1, Global> + 'static,
{
    display.create_global::<D, ZxdgOutputManagerV1, _>(XDG_OUTPUT_VERSION, Global::for_all());
}

impl<D> GlobalDispatch<WlOutput, OutputGlobal, D> for Adaptor
where
    D: OutputDispatch + Dispatch<WlOutput, ()> + 'static,
{
    fn bind(
        state: &mut D,
        _display: &DisplayHandle,
        client: &Client,
        resource: New<WlOutput>,
        global: &OutputGlobal,
        data_init: &mut DataInit<'_, D>,
    ) {
        let object = data_init.init(resource, ());
        state.output_bound(global.0, &handle_of(client, &object));
    }

    fn can_view(_client: Client, _global: &OutputGlobal) -> bool {
        true
    }
}

impl<D> Dispatch<WlOutput, (), D> for Adaptor
where
    D: OutputDispatch + 'static,
{
    fn request(
        _state: &mut D,
        _client: &Client,
        _resource: &WlOutput,
        _request: wl_output::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        // `release` alone, which `destroyed` follows at once.
    }

    fn destroyed(
        state: &mut D,
        _client: wayland_server::backend::ClientId,
        resource: &WlOutput,
        _data: &(),
    ) {
        state.output_object_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

impl<D> GlobalDispatch<ZxdgOutputManagerV1, Global, D> for Adaptor
where
    D: OutputDispatch + Dispatch<ZxdgOutputManagerV1, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZxdgOutputManagerV1>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<ZxdgOutputManagerV1, (), D> for Adaptor
where
    D: OutputDispatch + Dispatch<ZxdgOutputV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ZxdgOutputManagerV1,
        request: zxdg_output_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            zxdg_output_manager_v1::Request::Destroy => XdgOutputManagerRequest::Destroy,
            zxdg_output_manager_v1::Request::GetXdgOutput { id, output } => {
                let new = data_init.init(id, ());
                XdgOutputManagerRequest::GetXdgOutput {
                    id: NewObject::<XdgOutputInterface>::new(handle_of(client, &new)),
                    output: ObjectId::from_raw(output.id()),
                }
            }
            _ => return,
        };
        state.xdg_output_manager_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<ZxdgOutputV1, (), D> for Adaptor
where
    D: OutputDispatch + 'static,
{
    fn request(
        _state: &mut D,
        _client: &Client,
        _resource: &ZxdgOutputV1,
        _request: zxdg_output_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        // `destroy` alone, which `destroyed` follows at once.
    }

    fn destroyed(
        state: &mut D,
        _client: wayland_server::backend::ClientId,
        resource: &ZxdgOutputV1,
        _data: &(),
    ) {
        state.xdg_output_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

/// Wires `wl_output` and `xdg-output`'s two interfaces on `$state` through [`Adaptor`], so that
/// `$state` only implements [`OutputDispatch`].
#[macro_export]
macro_rules! delegate_outputs {
    ($state:ty) => {
        $crate::__delegate!($state, global WlOutput, $crate::output::OutputGlobal);
        $crate::__delegate!($state, object WlOutput);
        $crate::__delegate!($state, global ZxdgOutputManagerV1, $crate::Global);
        $crate::__delegate!($state, object ZxdgOutputManagerV1);
        $crate::__delegate!($state, object ZxdgOutputV1);
    };
}
