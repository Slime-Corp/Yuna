//! On Yuna's own wire.

use std::os::fd::OwnedFd;

use yuna_wayland::wire::{
    Argument, ClientId, Ended, GlobalId, Handler, Interface, Kind, Message, ObjectId, Request,
    Server, WL_CALLBACK,
};

use crate::{Compositor, VERSION};

const fn message(name: &'static str, since: u32, arguments: &'static [Kind]) -> Message {
    Message {
        name,
        since,
        destructor: false,
        arguments,
    }
}

/// `wl_compositor` and `wl_surface`, their first requests alone.
static WL_COMPOSITOR: Interface = Interface {
    name: "wl_compositor",
    version: VERSION,
    requests: &[message(
        "create_surface",
        1,
        &[Kind::NewObject {
            interface: Some(&WL_SURFACE),
        }],
    )],
    events: &[],
};

static WL_SURFACE: Interface = Interface {
    name: "wl_surface",
    version: VERSION,
    requests: &[
        message("destroy", 1, &[]),
        message("attach", 1, &[]),
        message("damage", 1, &[Kind::Int, Kind::Int, Kind::Int, Kind::Int]),
        message(
            "frame",
            1,
            &[Kind::NewObject {
                interface: Some(&WL_CALLBACK),
            }],
        ),
    ],
    events: &[
        message("enter", 1, &[]),
        message("leave", 1, &[]),
        message("preferred_buffer_scale", 6, &[Kind::Int]),
    ],
};

#[derive(Default)]
struct State {
    surface: Option<ObjectId>,
    handled: u32,
}

impl Handler<()> for State {
    fn request(&mut self, server: &mut Server<()>, request: Request<'_>) {
        const DAMAGE: u16 = 2;
        let (interface, opcode) = (request.interface, request.opcode);
        let mut arguments = request.into_arguments();
        if interface.is(&WL_COMPOSITOR) {
            if let Some(Argument::NewObject(surface)) = arguments.next() {
                self.surface = Some(surface);
            }
        } else if opcode == DAMAGE {
            std::hint::black_box(arguments.count());
            self.handled += 1;
        } else if let Some(Argument::NewObject(callback)) = arguments.next() {
            self.handled += 1;
            server
                .send(callback, 0, &[Argument::Uint(self.handled)])
                .expect("sent");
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
        server.offer(&WL_COMPOSITOR, VERSION, |()| true);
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
            .send(surface, 2, &[Argument::Int(2)])
            .expect("sent");
    }

    fn handled(&self) -> u32 {
        self.state.handled
    }
}
