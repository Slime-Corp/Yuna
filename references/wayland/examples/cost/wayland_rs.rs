//! On wayland-rs, with its own backend, as Yuna uses it.

use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;

use wayland_server::backend::ClientData;
use wayland_server::protocol::{wl_callback, wl_compositor, wl_surface};
use wayland_server::{Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New};

use crate::{Compositor, VERSION};

struct Known;
impl ClientData for Known {}

#[derive(Default)]
struct State {
    surface: Option<wl_surface::WlSurface>,
    /// Told after the round: wayland-rs lets no object end in the request that makes it.
    callbacks: Vec<wl_callback::WlCallback>,
    handled: u32,
}

impl GlobalDispatch<wl_compositor::WlCompositor, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<wl_compositor::WlCompositor>,
        (): &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(new, ());
    }
}

impl Dispatch<wl_compositor::WlCompositor, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &wl_compositor::WlCompositor,
        request: wl_compositor::Request,
        (): &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wl_compositor::Request::CreateSurface { id } = request {
            state.surface = Some(init.init(id, ()));
        }
    }
}

impl Dispatch<wl_surface::WlSurface, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &wl_surface::WlSurface,
        request: wl_surface::Request,
        (): &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        state.handled += 1;
        if let wl_surface::Request::Frame { callback } = request {
            state.callbacks.push(init.init(callback, ()));
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_callback::WlCallback,
        _: wl_callback::Request,
        (): &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

pub struct OnWaylandRs {
    display: Display<State>,
    state: State,
}

impl OnWaylandRs {
    pub fn new() -> Self {
        let display = Display::new().expect("a display");
        let handle = display.handle();
        handle.set_default_max_buffer_size(1 << 20);
        handle.create_global::<State, wl_compositor::WlCompositor, ()>(VERSION, ());
        Self {
            display,
            state: State::default(),
        }
    }
}

impl Compositor for OnWaylandRs {
    fn connect(&mut self, socket: OwnedFd) {
        let socket = UnixStream::from(socket);
        let mut handle = self.display.handle();
        handle
            .insert_client(socket, Arc::new(Known))
            .expect("a client");
    }

    fn round(&mut self) {
        self.display
            .dispatch_clients(&mut self.state)
            .expect("a round");
        for callback in self.state.callbacks.drain(..) {
            callback.done(self.state.handled);
        }
        self.display.flush_clients().expect("a flush");
    }

    fn tell_scale(&mut self) {
        let surface = self.state.surface.as_ref().expect("a surface");
        surface.preferred_buffer_scale(2);
    }

    fn handled(&self) -> u32 {
        self.state.handled
    }
}
