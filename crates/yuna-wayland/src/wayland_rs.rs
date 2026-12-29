//! The single adaptor over `wayland-server`: the only file that names `Dispatch`,
//! `GlobalDispatch`, `New`, `DataInit` and `Resource` for protocol modules built in Yuna's shape.
//!
//! When M2.25 replaces `wayland-server` with Yuna's own wire, this module is replaced underneath
//! the protocol modules without changing their code.

use std::ffi::CString;

use wayland_protocols_wlr::layer_shell::v1::server::{
    zwlr_layer_shell_v1::{self, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, ZwlrLayerSurfaceV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::layer_shell::{
    LayerShellDispatch, LayerSurfaceInterface, ShellRequest, SurfaceEvent, SurfaceRequest, VERSION,
};
use crate::{ClientId, NewObject, ObjectHandle, ObjectId, ProtocolError, Serial};

/// A Wayland display handle wrapped by `yuna-wayland`, used by the core to send protocol events
/// and post protocol errors without naming `wayland-server` in protocol modules.
#[derive(Clone)]
pub struct Display(DisplayHandle);

impl Display {
    /// Wraps `wayland-server`'s [`DisplayHandle`].
    pub fn from_wayland(handle: DisplayHandle) -> Display {
        Display(handle)
    }

    /// Posts a protocol error on `error.object`, ending its client alone.
    pub fn post_error(&self, error: &ProtocolError) {
        let Some(raw) = error.object.raw() else {
            return;
        };
        let message = CString::new(error.message).unwrap_or_else(|_| {
            // Protocol messages in Yuna are static ASCII strings with no interior NUL.
            CString::new("protocol error").expect("static message has no NUL")
        });
        self.0
            .backend_handle()
            .post_error(raw.clone(), error.code, message);
    }

    /// Sends a `zwlr_layer_surface_v1` event to `object`; ignored if the object is already gone.
    pub fn send_layer_surface_event(&self, object: &ObjectId, event: SurfaceEvent) {
        let Some(raw) = object.raw() else {
            return;
        };
        let Ok(surface) = ZwlrLayerSurfaceV1::from_id(&self.0, raw.clone()) else {
            return;
        };
        match event {
            SurfaceEvent::Configure {
                serial,
                width,
                height,
            } => surface.configure(serial.0, width, height),
            SurfaceEvent::Closed => surface.closed(),
        }
    }
}

/// Global user data for `zwlr_layer_shell_v1`: decides which clients may see the global.
pub struct LayerShellGlobal {
    can_view: Box<dyn Fn(&Client) -> bool + Send + Sync>,
}

/// Creates the `zwlr_layer_shell_v1` global (version 5) on `display`, shown only to clients for
/// which `can_view` returns `true`.
pub fn create_layer_shell_global<D>(
    display: &DisplayHandle,
    can_view: impl Fn(&Client) -> bool + Send + Sync + 'static,
) where
    D: GlobalDispatch<ZwlrLayerShellV1, LayerShellGlobal> + 'static,
{
    display.create_global::<D, ZwlrLayerShellV1, _>(
        VERSION,
        LayerShellGlobal {
            can_view: Box::new(can_view),
        },
    );
}

/// Adaptor type that implements `wayland-server`'s `GlobalDispatch` and `Dispatch` for any core
/// type implementing each protocol module's small trait.
pub struct Adaptor;

fn handle_of<R: Resource>(client: &Client, resource: &R) -> ObjectHandle {
    ObjectHandle::new(
        ClientId::from_raw(client.id()),
        ObjectId::from_raw(resource.id()),
        resource.version(),
    )
}

impl<D> GlobalDispatch<ZwlrLayerShellV1, LayerShellGlobal, D> for Adaptor
where
    D: LayerShellDispatch + Dispatch<ZwlrLayerShellV1, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrLayerShellV1>,
        _global: &LayerShellGlobal,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &LayerShellGlobal) -> bool {
        (global.can_view)(&client)
    }
}

impl<D> Dispatch<ZwlrLayerShellV1, (), D> for Adaptor
where
    D: LayerShellDispatch + Dispatch<ZwlrLayerSurfaceV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ZwlrLayerShellV1,
        request: zwlr_layer_shell_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        let handle = handle_of(client, resource);
        let request = match request {
            zwlr_layer_shell_v1::Request::GetLayerSurface {
                id,
                surface,
                output,
                layer,
                namespace,
            } => {
                // Always initialize the new object with unit data: state lives in Yuna's store,
                // and wayland-server panics if a `New` is dropped uninitialized.
                let new = data_init.init(id, ());
                ShellRequest::GetLayerSurface {
                    id: NewObject::<LayerSurfaceInterface>::new(handle_of(client, &new)),
                    surface: ObjectId::from_raw(surface.id()),
                    output: output.map(|o| ObjectId::from_raw(o.id())),
                    layer: u32::from(layer),
                    namespace,
                }
            }
            zwlr_layer_shell_v1::Request::Destroy => ShellRequest::Destroy,
            _ => return,
        };
        state.layer_shell_request(&handle, request);
    }
}

