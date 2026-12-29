//! On Yuna's own wire.

use std::os::fd::OwnedFd;

use yuna_wayland::protocol::wayland::{wl_callback, wl_compositor, wl_surface};
use yuna_wayland::wire::{
    ClientId, Ended, GlobalId, Handler, Interface, ObjectId, Request, Server,
};

use crate::{Compositor, VERSION};

#[derive(Default)]
struct State {
    surface: Option<ObjectId>,
    handled: u32,
}

impl Handler<()> for State {
    fn request(&mut self, server: &mut Server<()>, request: Request<'_>) {
        if request.interface.is(wl_compositor::INTERFACE) {
            if let Some(wl_compositor::Request::CreateSurface { id }) = request.read() {
                self.surface = Some(id);
            }
            return;
        }
        match request.read() {
            Some(damage @ wl_surface::Request::Damage { .. }) => {
                std::hint::black_box(damage);
                self.handled += 1;
            }
            Some(wl_surface::Request::Frame { callback }) => {
                self.handled += 1;
                let callback_data = self.handled;
                server
                    .tell(callback, wl_callback::Event::Done { callback_data })
                    .expect("sent");
            }
            _ => {}
        }
    }
    fn bound(&mut self, _: &mut Server<()>, _: GlobalId, _: ObjectId) {}
    fn destroyed(&mut self, _: &mut Server<()>, _: ObjectId, _: &'static Interface) {}
    fn full(&mut self, _: &mut Server<()>, _: ClientId) {
        panic!("the client reads");
    }
    fn ended(&mut self, _: &mut Server<()>, _: ClientId, (): (), reason: Ended) {
        panic!("{reason:?}");
    }
}

pub struct OnYuna {
    server: Server<()>,
    state: State,
    client: Option<ClientId>,
}

impl OnYuna {
    pub fn new() -> Self {
        let mut server = Server::new(1 << 20);
        server.offer(wl_compositor::INTERFACE, VERSION, |()| true);
        Self {
            server,
            state: State::default(),
            client: None,
        }
    }
}

impl Compositor for OnYuna {
    fn connect(&mut self, socket: OwnedFd) {
        self.client = Some(self.server.connect(socket, ()));
    }

    fn round(&mut self) {
        let client = self.client.expect("connected");
        self.server.readable(client, &mut self.state);
        self.server.flush(&mut self.state);
    }

    fn tell_scale(&mut self) {
        let surface = self.state.surface.expect("a surface");
        self.server
            .tell(
                surface,
                wl_surface::Event::PreferredBufferScale { factor: 2 },
            )
            .expect("sent");
    }

    fn handled(&self) -> u32 {
        self.state.handled
    }
}
