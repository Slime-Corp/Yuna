//! The size that Yuna asks of a new window, as a client that opens one learns it.

use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use wayland_client::protocol::{wl_compositor, wl_registry, wl_surface};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

/// A client of a socket that opens one `xdg_toplevel` and reads the size of its first configure.
#[derive(Default)]
struct FirstConfigure {
    compositor: Option<wl_compositor::WlCompositor>,
    wm_base: Option<xdg_wm_base::XdgWmBase>,
    size: Option<(i32, i32)>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for FirstConfigure {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => state.compositor = Some(registry.bind(name, 4, qh, ())),
                "xdg_wm_base" => state.wm_base = Some(registry.bind(name, 1, qh, ())),
                _ => {}
            }
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for FirstConfigure {
    fn event(
        _: &mut Self,
        wm_base: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm_base.pong(serial);
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for FirstConfigure {
    fn event(
        state: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_toplevel::Event::Configure { width, height, .. } = event {
            state.size.get_or_insert((width, height));
        }
    }
}

delegate_noop!(FirstConfigure: ignore wl_compositor::WlCompositor);
delegate_noop!(FirstConfigure: ignore wl_surface::WlSurface);
delegate_noop!(FirstConfigure: ignore xdg_surface::XdgSurface);

/// The size the first configure of a new `xdg_toplevel` asks, on the socket at `path`.
pub fn first_configure_at(path: &std::path::Path) -> (i32, i32) {
    let stream = UnixStream::connect(path).expect("the socket accepts a client");
    let connection = Connection::from_socket(stream).expect("a Wayland connection");
    let mut queue = connection.new_event_queue();
    let qh = queue.handle();
    connection.display().get_registry(&qh, ());
    let mut state = FirstConfigure::default();
    queue.roundtrip(&mut state).expect("the globals come");
    let surface = state
        .compositor
        .as_ref()
        .expect("wl_compositor")
        .create_surface(&qh, ());
    let xdg_surface = state
        .wm_base
        .as_ref()
        .expect("xdg_wm_base")
        .get_xdg_surface(&surface, &qh, ());
    let _toplevel = xdg_surface.get_toplevel(&qh, ());
    surface.commit();
    let deadline = Instant::now() + Duration::from_secs(10);
    while state.size.is_none() {
        assert!(Instant::now() < deadline, "no configure came");
        queue.roundtrip(&mut state).expect("the configure comes");
    }
    state.size.expect("a configure")
}
