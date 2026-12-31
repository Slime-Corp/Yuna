//! The adaptor of `xdg-dialog-v1`.

use wayland_protocols::xdg::dialog::v1::server::{
    xdg_dialog_v1::{self, XdgDialogV1},
    xdg_wm_dialog_v1::{self, XdgWmDialogV1},
};
use wayland_server::backend::ClientId as BackendClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Adaptor, Global, handle_of};
use crate::xdg_dialog::{DialogDispatch, DialogInterface, DialogRequest, ManagerRequest, VERSION};
use crate::{NewObject, ObjectId};

/// Creates the `xdg_wm_dialog_v1` global on `display`, shown to every client.
pub fn create_xdg_dialog_global<D>(display: &DisplayHandle)
where
    D: GlobalDispatch<XdgWmDialogV1, Global> + 'static,
{
    display.create_global::<D, XdgWmDialogV1, _>(VERSION, Global::for_all());
}

impl<D> GlobalDispatch<XdgWmDialogV1, Global, D> for Adaptor
where
    D: DialogDispatch + Dispatch<XdgWmDialogV1, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<XdgWmDialogV1>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<XdgWmDialogV1, (), D> for Adaptor
where
    D: DialogDispatch + Dispatch<XdgDialogV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &XdgWmDialogV1,
        request: xdg_wm_dialog_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            xdg_wm_dialog_v1::Request::Destroy => ManagerRequest::Destroy,
            xdg_wm_dialog_v1::Request::GetXdgDialog { id, toplevel } => {
                let new = data_init.init(id, ());
                ManagerRequest::GetXdgDialog {
                    id: NewObject::<DialogInterface>::new(handle_of(client, &new)),
                    toplevel: ObjectId::from_raw(toplevel.id()),
                }
            }
            _ => return,
        };
        state.dialog_manager_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<XdgDialogV1, (), D> for Adaptor
where
    D: DialogDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &XdgDialogV1,
        request: xdg_dialog_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            xdg_dialog_v1::Request::Destroy => DialogRequest::Destroy,
            xdg_dialog_v1::Request::SetModal => DialogRequest::SetModal(true),
            xdg_dialog_v1::Request::UnsetModal => DialogRequest::SetModal(false),
            _ => return,
        };
        state.dialog_request(&handle_of(client, resource), request);
    }

    fn destroyed(state: &mut D, _client: BackendClientId, resource: &XdgDialogV1, _data: &()) {
        state.dialog_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

/// Wires xdg-dialog's two interfaces on `$state` through [`Adaptor`], so that `$state` only
/// implements [`DialogDispatch`].
#[macro_export]
macro_rules! delegate_xdg_dialog {
    ($state:ty) => {
        $crate::__delegate!($state, global XdgWmDialogV1, $crate::Global);
        $crate::__delegate!($state, object XdgWmDialogV1);
        $crate::__delegate!($state, object XdgDialogV1);
    };
}
