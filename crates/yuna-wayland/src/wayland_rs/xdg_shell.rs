//! The adaptor of `xdg-shell`, and of the event of `xdg-decoration-unstable-v1`, which goes with a
//! window's configure.

use wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::{
    self, ZxdgToplevelDecorationV1,
};
use wayland_protocols::xdg::shell::server::{
    xdg_popup::{self, XdgPopup},
    xdg_positioner::{self, XdgPositioner},
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, State, WmCapabilities, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};
use wayland_server::backend::ClientId as BackendClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Adaptor, Display, Global, handle_of};
use crate::xdg_shell::{
    PopupConfigure, PopupInterface, PopupRequest, PositionerInterface, PositionerRequest,
    SUSPENDED_SINCE, ToplevelConfigure, ToplevelInterface, ToplevelRequest, ToplevelStates,
    VERSION, WmBaseRequest, XdgShellDispatch, XdgSurfaceInterface, XdgSurfaceRequest,
};
use crate::{NewObject, ObjectId, Serial};

/// What Yuna does for every window, which clients show controls for: not minimising, until the shell
/// shows the minimised windows (ADR-0173).
const CAPABILITIES: [WmCapabilities; 2] = [WmCapabilities::Maximize, WmCapabilities::Fullscreen];

/// The `xdg_toplevel` version whose configures may say that a window is tiled.
const TILED_SINCE: u32 = 2;

impl Display {
    /// Sends a window its configure; what is already gone is told nothing.
    pub fn configure_toplevel(&self, configure: &ToplevelConfigure) {
        let decoration = configure.decoration.as_ref();
        if let Some(decoration) =
            decoration.and_then(|it| self.resource::<ZxdgToplevelDecorationV1>(it))
        {
            decoration.configure(zxdg_toplevel_decoration_v1::Mode::ServerSide);
        }
        if let Some(toplevel) = self.resource::<XdgToplevel>(&configure.toplevel) {
            let version = toplevel.version();
            if configure.is_first && version >= xdg_toplevel::EVT_CONFIGURE_BOUNDS_SINCE {
                toplevel.configure_bounds(0, 0);
            }
            if configure.is_first && version >= xdg_toplevel::EVT_WM_CAPABILITIES_SINCE {
                toplevel.wm_capabilities(array_of(CAPABILITIES.map(u32::from)));
            }
            let (width, height) = configure.size;
            toplevel.configure(width, height, states_of(configure.states, version));
        }
        if let Some(surface) = self.resource::<XdgSurface>(&configure.xdg_surface) {
            surface.configure(configure.serial.0);
        }
    }

    /// Asks the client of the window `toplevel` to close it; ignored if it is already gone.
    pub fn close_toplevel(&self, toplevel: &ObjectId) {
        if let Some(toplevel) = self.resource::<XdgToplevel>(toplevel) {
            toplevel.close();
        }
    }

    /// Sends a popup its configure; what is already gone is told nothing.
    pub fn configure_popup(&self, configure: &PopupConfigure) {
        if let Some(popup) = self.resource::<XdgPopup>(&configure.popup) {
            if let Some(token) = configure.repositioned {
                popup.repositioned(token);
            }
            let ((x, y), (width, height)) = (configure.at, configure.size);
            popup.configure(x, y, width, height);
        }
        if let Some(surface) = self.resource::<XdgSurface>(&configure.xdg_surface) {
            surface.configure(configure.serial.0);
        }
    }

    /// Tells the client of `popup` that it is dismissed; ignored if it is already gone.
    pub fn dismiss_popup(&self, popup: &ObjectId) {
        if let Some(popup) = self.resource::<XdgPopup>(popup) {
            popup.popup_done();
        }
    }
}

/// The states of a window that a client of `version` knows: tiled on its four edges, then `states`.
fn states_of(states: ToplevelStates, version: u32) -> Vec<u8> {
    let tiled = [
        State::TiledLeft,
        State::TiledRight,
        State::TiledTop,
        State::TiledBottom,
    ];
    let of_its_own = [
        (states.fullscreen, State::Fullscreen),
        (states.activated, State::Activated),
        (
            states.suspended && version >= SUSPENDED_SINCE,
            State::Suspended,
        ),
    ];
    let tiled = tiled.into_iter().filter(|_| version >= TILED_SINCE);
    let of_its_own = of_its_own
        .into_iter()
        .filter_map(|(is_so, state)| is_so.then_some(state));
    array_of(tiled.chain(of_its_own).map(u32::from))
}

