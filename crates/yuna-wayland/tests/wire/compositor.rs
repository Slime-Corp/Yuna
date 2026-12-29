//! A compositor that offers one global with every kind of argument, and notes what it is told.

use std::os::fd::OwnedFd;

use yuna_wayland::wire::{
    Argument, ClientId, Ended, GlobalId, Handler, Interface, Kind, Message, NotSent, ObjectId,
    Received, Request, Server,
};

use crate::client::{RawClient, bind, get_registry};
use crate::typed;

const fn request(name: &'static str, since: u32, arguments: &'static [Kind]) -> Message {
    Message {
        name,
        since,
        destructor: false,
        arguments,
    }
}

/// An interface of the tests' own: a request and an event for each kind of argument.
pub static THING: Interface = Interface {
    name: "test_thing",
    version: 3,
    requests: &[
        Message {
            name: "destroy",
            since: 1,
            destructor: true,
            arguments: &[],
        },
        request(
            "say",
            1,
            &[
                Kind::Int,
                Kind::Uint,
                Kind::Fixed,
                Kind::Text { nullable: false },
                Kind::Text { nullable: true },
                Kind::Array,
            ],
        ),
        request(
            "make",
            1,
            &[Kind::NewObject {
                interface: Some(&THING),
            }],
        ),
        request(
            "join",
            1,
            &[Kind::Object {
                nullable: false,
                interface: Some(&THING),
            }],
        ),
        request(
            "join_any",
            1,
            &[Kind::Object {
                nullable: true,
                interface: None,
            }],
        ),
        request("give", 1, &[Kind::Descriptor, Kind::Uint]),
        request("late", 3, &[]),
        request("work", 1, &[]),
        request(
            "make_beside",
            1,
            &[
                Kind::NewObject {
                    interface: Some(&THING),
                },
                Kind::Object {
                    nullable: false,
                    interface: Some(&THING),
                },
            ],
        ),
        request(
            "make_two",
            1,
            &[
                Kind::NewObject {
                    interface: Some(&THING),
                },
                Kind::NewObject {
                    interface: Some(&THING),
                },
            ],
        ),
        request("give_two", 1, &[Kind::Descriptor, Kind::Descriptor]),
    ],
    events: &[
        request(
            "said",
            1,
            &[
                Kind::Int,
                Kind::Uint,
                Kind::Fixed,
                Kind::Text { nullable: false },
                Kind::Text { nullable: true },
                Kind::Array,
            ],
        ),
        request("given", 1, &[Kind::Descriptor]),
        request("tick", 1, &[Kind::Uint]),
        request("text", 1, &[Kind::Text { nullable: false }]),
        request("late", 3, &[]),
        request(
            "made",
            1,
            &[Kind::NewObject {
                interface: Some(&THING),
            }],
        ),
        request(
            "joined",
            1,
            &[Kind::Object {
                nullable: true,
                interface: Some(&THING),
            }],
        ),
    ],
};

pub const DESTROY: u16 = 0;
pub const SAY: u16 = 1;
pub const MAKE: u16 = 2;
pub const JOIN: u16 = 3;
pub const JOIN_ANY: u16 = 4;
pub const GIVE: u16 = 5;
pub const LATE: u16 = 6;
pub const WORK: u16 = 7;
pub const MAKE_BESIDE: u16 = 8;
pub const MAKE_TWO: u16 = 9;
pub const GIVE_TWO: u16 = 10;

pub const SAID: u16 = 0;
pub const GIVEN: u16 = 1;
pub const TICK: u16 = 2;
pub const TEXT: u16 = 3;
pub const EVENT_LATE: u16 = 4;
pub const MADE: u16 = 5;
pub const JOINED: u16 = 6;

/// The number of the registry of a client that [`Compositor::join`] made, and of its thing.
pub const REGISTRY: u32 = 2;
pub const THING_NUMBER: u32 = 3;
/// The next number that this client may use.
pub const NEXT: u32 = 4;

/// The bytes of events that a client may leave unread, Yuna's own limit.
pub const UNREAD_LIMIT: usize = 1 << 20;

/// What the compositor knows of a client.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Trust {
    Any,
    Trusted,
}

