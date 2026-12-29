//! What a protocol's description says, once read.

/// A protocol: what one file describes.
#[derive(Clone, Debug)]
pub struct Protocol {
    /// Its name, such as `xdg_shell`.
    pub name: String,
    /// The licence of the description, whose words the code repeats.
    pub copyright: String,
    /// Its interfaces, in the file's order.
    pub interfaces: Vec<Interface>,
}

/// A kind of object.
#[derive(Clone, Debug)]
pub struct Interface {
    /// Its name, such as `wl_surface`.
    pub name: String,
    /// Its latest version.
    pub version: u32,
    /// What it is, in a few words.
    pub summary: String,
    /// What a client asks of it. The place of each is its number on the wire.
    pub requests: Vec<Message>,
    /// What it tells its client, in the same way.
    pub events: Vec<Message>,
    /// The meanings of its numbers.
    pub enumerations: Vec<Enumeration>,
}

/// A request or an event.
#[derive(Clone, Debug)]
pub struct Message {
    /// Its name, such as `attach`.
    pub name: String,
    /// The first version of its interface that has it.
    pub since: u32,
    /// The version that advises against it.
    pub deprecated_since: Option<u32>,
    /// Whether its object ends with it.
    pub destructor: bool,
    /// What it does, in a few words.
    pub summary: String,
    /// What it carries, in order.
    pub arguments: Vec<Argument>,
}

/// What a message carries.
#[derive(Clone, Debug)]
pub struct Argument {
    /// Its name, such as `buffer`.
    pub name: String,
    /// What it is on the wire.
    pub kind: Kind,
    /// What it means, in a few words.
    pub summary: String,
    /// For a number, the enumeration that says what it means: its interface, then its name.
    pub enumeration: Option<(String, String)>,
}

/// What an argument is on the wire.
#[derive(Clone, Debug, PartialEq, Eq)]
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
        interface: Option<String>,
    },
    /// An object that the message makes.
    NewObject {
        /// Its interface, where the protocol names one.
        interface: Option<String>,
    },
    /// Bytes.
    Array,
    /// A file descriptor.
    Descriptor,
}

/// The meanings of a number.
#[derive(Clone, Debug)]
pub struct Enumeration {
    /// Its name, such as `error`.
    pub name: String,
    /// Whether a number may hold several of them at once, each one a bit or more.
    pub bitfield: bool,
    /// What it is, in a few words.
    pub summary: String,
    /// The meanings, in the file's order. No two have one value.
    pub entries: Vec<Entry>,
}

/// One meaning of a number.
#[derive(Clone, Debug)]
pub struct Entry {
    /// Its name, such as `invalid_scale`.
    pub name: String,
    /// The number.
    pub value: u32,
    /// The first version of its interface that has it.
    pub since: u32,
    /// The version that advises against it.
    pub deprecated_since: Option<u32>,
    /// What it means, in a few words.
    pub summary: String,
}
