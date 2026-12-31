//! The adaptor of `wp_viewporter`.

use wayland_protocols::wp::viewporter::server::{
    wp_viewport::{self, WpViewport},
    wp_viewporter::{self, WpViewporter},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Adaptor, Global, handle_of};
use crate::viewporter::{
    VERSION, ViewportInterface, ViewportRequest, ViewporterDispatch, ViewporterRequest,
};
use crate::{NewObject, ObjectId};

/// Creates the `wp_viewporter` global on `display`, shown to every client.
pub fn create_viewporter_global<D>(display: &DisplayHandle)
where
    D: GlobalDispatch<WpViewporter, Global> + 'static,
{
    display.create_global::<D, WpViewporter, _>(VERSION, Global::for_all());
}

impl<D> GlobalDispatch<WpViewporter, Global, D> for Adaptor
where
    D: ViewporterDispatch + Dispatch<WpViewporter, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<WpViewporter>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<WpViewporter, (), D> for Adaptor
where
    D: ViewporterDispatch + Dispatch<WpViewport, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WpViewporter,
        request: wp_viewporter::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            wp_viewporter::Request::Destroy => ViewporterRequest::Destroy,
            wp_viewporter::Request::GetViewport { id, surface } => {
                let new = data_init.init(id, ());
                ViewporterRequest::GetViewport {
                    id: NewObject::<ViewportInterface>::new(handle_of(client, &new)),
                    surface: ObjectId::from_raw(surface.id()),
                }
            }
            _ => return,
        };
        state.viewporter_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<WpViewport, (), D> for Adaptor
where
    D: ViewporterDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WpViewport,
        request: wp_viewport::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            wp_viewport::Request::Destroy => ViewportRequest::Destroy,
            wp_viewport::Request::SetSource {
                x,
                y,
                width,
                height,
            } => ViewportRequest::SetSource {
                x,
                y,
                width,
                height,
            },
            wp_viewport::Request::SetDestination { width, height } => {
                ViewportRequest::SetDestination { width, height }
            }
            _ => return,
        };
        state.viewport_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: wayland_server::backend::ClientId,
        resource: &WpViewport,
        _data: &(),
    ) {
        state.viewport_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

/// Wires viewporter's two interfaces on `$state` through [`Adaptor`], so that `$state` only
/// implements [`ViewporterDispatch`].
#[macro_export]
macro_rules! delegate_viewporter {
    ($state:ty) => {
        $crate::__delegate!($state, global WpViewporter, $crate::Global);
        $crate::__delegate!($state, object WpViewporter);
        $crate::__delegate!($state, object WpViewport);
    };
}
