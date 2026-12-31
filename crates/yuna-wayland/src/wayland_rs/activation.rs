//! The adaptor of `xdg-activation-v1`.

use wayland_protocols::xdg::activation::v1::server::{
    xdg_activation_token_v1::{self, XdgActivationTokenV1},
    xdg_activation_v1::{self, XdgActivationV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Adaptor, Display, Global, handle_of};
use crate::activation::{
    ActivationDispatch, ActivationRequest, TokenInterface, TokenRequest, VERSION,
};
use crate::{NewObject, ObjectId, Serial};

impl Display {
    /// Gives `token` to the client of `object`, the `xdg_activation_token_v1` that asked it; ignored
    /// if the object is already gone.
    pub fn send_activation_token(&self, object: &ObjectId, token: String) {
        let raw = object.raw().cloned();
        let asked = raw.map(|raw| XdgActivationTokenV1::from_id(&self.handle, raw));
        if let Some(Ok(asked)) = asked {
            asked.done(token);
        }
    }
}

/// Creates the `xdg_activation_v1` global on `display`, shown to every client.
pub fn create_activation_global<D>(display: &DisplayHandle)
where
    D: GlobalDispatch<XdgActivationV1, Global> + 'static,
{
    display.create_global::<D, XdgActivationV1, _>(VERSION, Global::for_all());
}

impl<D> GlobalDispatch<XdgActivationV1, Global, D> for Adaptor
where
    D: ActivationDispatch + Dispatch<XdgActivationV1, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<XdgActivationV1>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<XdgActivationV1, (), D> for Adaptor
where
    D: ActivationDispatch + Dispatch<XdgActivationTokenV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &XdgActivationV1,
        request: xdg_activation_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            xdg_activation_v1::Request::Destroy => ActivationRequest::Destroy,
            xdg_activation_v1::Request::GetActivationToken { id } => {
                let new = data_init.init(id, ());
                ActivationRequest::GetActivationToken {
                    id: NewObject::<TokenInterface>::new(handle_of(client, &new)),
                }
            }
            xdg_activation_v1::Request::Activate { token, surface } => {
                ActivationRequest::Activate {
                    token,
                    surface: ObjectId::from_raw(surface.id()),
                }
            }
            _ => return,
        };
        state.activation_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<XdgActivationTokenV1, (), D> for Adaptor
where
    D: ActivationDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &XdgActivationTokenV1,
        request: xdg_activation_token_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            xdg_activation_token_v1::Request::Destroy => TokenRequest::Destroy,
            xdg_activation_token_v1::Request::SetSerial { serial, seat: _ } => {
                TokenRequest::SetSerial {
                    serial: Serial(serial),
                }
            }
            xdg_activation_token_v1::Request::SetAppId { app_id } => {
                TokenRequest::SetAppId { app_id }
            }
            xdg_activation_token_v1::Request::SetSurface { surface } => TokenRequest::SetSurface {
                surface: ObjectId::from_raw(surface.id()),
            },
            xdg_activation_token_v1::Request::Commit => TokenRequest::Commit,
            _ => return,
        };
        state.activation_token_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: wayland_server::backend::ClientId,
        resource: &XdgActivationTokenV1,
        _data: &(),
    ) {
        state.activation_token_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

/// Wires activation's two interfaces on `$state` through [`Adaptor`], so that `$state` only
/// implements [`ActivationDispatch`].
#[macro_export]
macro_rules! delegate_activation {
    ($state:ty) => {
        $crate::__delegate!($state, global XdgActivationV1, $crate::Global);
        $crate::__delegate!($state, object XdgActivationV1);
        $crate::__delegate!($state, object XdgActivationTokenV1);
    };
}
