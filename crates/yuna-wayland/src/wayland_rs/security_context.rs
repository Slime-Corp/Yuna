//! The adaptor of `wp-security-context-v1`.

use wayland_protocols::wp::security_context::v1::server::{
    wp_security_context_manager_v1::{self, WpSecurityContextManagerV1},
    wp_security_context_v1::{self, WpSecurityContextV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Adaptor, Global, handle_of};
use crate::security_context::{
    ContextInterface, ContextRequest, ManagerRequest, SecurityContextDispatch, VERSION,
};
use crate::{NewObject, ObjectId};

/// Creates the `wp_security_context_manager_v1` global on `display`, shown only to clients for
/// which `can_view` returns `true`.
pub fn create_security_context_global<D>(
    display: &DisplayHandle,
    can_view: impl Fn(&Client) -> bool + Send + Sync + 'static,
) where
    D: GlobalDispatch<WpSecurityContextManagerV1, Global> + 'static,
{
    let global = Global::shown_where(can_view);
    display.create_global::<D, WpSecurityContextManagerV1, _>(VERSION, global);
}

impl<D> GlobalDispatch<WpSecurityContextManagerV1, Global, D> for Adaptor
where
    D: SecurityContextDispatch + Dispatch<WpSecurityContextManagerV1, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<WpSecurityContextManagerV1>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<WpSecurityContextManagerV1, (), D> for Adaptor
where
    D: SecurityContextDispatch + Dispatch<WpSecurityContextV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WpSecurityContextManagerV1,
        request: wp_security_context_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        use wp_security_context_manager_v1::Request;
        let request = match request {
            Request::Destroy => ManagerRequest::Destroy,
            Request::CreateListener {
                id,
                listen_fd,
                close_fd,
            } => {
                let new = data_init.init(id, ());
                ManagerRequest::CreateListener {
                    id: NewObject::<ContextInterface>::new(handle_of(client, &new)),
                    listen_fd,
                    close_fd,
                }
            }
            _ => return,
        };
        state.security_context_manager_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<WpSecurityContextV1, (), D> for Adaptor
where
    D: SecurityContextDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &WpSecurityContextV1,
        request: wp_security_context_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        use wp_security_context_v1::Request;
        let request = match request {
            Request::Destroy => ContextRequest::Destroy,
            Request::SetSandboxEngine { name } => ContextRequest::SetSandboxEngine { name },
            Request::SetAppId { app_id } => ContextRequest::SetAppId { app_id },
            Request::SetInstanceId { instance_id } => ContextRequest::SetInstanceId { instance_id },
            Request::Commit => ContextRequest::Commit,
            _ => return,
        };
        state.security_context_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: wayland_server::backend::ClientId,
        resource: &WpSecurityContextV1,
        _data: &(),
    ) {
        state.security_context_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

/// Wires the security contexts' two interfaces on `$state` through [`Adaptor`], so that `$state`
/// only implements [`SecurityContextDispatch`].
#[macro_export]
macro_rules! delegate_security_context {
    ($state:ty) => {
        $crate::__delegate!($state, global WpSecurityContextManagerV1, $crate::Global);
        $crate::__delegate!($state, object WpSecurityContextManagerV1);
        $crate::__delegate!($state, object WpSecurityContextV1);
    };
}