impl<D> Dispatch<ZwlrLayerSurfaceV1, (), D> for Adaptor
where
    D: LayerShellDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ZwlrLayerSurfaceV1,
        request: zwlr_layer_surface_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        let handle = handle_of(client, resource);
        let request = match request {
            zwlr_layer_surface_v1::Request::SetSize { width, height } => {
                SurfaceRequest::SetSize { width, height }
            }
            zwlr_layer_surface_v1::Request::SetAnchor { anchor } => SurfaceRequest::SetAnchor {
                anchor: u32::from(anchor),
            },
            zwlr_layer_surface_v1::Request::SetExclusiveZone { zone } => {
                SurfaceRequest::SetExclusiveZone { zone }
            }
            zwlr_layer_surface_v1::Request::SetMargin {
                top,
                right,
                bottom,
                left,
            } => SurfaceRequest::SetMargin {
                top,
                right,
                bottom,
                left,
            },
            zwlr_layer_surface_v1::Request::SetKeyboardInteractivity {
                keyboard_interactivity,
            } => SurfaceRequest::SetKeyboardInteractivity {
                interactivity: u32::from(keyboard_interactivity),
            },
            zwlr_layer_surface_v1::Request::GetPopup { popup } => SurfaceRequest::GetPopup {
                popup: ObjectId::from_raw(popup.id()),
            },
            zwlr_layer_surface_v1::Request::AckConfigure { serial } => {
                SurfaceRequest::AckConfigure {
                    serial: Serial(serial),
                }
            }
            zwlr_layer_surface_v1::Request::Destroy => SurfaceRequest::Destroy,
            zwlr_layer_surface_v1::Request::SetLayer { layer } => SurfaceRequest::SetLayer {
                layer: u32::from(layer),
            },
            zwlr_layer_surface_v1::Request::SetExclusiveEdge { edge } => {
                SurfaceRequest::SetExclusiveEdge {
                    edge: u32::from(edge),
                }
            }
            _ => return,
        };
        state.layer_surface_request(&handle, request);
    }

    fn destroyed(
        state: &mut D,
        _client: wayland_server::backend::ClientId,
        resource: &ZwlrLayerSurfaceV1,
        _data: &(),
    ) {
        state.layer_surface_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

/// Wires layer-shell's two interfaces on `$state` through [`Adaptor`], so that `$state` only
/// implements [`LayerShellDispatch`] and never names `Dispatch`, `New`, `DataInit` or `Resource`.
#[macro_export]
macro_rules! delegate_layer_shell {
    ($state:ty) => {
        $crate::__delegate!($state, global ZwlrLayerShellV1, $crate::LayerShellGlobal);
        $crate::__delegate!($state, object ZwlrLayerShellV1);
        $crate::__delegate!($state, object ZwlrLayerSurfaceV1);
    };
}

/// Hands `wayland-server`'s calls for one interface of any protocol, its global's or its objects',
/// from `$state` to [`Adaptor`]. The library wants the implementation on the state's own type,
/// which only the crate that has it may write: a protocol's `delegate_…!` is a line for each.
#[doc(hidden)]
#[macro_export]
macro_rules! __delegate {
    ($state:ty, global $interface:ident, $global:ty) => {
        impl
            $crate::__wayland_rs::GlobalDispatch<$crate::__wayland_rs::$interface, $global>
            for $state
        {
            fn bind(
                state: &mut Self,
                display: &$crate::__wayland_rs::DisplayHandle,
                client: &$crate::__wayland_rs::Client,
                resource: $crate::__wayland_rs::New<$crate::__wayland_rs::$interface>,
                global: &$global,
                data_init: &mut $crate::__wayland_rs::DataInit<'_, Self>,
            ) {
                <$crate::__wayland_rs::Adaptor as $crate::__wayland_rs::GlobalDispatch<
                    $crate::__wayland_rs::$interface,
                    $global,
                    Self,
                >>::bind(state, display, client, resource, global, data_init);
            }

            fn can_view(client: $crate::__wayland_rs::Client, global: &$global) -> bool {
                <$crate::__wayland_rs::Adaptor as $crate::__wayland_rs::GlobalDispatch<
                    $crate::__wayland_rs::$interface,
                    $global,
                    Self,
                >>::can_view(client, global)
            }
        }
    };
    ($state:ty, object $interface:ident) => {
        impl $crate::__wayland_rs::Dispatch<$crate::__wayland_rs::$interface, ()> for $state {
            fn request(
                state: &mut Self,
                client: &$crate::__wayland_rs::Client,
                resource: &$crate::__wayland_rs::$interface,
                request: <$crate::__wayland_rs::$interface as $crate::__wayland_rs::Resource>::Request,
                data: &(),
                display: &$crate::__wayland_rs::DisplayHandle,
                data_init: &mut $crate::__wayland_rs::DataInit<'_, Self>,
            ) {
                <$crate::__wayland_rs::Adaptor as $crate::__wayland_rs::Dispatch<
                    $crate::__wayland_rs::$interface,
                    (),
                    Self,
                >>::request(state, client, resource, request, data, display, data_init);
            }

            fn destroyed(
                state: &mut Self,
                client: $crate::__wayland_rs::BackendClientId,
                resource: &$crate::__wayland_rs::$interface,
                data: &(),
            ) {
                <$crate::__wayland_rs::Adaptor as $crate::__wayland_rs::Dispatch<
                    $crate::__wayland_rs::$interface,
                    (),
                    Self,
                >>::destroyed(state, client, resource, data);
            }
        }
    };
}