/// Numbers as a `wl_array` carries them.
fn array_of(numbers: impl IntoIterator<Item = u32>) -> Vec<u8> {
    numbers.into_iter().flat_map(u32::to_ne_bytes).collect()
}

/// Creates the `xdg_wm_base` global on `display`, shown to every client.
pub fn create_xdg_shell_global<D>(display: &DisplayHandle)
where
    D: GlobalDispatch<XdgWmBase, Global> + 'static,
{
    display.create_global::<D, XdgWmBase, _>(VERSION, Global::for_all());
}

impl<D> GlobalDispatch<XdgWmBase, Global, D> for Adaptor
where
    D: XdgShellDispatch + Dispatch<XdgWmBase, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<XdgWmBase>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<XdgWmBase, (), D> for Adaptor
where
    D: XdgShellDispatch + Dispatch<XdgPositioner, ()> + Dispatch<XdgSurface, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &XdgWmBase,
        request: xdg_wm_base::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            xdg_wm_base::Request::Destroy => WmBaseRequest::Destroy,
            xdg_wm_base::Request::CreatePositioner { id } => {
                let new = data_init.init(id, ());
                WmBaseRequest::CreatePositioner {
                    id: NewObject::<PositionerInterface>::new(handle_of(client, &new)),
                }
            }
            xdg_wm_base::Request::GetXdgSurface { id, surface } => {
                let new = data_init.init(id, ());
                WmBaseRequest::GetXdgSurface {
                    id: NewObject::<XdgSurfaceInterface>::new(handle_of(client, &new)),
                    surface: ObjectId::from_raw(surface.id()),
                }
            }
            // `pong` answers a ping, which Yuna never sends.
            _ => return,
        };
        state.wm_base_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<XdgPositioner, (), D> for Adaptor
