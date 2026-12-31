//! The adaptor of `wp_fractional_scale_v1`.

use wayland_protocols::wp::fractional_scale::v1::server::{
    wp_fractional_scale_manager_v1::{self, WpFractionalScaleManagerV1},
    wp_fractional_scale_v1::{self, WpFractionalScaleV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Adaptor, Display, Global, handle_of};
use crate::fractional_scale::{
    FractionalScaleDispatch, FractionalScaleInterface, ManagerRequest, VERSION,
};
use crate::{NewObject, ObjectId};

impl Display {
    /// Tells the surface of `object`, a `wp_fractional_scale_v1`, the scale it had better draw at, in
    /// 120ths; ignored if the object is already gone.
    pub fn send_preferred_scale(&self, object: &ObjectId, scale: u32) {
        let raw = object.raw().cloned();
        let told = raw.map(|raw| WpFractionalScaleV1::from_id(&self.handle, raw));
        if let Some(Ok(told)) = told {
            told.preferred_scale(scale);
        }
    }
}

/// Creates the `wp_fractional_scale_manager_v1` global on `display`, shown to every client.
pub fn create_fractional_scale_global<D>(display: &DisplayHandle)
where
    D: GlobalDispatch<WpFractionalScaleManagerV1, Global> + 'static,
{
    display.create_global::<D, WpFractionalScaleManagerV1, _>(VERSION, Global::for_all());
}

impl<D> GlobalDispatch<WpFractionalScaleManagerV1, Global, D> for Adaptor
where
    D: FractionalScaleDispatch + Dispatch<WpFractionalScaleManagerV1, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<WpFractionalScaleManagerV1>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<WpFractionalScaleManagerV1, (), D> for Adaptor
where
    D: FractionalScaleDispatch + Dispatch<WpFractionalScaleV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WpFractionalScaleManagerV1,
        request: wp_fractional_scale_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            wp_fractional_scale_manager_v1::Request::Destroy => ManagerRequest::Destroy,
            wp_fractional_scale_manager_v1::Request::GetFractionalScale { id, surface } => {
                let new = data_init.init(id, ());
                ManagerRequest::GetFractionalScale {
                    id: NewObject::<FractionalScaleInterface>::new(handle_of(client, &new)),
                    surface: ObjectId::from_raw(surface.id()),
                }
            }
            _ => return,
        };
        state.fractional_scale_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<WpFractionalScaleV1, (), D> for Adaptor
where
    D: FractionalScaleDispatch + 'static,
{
    fn request(
        _state: &mut D,
        _client: &Client,
        _resource: &WpFractionalScaleV1,
        _request: wp_fractional_scale_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        // Its one request destroys it, which `destroyed` tells.
    }

    fn destroyed(
        state: &mut D,
        _client: wayland_server::backend::ClientId,
        resource: &WpFractionalScaleV1,
        _data: &(),
    ) {
        state.fractional_scale_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

/// Wires fractional scale's two interfaces on `$state` through [`Adaptor`], so that `$state` only
/// implements [`FractionalScaleDispatch`].
#[macro_export]
macro_rules! delegate_fractional_scale {
    ($state:ty) => {
        $crate::__delegate!($state, global WpFractionalScaleManagerV1, $crate::Global);
        $crate::__delegate!($state, object WpFractionalScaleManagerV1);
        $crate::__delegate!($state, object WpFractionalScaleV1);
    };
}