#[derive(Default)]
pub struct Notes {
    /// Each request: its object's number, its name, its arguments in words.
    pub requests: Vec<(u32, &'static str, Vec<String>)>,
    pub things: Vec<ObjectId>,
    pub descriptors: Vec<OwnedFd>,
    pub destroyed: Vec<ObjectId>,
    pub full: Vec<ClientId>,
    pub ended: Vec<(ClientId, Ended)>,
    /// The error that the next request gets, with its object if it is not the request's own.
    pub refuse_next: Option<(Option<ObjectId>, u32, String)>,
}

impl Handler<Trust> for Notes {
    fn request(&mut self, server: &mut Server<Trust>, request: Request<'_>) {
        let (object, name) = (request.object, request.message().name);
        let mut said = Vec::new();
        let mut note = |argument: Received<'_>| {
            said.push(match argument {
                Argument::Text(text) => format!("{:?}", text.map(String::from_utf8_lossy)),
                Argument::Object(object) => format!("{:?}", object.map(ObjectId::number)),
                Argument::NewObject(object) => {
                    self.things.push(object);
                    object.number().to_string()
                }
                Argument::Descriptor(descriptor) => {
                    self.descriptors.push(descriptor);
                    "a descriptor".to_owned()
                }
                Argument::Int(number) => number.to_string(),
                Argument::Uint(number) => number.to_string(),
                Argument::Fixed(number) => f64::from(number).to_string(),
                Argument::Array(array) => format!("{array:?}"),
            });
        };
        if request.interface.is(&THING) {
            request.into_arguments().for_each(note);
        } else {
            assert!(typed::read(request, &mut note), "{name} has no type");
        }
        self.requests.push((object.number(), name, said));
        if let Some((other, code, message)) = self.refuse_next.take() {
            server.error(other.unwrap_or(object), code, &message);
        }
    }

    fn bound(&mut self, _: &mut Server<Trust>, _: GlobalId, object: ObjectId) {
        self.things.push(object);
    }

    fn destroyed(&mut self, _: &mut Server<Trust>, object: ObjectId, _: &'static Interface) {
        self.destroyed.push(object);
    }

    fn full(&mut self, _: &mut Server<Trust>, client: ClientId) {
        self.full.push(client);
    }

    fn ended(&mut self, _: &mut Server<Trust>, client: ClientId, _: Trust, reason: Ended) {
        self.ended.push((client, reason));
    }
}

pub struct Compositor {
    pub server: Server<Trust>,
    pub notes: Notes,
    pub global: GlobalId,
}

impl Compositor {
    pub fn new() -> Self {
        let mut server = Server::new(UNREAD_LIMIT);
        let global = server.offer(&THING, 3, |_| true);
        Self {
            server,
            notes: Notes::default(),
            global,
        }
    }

    pub fn connect(&mut self, trust: Trust) -> (RawClient, ClientId) {
        let (client, socket) = RawClient::pair();
        (client, self.server.connect(socket, trust))
    }

    /// A client that has a thing, of this version.
    pub fn join(&mut self, version: u32) -> (RawClient, ClientId, ObjectId) {
        let (mut client, id) = self.connect(Trust::Any);
        client.send(&get_registry(REGISTRY));
        let number = self.global.number();
        client.send(&bind(REGISTRY, number, "test_thing", version, THING_NUMBER));
        self.round();
        client.events();
        let thing = self.server.object_at(id, THING_NUMBER).expect("a thing");
        (client, id, thing)
    }

    /// One round of the loop: each client once, then the flush.
    pub fn round(&mut self) {
        let clients: Vec<_> = self.server.clients().collect();
        for client in clients {
            self.server.readable(client, &mut self.notes);
        }
        self.server.flush(&mut self.notes);
    }

    /// Rounds until every byte that this client sent is read.
    pub fn rounds_until_read(&mut self) {
        for _ in 0..64 {
            self.round();
        }
    }
}

pub fn tick(compositor: &mut Compositor, thing: ObjectId, number: u32) -> Result<(), NotSent> {
    let number = [Argument::Uint(number)];
    compositor.server.send(thing, TICK, &number)
}

/// Sends events until the client's socket is full. How many.
pub fn fill(compositor: &mut Compositor, thing: ObjectId) -> u32 {
    let mut sent = 0;
    while compositor.notes.full.is_empty() {
        for _ in 0..100 {
            tick(compositor, thing, sent).expect("room");
            sent += 1;
        }
        compositor.server.flush(&mut compositor.notes);
    }
    sent
}
