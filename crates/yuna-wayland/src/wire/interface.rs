//! What a protocol says of its messages, as data: the reader and the writer follow it.

/// The kind of an object: its name and its messages, by their numbers.
#[derive(Debug)]
pub struct Interface {
    /// Its name in the protocol, such as `wl_surface`.
    pub name: &'static str,
    /// The latest version described here.
    pub version: u32,
    /// What a client may ask of the object.
    pub requests: &'static [Message],
    /// What the object tells its client.
    pub events: &'static [Message],
}

impl Interface {
    /// Whether both describe the same kind of object. Two descriptions of one name do.
    pub fn is(&self, other: &Self) -> bool {
        std::ptr::eq(self, other) || self.name == other.name
    }

    /// The version closest to `version` that an object of this kind may have.
    pub(crate) fn nearest(&self, version: u32) -> u32 {
        version.min(self.version).max(1)
    }
}

/// A request or an event.
#[derive(Debug)]
pub struct Message {
    /// Its name in the protocol, such as `attach`.
    pub name: &'static str,
    /// The first version of its interface that has it.
    pub since: u32,
    /// Whether its object ends with it.
    pub destructor: bool,
    /// What it carries, in order.
    pub arguments: &'static [Kind],
}

/// What one argument of a message is.
///
/// A new object whose interface the protocol does not name, `wl_registry.bind`'s, is written by the
/// protocol's files as one argument and carried as three: a string, a number, then [`Kind::NewObject`]
/// with no interface. They are listed as the three.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// A signed number.
    Int,
    /// A number.
    Uint,
    /// A fractional number.
    Fixed,
    /// A text.
    Text {
        /// Whether it may be absent.
        nullable: bool,
    },
    /// An object that exists.
    Object {
        /// Whether it may be absent.
        nullable: bool,
        /// Its interface, where the protocol names one.
        interface: Option<&'static Interface>,
    },
    /// An object that the message makes.
    NewObject {
        /// Its interface, where the protocol names one.
        interface: Option<&'static Interface>,
    },
    /// Bytes.
    Array,
    /// A file descriptor, carried beside the bytes.
    Descriptor,
}

/// The object 1 of every client, which it has from its connection.
pub const WL_DISPLAY: Interface = Interface {
    name: "wl_display",
    version: 1,
    requests: &[
        Message {
            name: "sync",
            since: 1,
            destructor: false,
            arguments: &[Kind::NewObject {
                interface: Some(&WL_CALLBACK),
            }],
        },
        Message {
            name: "get_registry",
            since: 1,
            destructor: false,
            arguments: &[Kind::NewObject {
                interface: Some(&WL_REGISTRY),
            }],
        },
    ],
    events: &[
        Message {
            name: "error",
            since: 1,
            destructor: false,
            arguments: &[
                Kind::Object {
                    nullable: false,
                    interface: None,
                },
                Kind::Uint,
                Kind::Text { nullable: false },
            ],
        },
        Message {
            name: "delete_id",
            since: 1,
            destructor: false,
            arguments: &[Kind::Uint],
        },
    ],
};

/// The list of the globals, which tells its client of each as it comes and goes.
pub const WL_REGISTRY: Interface = Interface {
    name: "wl_registry",
    version: 1,
    requests: &[Message {
        name: "bind",
        since: 1,
        destructor: false,
        arguments: &[
            Kind::Uint,
            Kind::Text { nullable: false },
            Kind::Uint,
            Kind::NewObject { interface: None },
        ],
    }],
    events: &[
        Message {
            name: "global",
            since: 1,
            destructor: false,
            arguments: &[Kind::Uint, Kind::Text { nullable: false }, Kind::Uint],
        },
        Message {
            name: "global_remove",
            since: 1,
            destructor: false,
            arguments: &[Kind::Uint],
        },
    ],
};

/// What tells a client that something it asked about is done.
pub const WL_CALLBACK: Interface = Interface {
    name: "wl_callback",
    version: 1,
    requests: &[],
    events: &[Message {
        name: "done",
        since: 1,
        destructor: true,
        arguments: &[Kind::Uint],
    }],
};