where
    D: XdgShellDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &XdgPositioner,
        request: xdg_positioner::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            xdg_positioner::Request::Destroy => PositionerRequest::Destroy,
            xdg_positioner::Request::SetSize { width, height } => {
                PositionerRequest::SetSize { width, height }
            }
            xdg_positioner::Request::SetAnchorRect {
                x,
                y,
                width,
                height,
            } => PositionerRequest::SetAnchorRect {
                x,
                y,
                width,
                height,
            },
            xdg_positioner::Request::SetAnchor { anchor } => PositionerRequest::SetAnchor {
                anchor: u32::from(anchor),
            },
            xdg_positioner::Request::SetGravity { gravity } => PositionerRequest::SetGravity {
                gravity: u32::from(gravity),
            },
            xdg_positioner::Request::SetConstraintAdjustment {
                constraint_adjustment,
            } => PositionerRequest::SetConstraintAdjustment {
                adjustment: u32::from(constraint_adjustment),
            },
            xdg_positioner::Request::SetOffset { x, y } => PositionerRequest::SetOffset { x, y },
            xdg_positioner::Request::SetReactive => PositionerRequest::SetReactive,
            // `set_parent_size` and `set_parent_configure`: the core knows where the parent goes.
            _ => return,
        };
        state.positioner_request(&handle_of(client, resource), request);
    }

    fn destroyed(state: &mut D, _client: BackendClientId, resource: &XdgPositioner, _data: &()) {
        state.positioner_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

impl<D> Dispatch<XdgSurface, (), D> for Adaptor
where
    D: XdgShellDispatch + Dispatch<XdgToplevel, ()> + Dispatch<XdgPopup, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &XdgSurface,
        request: xdg_surface::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            xdg_surface::Request::Destroy => XdgSurfaceRequest::Destroy,
            xdg_surface::Request::GetToplevel { id } => {
                let new = data_init.init(id, ());
                XdgSurfaceRequest::GetToplevel {
                    id: NewObject::<ToplevelInterface>::new(handle_of(client, &new)),
                }
            }
            xdg_surface::Request::GetPopup {
                id,
                parent,
                positioner,
            } => {
                let new = data_init.init(id, ());
                XdgSurfaceRequest::GetPopup {
                    id: NewObject::<PopupInterface>::new(handle_of(client, &new)),
                    parent: parent.map(|parent| ObjectId::from_raw(parent.id())),
                    positioner: ObjectId::from_raw(positioner.id()),
                }
            }
            xdg_surface::Request::SetWindowGeometry {
                x,
                y,
                width,
                height,
            } => XdgSurfaceRequest::SetWindowGeometry {
                x,
                y,
                width,
                height,
            },
            xdg_surface::Request::AckConfigure { serial } => XdgSurfaceRequest::AckConfigure {
                serial: Serial(serial),
            },
            _ => return,
        };
        state.xdg_surface_request(&handle_of(client, resource), request);
    }

    fn destroyed(state: &mut D, _client: BackendClientId, resource: &XdgSurface, _data: &()) {
        state.xdg_surface_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

impl<D> Dispatch<XdgToplevel, (), D> for Adaptor
where
    D: XdgShellDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &XdgToplevel,
        request: xdg_toplevel::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            xdg_toplevel::Request::Destroy => ToplevelRequest::Destroy,
            xdg_toplevel::Request::SetParent { parent } => ToplevelRequest::SetParent {
                parent: parent.map(|parent| ObjectId::from_raw(parent.id())),
            },
            xdg_toplevel::Request::SetTitle { title } => ToplevelRequest::SetTitle { title },
            xdg_toplevel::Request::SetAppId { app_id } => ToplevelRequest::SetAppId { app_id },
            xdg_toplevel::Request::Resize { edges, .. } => ToplevelRequest::Resize {
                edges: u32::from(edges),
            },
            xdg_toplevel::Request::SetMaxSize { width, height } => {
                ToplevelRequest::SetMaxSize { width, height }
            }
            xdg_toplevel::Request::SetMinSize { width, height } => {
                ToplevelRequest::SetMinSize { width, height }
            }
            xdg_toplevel::Request::SetMaximized => ToplevelRequest::SetMaximised(true),
            xdg_toplevel::Request::UnsetMaximized => ToplevelRequest::SetMaximised(false),
            xdg_toplevel::Request::SetFullscreen { .. } => ToplevelRequest::SetFullscreen(true),
            xdg_toplevel::Request::UnsetFullscreen => ToplevelRequest::SetFullscreen(false),
            xdg_toplevel::Request::SetMinimized => ToplevelRequest::SetMinimised,
            // The interactive move, at Stage 2c, and the window's menu, which Yuna has not.
            _ => return,
        };
        state.toplevel_request(&handle_of(client, resource), request);
    }

    fn destroyed(state: &mut D, _client: BackendClientId, resource: &XdgToplevel, _data: &()) {
        state.toplevel_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

impl<D> Dispatch<XdgPopup, (), D> for Adaptor
where
    D: XdgShellDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &XdgPopup,
        request: xdg_popup::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            xdg_popup::Request::Destroy => PopupRequest::Destroy,
            xdg_popup::Request::Grab { serial, .. } => PopupRequest::Grab {
                serial: Serial(serial),
            },
            xdg_popup::Request::Reposition { positioner, token } => PopupRequest::Reposition {
                positioner: ObjectId::from_raw(positioner.id()),
                token,
            },
            _ => return,
        };
        state.popup_request(&handle_of(client, resource), request);
    }

    fn destroyed(state: &mut D, _client: BackendClientId, resource: &XdgPopup, _data: &()) {
        state.popup_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

/// Wires xdg-shell's five interfaces on `$state` through [`Adaptor`], so that `$state` only implements
/// [`XdgShellDispatch`].
#[macro_export]
macro_rules! delegate_xdg_shell {
    ($state:ty) => {
        $crate::__delegate!($state, global XdgWmBase, $crate::Global);
        $crate::__delegate!($state, object XdgWmBase);
        $crate::__delegate!($state, object XdgPositioner);
        $crate::__delegate!($state, object XdgSurface);
        $crate::__delegate!($state, object XdgToplevel);
        $crate::__delegate!($state, object XdgPopup);
    };
}
