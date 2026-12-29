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
    #[inline]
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

impl Message {
    /// A message that leaves its object as it is.
    pub(crate) const fn new(name: &'static str, since: u32, arguments: &'static [Kind]) -> Self {
        Self {
            name,
            since,
            destructor: false,
            arguments,
        }
    }

    /// A message that ends its object.
    pub(crate) const fn destructor(
        name: &'static str,
        since: u32,
        arguments: &'static [Kind],
    ) -> Self {
        Self {
            name,
            since,
            destructor: true,
            arguments,
        }
    }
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

impl Kind {
    pub(crate) const fn object(interface: &'static Interface) -> Self {
        Self::Object {
            nullable: false,
            interface: Some(interface),
        }
    }

    pub(crate) const fn object_or_none(interface: &'static Interface) -> Self {
        Self::Object {
            nullable: true,
            interface: Some(interface),
        }
    }

    pub(crate) const fn new_object(interface: &'static Interface) -> Self {
        Self::NewObject {
            interface: Some(interface),
        }
    }
}
