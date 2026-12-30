//! The adaptor of `virtual-keyboard-unstable-v1` and `wlr-virtual-pointer-unstable-v1`.

use wayland_protocols_misc::zwp_virtual_keyboard_v1::server::{
    zwp_virtual_keyboard_manager_v1::{self, ZwpVirtualKeyboardManagerV1},
    zwp_virtual_keyboard_v1::{self, ZwpVirtualKeyboardV1},
};
use wayland_protocols_wlr::virtual_pointer::v1::server::{
    zwlr_virtual_pointer_manager_v1::{self, ZwlrVirtualPointerManagerV1},
    zwlr_virtual_pointer_v1::{self, ZwlrVirtualPointerV1},
};
use wayland_server::protocol::wl_pointer::ButtonState;
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use super::{Adaptor, Global, handle_of};
use crate::virtual_input::{
    VIRTUAL_KEYBOARD_VERSION, VIRTUAL_POINTER_VERSION, VirtualKeyboardDispatch,
    VirtualKeyboardManagerRequest, VirtualKeyboardRequest, VirtualPointerDispatch,
    VirtualPointerManagerRequest, VirtualPointerRequest,
};
use crate::{NewObject, ObjectId};

/// Creates the `zwp_virtual_keyboard_manager_v1` global on `display`, shown only to clients for
/// which `can_view` returns `true`.
pub fn create_virtual_keyboard_global<D>(
    display: &DisplayHandle,
    can_view: impl Fn(&Client) -> bool + Send + Sync + 'static,
) where
    D: GlobalDispatch<ZwpVirtualKeyboardManagerV1, Global> + 'static,
{
    display.create_global::<D, ZwpVirtualKeyboardManagerV1, _>(
        VIRTUAL_KEYBOARD_VERSION,
        Global::shown_where(can_view),
    );
}

/// Creates the `zwlr_virtual_pointer_manager_v1` global on `display`, shown only to clients for
/// which `can_view` returns `true`.
pub fn create_virtual_pointer_global<D>(
    display: &DisplayHandle,
    can_view: impl Fn(&Client) -> bool + Send + Sync + 'static,
) where
    D: GlobalDispatch<ZwlrVirtualPointerManagerV1, Global> + 'static,
{
    display.create_global::<D, ZwlrVirtualPointerManagerV1, _>(
        VIRTUAL_POINTER_VERSION,
        Global::shown_where(can_view),
    );
}

impl<D> GlobalDispatch<ZwpVirtualKeyboardManagerV1, Global, D> for Adaptor
where
    D: Dispatch<ZwpVirtualKeyboardManagerV1, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZwpVirtualKeyboardManagerV1>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<ZwpVirtualKeyboardManagerV1, (), D> for Adaptor
where
    D: VirtualKeyboardDispatch + Dispatch<ZwpVirtualKeyboardV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ZwpVirtualKeyboardManagerV1,
        request: zwp_virtual_keyboard_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        // The seat it names is the only one.
        let zwp_virtual_keyboard_manager_v1::Request::CreateVirtualKeyboard { id, .. } = request
        else {
            return;
        };
        let id = NewObject::new(handle_of(client, &data_init.init(id, ())));
        let request = VirtualKeyboardManagerRequest::Create { id };
        state.virtual_keyboard_manager_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<ZwpVirtualKeyboardV1, (), D> for Adaptor
