//! The adaptor of `xdg-decoration-unstable-v1`.

use wayland_protocols::xdg::decoration::zv1::server::{
    zxdg_decoration_manager_v1::{self, ZxdgDecorationManagerV1},
    zxdg_toplevel_decoration_v1::{self, ZxdgToplevelDecorationV1},
};
use wayland_server::backend::ClientId as BackendClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Adaptor, Global, handle_of};
use crate::xdg_decoration::{
    DecorationDispatch, DecorationInterface, DecorationRequest, ManagerRequest, VERSION,
};
use crate::{NewObject, ObjectId};

/// Creates the `zxdg_decoration_manager_v1` global on `display`, shown to every client.
pub fn create_xdg_decoration_global<D>(display: &DisplayHandle)
where
    D: GlobalDispatch<ZxdgDecorationManagerV1, Global> + 'static,
{
    display.create_global::<D, ZxdgDecorationManagerV1, _>(VERSION, Global::for_all());
}

impl<D> GlobalDispatch<ZxdgDecorationManagerV1, Global, D> for Adaptor
where
    D: DecorationDispatch + Dispatch<ZxdgDecorationManagerV1, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZxdgDecorationManagerV1>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<ZxdgDecorationManagerV1, (), D> for Adaptor
where
    D: DecorationDispatch + Dispatch<ZxdgToplevelDecorationV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ZxdgDecorationManagerV1,
        request: zxdg_decoration_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            zxdg_decoration_manager_v1::Request::Destroy => ManagerRequest::Destroy,
            zxdg_decoration_manager_v1::Request::GetToplevelDecoration { id, toplevel } => {
                let new = data_init.init(id, ());
                ManagerRequest::GetToplevelDecoration {
                    id: NewObject::<DecorationInterface>::new(handle_of(client, &new)),
                    toplevel: ObjectId::from_raw(toplevel.id()),
                }
            }
            _ => return,
        };
        state.decoration_manager_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<ZxdgToplevelDecorationV1, (), D> for Adaptor
where
    D: DecorationDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ZxdgToplevelDecorationV1,
        request: zxdg_toplevel_decoration_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            zxdg_toplevel_decoration_v1::Request::Destroy => DecorationRequest::Destroy,
            zxdg_toplevel_decoration_v1::Request::SetMode { mode } => DecorationRequest::SetMode {
                mode: u32::from(mode),
            },
            zxdg_toplevel_decoration_v1::Request::UnsetMode => DecorationRequest::UnsetMode,
            _ => return,
        };
        state.decoration_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: BackendClientId,
        resource: &ZxdgToplevelDecorationV1,
        _data: &(),
    ) {
        state.decoration_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

/// Wires xdg-decoration's two interfaces on `$state` through [`Adaptor`], so that `$state` only
/// implements [`DecorationDispatch`].
#[macro_export]
macro_rules! delegate_xdg_decoration {
    ($state:ty) => {
        $crate::__delegate!($state, global ZxdgDecorationManagerV1, $crate::Global);
        $crate::__delegate!($state, object ZxdgDecorationManagerV1);
        $crate::__delegate!($state, object ZxdgToplevelDecorationV1);
    };
}
