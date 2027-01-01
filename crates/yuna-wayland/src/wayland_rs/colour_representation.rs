//! The adaptor of `color-representation-v1`.

use wayland_protocols::wp::color_representation::v1::server::{
    wp_color_representation_manager_v1::{self, WpColorRepresentationManagerV1},
    wp_color_representation_surface_v1::{self, WpColorRepresentationSurfaceV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Adaptor, Display, Global, handle_of};
use crate::colour_representation::{
    ColourRepresentationDispatch, ManagerEvent, ManagerRequest, RepresentationInterface,
    RepresentationRequest, VERSION,
};
use crate::{NewObject, ObjectId};

/// Creates the `wp_color_representation_manager_v1` global on `display`, shown to every client.
pub fn create_colour_representation_global<D>(display: &DisplayHandle)
where
    D: GlobalDispatch<WpColorRepresentationManagerV1, Global> + 'static,
{
    display.create_global::<D, WpColorRepresentationManagerV1, _>(VERSION, Global::for_all());
}

impl Display {
    /// Sends `event` to `object`, a `wp_color_representation_manager_v1`; ignored if the object is already gone.
    pub fn send_representation_manager_event(&self, object: &ObjectId, event: ManagerEvent) {
        let Some(manager) = self.resource::<WpColorRepresentationManagerV1>(object) else {
            return;
        };
        match event {
            ManagerEvent::SupportedAlphaMode(mode) => {
                if let Ok(mode) = mode.try_into() {
                    manager.supported_alpha_mode(mode);
                }
            }
            ManagerEvent::SupportedCoefficientsAndRange {
                coefficients,
                range,
            } => {
                if let (Ok(coefficients), Ok(range)) = (coefficients.try_into(), range.try_into()) {
                    manager.supported_coefficients_and_ranges(coefficients, range);
                }
            }
            ManagerEvent::Done => manager.done(),
        }
    }
}

impl<D> GlobalDispatch<WpColorRepresentationManagerV1, Global, D> for Adaptor
where
    D: ColourRepresentationDispatch + Dispatch<WpColorRepresentationManagerV1, ()> + 'static,
{
    fn bind(
        state: &mut D,
        _display: &DisplayHandle,
        client: &Client,
        resource: New<WpColorRepresentationManagerV1>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        let manager = data_init.init(resource, ());
        state.representation_manager_bound(&handle_of(client, &manager));
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<WpColorRepresentationManagerV1, (), D> for Adaptor
where
    D: ColourRepresentationDispatch + Dispatch<WpColorRepresentationSurfaceV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WpColorRepresentationManagerV1,
        request: wp_color_representation_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        use wp_color_representation_manager_v1::Request;
        let request = match request {
            Request::Destroy => ManagerRequest::Destroy,
            Request::GetSurface { id, surface } => {
                let new = data_init.init(id, ());
                ManagerRequest::GetSurface {
                    id: NewObject::<RepresentationInterface>::new(handle_of(client, &new)),
                    surface: ObjectId::from_raw(surface.id()),
                }
            }
            _ => return,
        };
        state.representation_manager_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<WpColorRepresentationSurfaceV1, (), D> for Adaptor
where
    D: ColourRepresentationDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WpColorRepresentationSurfaceV1,
        request: wp_color_representation_surface_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        use wp_color_representation_surface_v1::Request;
        let request = match request {
            Request::Destroy => RepresentationRequest::Destroy,
            Request::SetAlphaMode { alpha_mode } => {
                RepresentationRequest::SetAlphaMode(alpha_mode.into())
            }
            Request::SetCoefficientsAndRange {
                coefficients,
                range,
            } => RepresentationRequest::SetCoefficientsAndRange {
                coefficients: coefficients.into(),
                range: range.into(),
            },
            Request::SetChromaLocation { chroma_location } => {
                RepresentationRequest::SetChromaLocation(chroma_location.into())
            }
            _ => return,
        };
        state.representation_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: wayland_server::backend::ClientId,
        resource: &WpColorRepresentationSurfaceV1,
        _data: &(),
    ) {
        state.representation_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

/// Wires colour representation's two interfaces on `$state` through [`Adaptor`], so that `$state` only
/// implements [`ColourRepresentationDispatch`].
#[macro_export]
macro_rules! delegate_colour_representation {
    ($state:ty) => {
        $crate::__delegate!($state, global WpColorRepresentationManagerV1, $crate::Global);
        $crate::__delegate!($state, object WpColorRepresentationManagerV1);
        $crate::__delegate!($state, object WpColorRepresentationSurfaceV1);
    };
}