where
    D: VirtualKeyboardDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ZwpVirtualKeyboardV1,
        request: zwp_virtual_keyboard_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            zwp_virtual_keyboard_v1::Request::Keymap { format, fd, size } => {
                VirtualKeyboardRequest::Keymap {
                    format,
                    file: fd,
                    size,
                }
            }
            zwp_virtual_keyboard_v1::Request::Key { key, state, .. } => {
                VirtualKeyboardRequest::Key {
                    key,
                    pressed: state != 0,
                }
            }
            zwp_virtual_keyboard_v1::Request::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
            } => VirtualKeyboardRequest::Modifiers {
                depressed: mods_depressed,
                latched: mods_latched,
                locked: mods_locked,
                group,
            },
            // Its destruction.
            _ => return,
        };
        state.virtual_keyboard_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: wayland_server::backend::ClientId,
        resource: &ZwpVirtualKeyboardV1,
        _data: &(),
    ) {
        state.virtual_keyboard_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

impl<D> GlobalDispatch<ZwlrVirtualPointerManagerV1, Global, D> for Adaptor
where
    D: Dispatch<ZwlrVirtualPointerManagerV1, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrVirtualPointerManagerV1>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<ZwlrVirtualPointerManagerV1, (), D> for Adaptor
where
    D: VirtualPointerDispatch + Dispatch<ZwlrVirtualPointerV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ZwlrVirtualPointerManagerV1,
        request: zwlr_virtual_pointer_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        // The seat they may name is the only one.
        let (id, output) = match request {
            zwlr_virtual_pointer_manager_v1::Request::CreateVirtualPointer { id, .. } => (id, None),
            zwlr_virtual_pointer_manager_v1::Request::CreateVirtualPointerWithOutput {
                output,
                id,
                ..
            } => (id, output),
            // Its destruction.
            _ => return,
        };
        let request = VirtualPointerManagerRequest::Create {
            id: NewObject::new(handle_of(client, &data_init.init(id, ()))),
            output: output.map(|output| ObjectId::from_raw(output.id())),
        };
        state.virtual_pointer_manager_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<ZwlrVirtualPointerV1, (), D> for Adaptor
where
    D: VirtualPointerDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ZwlrVirtualPointerV1,
        request: zwlr_virtual_pointer_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            zwlr_virtual_pointer_v1::Request::Motion { dx, dy, .. } => {
                VirtualPointerRequest::Motion { dx, dy }
            }
            zwlr_virtual_pointer_v1::Request::MotionAbsolute {
                x,
                y,
                x_extent,
                y_extent,
                ..
            } => VirtualPointerRequest::MotionAbsolute {
                x,
                y,
                x_extent,
                y_extent,
            },
            zwlr_virtual_pointer_v1::Request::Button { button, state, .. } => {
                VirtualPointerRequest::Button {
                    button,
                    pressed: state != WEnum::Value(ButtonState::Released),
                }
            }
            zwlr_virtual_pointer_v1::Request::Axis { axis, value, .. } => {
                VirtualPointerRequest::Axis {
                    axis: u32::from(axis),
                    value,
                }
            }
            zwlr_virtual_pointer_v1::Request::Frame => VirtualPointerRequest::Frame,
            zwlr_virtual_pointer_v1::Request::AxisSource { axis_source } => {
                VirtualPointerRequest::AxisSource {
                    source: u32::from(axis_source),
                }
            }
            zwlr_virtual_pointer_v1::Request::AxisStop { axis, .. } => {
                VirtualPointerRequest::AxisStop {
                    axis: u32::from(axis),
                }
            }
            zwlr_virtual_pointer_v1::Request::AxisDiscrete {
                axis,
                value,
                discrete,
                ..
            } => VirtualPointerRequest::AxisDiscrete {
                axis: u32::from(axis),
                value,
                steps: discrete,
            },
            // Its destruction.
            _ => return,
        };
        state.virtual_pointer_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: wayland_server::backend::ClientId,
        resource: &ZwlrVirtualPointerV1,
        _data: &(),
    ) {
        state.virtual_pointer_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

/// Wires the interfaces of both protocols on `$state` through [`Adaptor`], so that `$state` only
/// implements [`VirtualKeyboardDispatch`] and [`VirtualPointerDispatch`].
#[macro_export]
macro_rules! delegate_virtual_input {
    ($state:ty) => {
        $crate::__delegate!($state, global ZwpVirtualKeyboardManagerV1, $crate::Global);
        $crate::__delegate!($state, object ZwpVirtualKeyboardManagerV1);
        $crate::__delegate!($state, object ZwpVirtualKeyboardV1);
        $crate::__delegate!($state, global ZwlrVirtualPointerManagerV1, $crate::Global);
        $crate::__delegate!($state, object ZwlrVirtualPointerManagerV1);
        $crate::__delegate!($state, object ZwlrVirtualPointerV1);
    };
}
