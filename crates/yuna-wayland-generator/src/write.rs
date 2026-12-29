//! The Rust code of a protocol.
//!
//! It is written plainly, and `rustfmt` lays it out.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

use crate::model::{Argument, Entry, Enumeration, Interface, Kind, Message, Protocol};
use crate::names::{camel, capitals, plain};
use crate::references::{check_references, find};

/// The one request that makes an object whose interface the protocol does not name. Yuna's wire reads it itself.
const BIND: (&str, &str) = ("wl_registry", "bind");

/// The names that an interface's module uses, which none of its enumerations may take.
const TAKEN: [&str; 12] = [
    "Request",
    "Event",
    "Option",
    "Some",
    "None",
    "Result",
    "Ok",
    "Err",
    "FnOnce",
    "INTERFACE",
    "PLACE",
    "Self_",
];

/// What the code of an event calls, a name that none of its arguments may take.
const SEND: &str = "send_as";

/// Why a protocol has no code, in words: a name that is missing or taken twice, or a message that Yuna's wire does not
/// carry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unwritable(pub String);

impl std::fmt::Display for Unwritable {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str(&self.0)
    }
}

impl std::error::Error for Unwritable {}

/// The code of a protocol, not laid out. `others`: the protocols whose interfaces it names, each a module beside
/// its own.
///
/// # Errors
///
/// Where the protocol names what is nowhere, or two names of its own are one in Rust.
pub fn write(protocol: &Protocol, others: &[&Protocol]) -> Result<String, Unwritable> {
    check_references(protocol, others).map_err(Unwritable)?;
    let writer = Writer { protocol, others };
    let mut code = String::new();
    writer.protocol(&mut code)?;
    Ok(code)
}

/// Writes in a text, which never fails.
macro_rules! put {
    ($code:expr, $($what:tt)*) => {
        writeln!($code, $($what)*).expect("a text takes everything")
    };
}

struct Writer<'p> {
    protocol: &'p Protocol,
    others: &'p [&'p Protocol],
}

impl Writer<'_> {
    fn protocol(&self, code: &mut String) -> Result<(), Unwritable> {
        let name = &self.protocol.name;
        put!(code, "//! The messages of `{name}`.");
        put!(code, "//!");
        put!(
            code,
            "//! Written by `crates/yuna-wayland-generator` from the protocol's official description: change the"
        );
        put!(code, "//! generator, never this file.");
        put!(code, "//");
        put!(code, "// The description, whose words are repeated here:");
        put!(code, "//");
        for line in self.protocol.copyright.trim().lines() {
            put!(code, "{}", format!("// {}", line.trim()).trim_end());
        }
        put!(code, "\nuse crate::wire;\n");

        let interfaces = &self.protocol.interfaces;
        let modules = interfaces.iter().map(|it| plain(&it.name));
        // The name that the code gives to the messages' own module.
        distinct("interface", modules.chain(["wire".to_owned()]))?;
        put!(code, "/// Every interface of the protocol, in its order.");
        put!(
            code,
            "pub static INTERFACES: [wire::Interface; {}] = [",
            interfaces.len()
        );
        // By their places: an interface names others, and itself, which only a static may.
        for interface in interfaces {
            self.data(interface, code)?;
        }
        put!(code, "];");
        for (place, interface) in interfaces.iter().enumerate() {
            self.interface(place, interface, code)?;
        }
        Ok(())
    }

    /// An interface's messages, as data.
    fn data(&self, interface: &Interface, code: &mut String) -> Result<(), Unwritable> {
        let Interface { name, version, .. } = interface;
        put!(
            code,
            "wire::Interface {{ name: \"{name}\", version: {version},"
        );
        for (of, messages) in [
            ("requests", &interface.requests),
            ("events", &interface.events),
        ] {
            put!(code, "{of}: &[");
            for message in messages {
                let untyped = |it: &Argument| it.kind == Kind::NewObject { interface: None };
                let is_bind = of == "requests" && (&**name, &*message.name) == BIND;
                if message.arguments.iter().any(untyped) && !is_bind {
                    let fault = format!("{name}.{} makes an object of no interface", message.name);
                    return Err(Unwritable(fault));
                }
                let make = if message.destructor {
                    "destructor"
                } else {
                    "new"
                };
                let arguments: Vec<_> = message
                    .arguments
                    .iter()
                    .map(|argument| self.kind(&argument.kind))
                    .collect();
                put!(
                    code,
                    "wire::Message::{make}(\"{}\", {}, &[{}]),",
                    message.name,
                    message.since,
                    arguments.join(", ")
                );
            }
            put!(code, "],");
        }
        put!(code, "}},");
        Ok(())
    }

    /// An interface's module, with its types.
    fn interface(
        &self,
        place: usize,
        interface: &Interface,
        code: &mut String,
    ) -> Result<(), Unwritable> {
        let name = &interface.name;
        let types = interface.enumerations.iter().map(|it| camel(&it.name));
        let taken = TAKEN.iter().map(|&name| name.to_owned());
        distinct("enumeration", types.chain(taken))?;

        put!(
            code,
            "\n/// `{name}`: {}",
            said(&interface.summary, "an interface")
        );
        put!(code, "pub mod {} {{", plain(name));
        put!(code, "use super::wire;\n");
        put!(
            code,
            "/// Its place among [`INTERFACES`](super::INTERFACES)."
        );
        put!(code, "pub(crate) const PLACE: usize = {place};\n");
        put!(code, "/// Its messages, as data.");
        put!(
            code,
            "pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];"
        );

        if has_typed_requests(interface) {
            self.requests(interface, code)?;
        }
        if !interface.events.is_empty() {
            self.events(interface, code)?;
        }
        for enumeration in &interface.enumerations {
            self.enumeration(enumeration, code)?;
        }
        put!(code, "}}");
        Ok(())
    }

    /// The path of an interface's module from another's.
    fn module(&self, name: &str) -> String {
        let (protocol, _) = find(name, self.protocol, self.others).expect("checked at the start");
        if std::ptr::eq(protocol, self.protocol) {
            format!("super::{}", plain(name))
        } else {
            format!("super::super::{}::{}", plain(&protocol.name), plain(name))
        }
    }

    /// An argument as [`wire::Kind`] says it.
    fn kind(&self, kind: &Kind) -> String {
        // From the protocol's own module, whose table this is in.
        let of = |name: &str| {
            let module = self.module(name);
            let module = module
                .strip_prefix("super::")
                .expect("a path from a module");
            let table = module.strip_suffix(&plain(name)).expect("its last name");
            format!("&{table}INTERFACES[{module}::PLACE]")
        };
        match kind {
            Kind::Int => "wire::Kind::Int".to_owned(),
            Kind::Uint => "wire::Kind::Uint".to_owned(),
            Kind::Fixed => "wire::Kind::Fixed".to_owned(),
            Kind::Array => "wire::Kind::Array".to_owned(),
            Kind::Descriptor => "wire::Kind::Descriptor".to_owned(),
            Kind::Text { nullable } => format!("wire::Kind::Text {{ nullable: {nullable} }}"),
            Kind::Object {
                nullable,
                interface: None,
            } => format!("wire::Kind::Object {{ nullable: {nullable}, interface: None }}"),
            Kind::Object {
                nullable: false,
                interface: Some(interface),
            } => format!("wire::Kind::object({})", of(interface)),
            Kind::Object {
                nullable: true,
                interface: Some(interface),
            } => format!("wire::Kind::object_or_none({})", of(interface)),
            Kind::NewObject {
                interface: Some(interface),
            } => format!("wire::Kind::new_object({})", of(interface)),
            // As it goes on the wire: the interface's name, its version, and the object.
            Kind::NewObject { interface: None } => "wire::Kind::Text { nullable: false }, \
                 wire::Kind::Uint, wire::Kind::NewObject { interface: None }"
                .to_owned(),
        }
    }

    fn requests(&self, interface: &Interface, code: &mut String) -> Result<(), Unwritable> {
        put!(code, "\n/// What a client asks of a `{}`.", interface.name);
        put!(code, "#[derive(Debug)]");
        let borrows = borrows(&interface.requests, &[]);
        self.messages("Request", borrows, "OwnedFd", &interface.requests, code)?;

        let (life, named) = if borrows {
            ("<'a>", "<'a>")
        } else {
            ("<'a>", "")
        };
        put!(
            code,
            "\nimpl{life} wire::TypedRequest<'a> for Request{named} {{"
        );
        put!(
            code,
            "const INTERFACE: &'static wire::Interface = INTERFACE;\n"
        );
        let carries = interface.requests.iter().any(|it| !it.arguments.is_empty());
        let values = if carries { "values" } else { "_" };
        put!(
            code,
            "fn read(opcode: u16, {values}: &mut wire::Values<'a>) -> Option<Self> {{"
        );
        put!(code, "Some(match opcode {{");
        for (opcode, message) in interface.requests.iter().enumerate() {
            put!(code, "{opcode} => Self::{}", camel(&message.name));
            if !message.arguments.is_empty() {
                put!(code, "{{");
                for argument in &message.arguments {
                    let read = match &argument.kind {
                        Kind::Int => "int",
                        Kind::Uint => "uint",
                        Kind::Fixed => "fixed",
                        Kind::Text { nullable: false } => "text",
                        Kind::Text { nullable: true } => "text_or_none",
                        Kind::Object {
                            nullable: false, ..
                        } => "object",
                        Kind::Object { nullable: true, .. } => "object_or_none",
                        Kind::NewObject { .. } => "new_object",
                        Kind::Array => "array",
                        Kind::Descriptor => "descriptor",
                    };
                    put!(code, "{}: values.{read}()?,", plain(&argument.name));
                }
                put!(code, "}}");
            }
            put!(code, ",");
        }
        put!(code, "_ => return None,\n}})\n}}\n}}");
        Ok(())
    }

    fn events(&self, interface: &Interface, code: &mut String) -> Result<(), Unwritable> {
        put!(code, "\n/// What a `{}` tells its client.", interface.name);
        put!(code, "#[derive(Clone, Copy, Debug)]");
        let borrows = borrows(&interface.events, &[Kind::Descriptor]);
        self.messages("Event", borrows, "BorrowedFd<'a>", &interface.events, code)?;

        let life = if borrows { "<'_>" } else { "" };
        put!(code, "\nimpl wire::TypedEvent for Event{life} {{");
        put!(
            code,
            "const INTERFACE: &'static wire::Interface = INTERFACE;\n"
        );
        put!(
            code,
            "fn write<T>(&self, {SEND}: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {{"
        );
        put!(code, "match *self {{");
        for (opcode, message) in interface.events.iter().enumerate() {
            let fields = pattern(message);
            let mut arguments = Vec::new();
            for argument in &message.arguments {
                let name = plain(&argument.name);
                if name == SEND {
                    let fault = format!("{}.{}: `{name}`", interface.name, message.name);
                    return Err(Unwritable(format!(
                        "{fault} is a name of the generator's own"
                    )));
                }
                arguments.push(sent(&argument.kind, &name));
            }
            put!(
                code,
                "Self::{}{fields} => {SEND}({opcode}, &[{}]),",
                camel(&message.name),
                arguments.join(", ")
            );
        }
        put!(code, "}}\n}}\n}}");
        Ok(())
    }

    /// The type of an interface's requests or events, a variant each.
    fn messages(
        &self,
        name: &str,
        borrows: bool,
        descriptor: &str,
        messages: &[Message],
        code: &mut String,
    ) -> Result<(), Unwritable> {
        distinct("message", messages.iter().map(|it| camel(&it.name)))?;
        put!(
            code,
            "pub enum {name}{} {{",
            if borrows { "<'a>" } else { "" }
        );
        for message in messages {
            let fallback = format!("`{}`.", message.name);
            put!(code, "/// {}", said(&message.summary, &fallback));
            let mut notes = Vec::new();
            if message.destructor {
                notes.push("It ends its object.".to_owned());
            }
            notes.extend(versions(message.since, message.deprecated_since));
            if !notes.is_empty() {
                put!(code, "///\n/// {}", notes.join(" "));
            }
            put!(code, "{}", camel(&message.name));
            if !message.arguments.is_empty() {
                distinct(
                    "argument",
                    message.arguments.iter().map(|it| plain(&it.name)),
                )?;
                put!(code, "{{");
                for argument in &message.arguments {
                    self.field(argument, descriptor, code);
                }
                put!(code, "}}");
            }
            put!(code, ",");
        }
        put!(code, "}}");
        Ok(())
    }

    fn field(&self, argument: &Argument, descriptor: &str, code: &mut String) {
        let fallback = format!("Its `{}`.", argument.name);
        put!(code, "/// {}", said(&argument.summary, &fallback));
        let what = match (&argument.kind, &argument.enumeration) {
            (
                Kind::Object {
                    interface: Some(interface),
                    ..
                },
                _,
            ) => Some(format!("A [`{interface}`]({}).", self.module(interface))),
            (
                Kind::NewObject {
                    interface: Some(interface),
                },
                _,
            ) => Some(format!(
                "A new [`{interface}`]({}).",
                self.module(interface)
            )),
            (_, Some((interface, name))) => {
                let of = camel(name);
                let path = format!("{}::{of}", self.module(interface));
                Some(format!("One of [`{interface}.{name}`]({path})."))
            }
            _ => None,
        };
        if let Some(what) = what {
            put!(code, "///\n/// {what}");
        }
        let written = match argument.kind {
            Kind::Int => "i32".to_owned(),
            Kind::Uint => "u32".to_owned(),
            Kind::Fixed => "wire::Fixed".to_owned(),
            Kind::Text { nullable: false } | Kind::Array => "&'a [u8]".to_owned(),
            Kind::Text { nullable: true } => "Option<&'a [u8]>".to_owned(),
            Kind::Object { nullable: true, .. } => "Option<wire::ObjectId>".to_owned(),
            Kind::Object { .. } | Kind::NewObject { .. } => "wire::ObjectId".to_owned(),
            Kind::Descriptor => format!("std::os::fd::{descriptor}"),
        };
        put!(code, "{}: {written},", plain(&argument.name));
    }

    fn enumeration(&self, enumeration: &Enumeration, code: &mut String) -> Result<(), Unwritable> {
        let name = camel(&enumeration.name);
        let fallback = format!("`{}`.", enumeration.name);
        put!(code, "\n/// {}", said(&enumeration.summary, &fallback));
        if enumeration.bitfield {
            bits(&name, enumeration, code)
        } else {
            values(&name, enumeration, code)
        }
    }
}

/// The type of a number that has one meaning at a time.
fn values(name: &str, enumeration: &Enumeration, code: &mut String) -> Result<(), Unwritable> {
    distinct(
        "entry",
        enumeration.entries.iter().map(|it| camel(&it.name)),
    )?;
    put!(code, "#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]");
    put!(code, "#[repr(u32)]");
    put!(code, "pub enum {name} {{");
    for entry in &enumeration.entries {
        document(entry, code);
        put!(code, "{} = {},", camel(&entry.name), entry.value);
    }
    put!(code, "}}\n\nimpl {name} {{");
    put!(
        code,
        "/// The meaning of `raw` for an object of this version. `raw` itself if it has none there."
    );
    put!(
        code,
        "pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {{"
    );
    put!(code, "Ok(match (raw, version) {{");
    for entry in &enumeration.entries {
        let versions = match entry.since {
            1 => "_".to_owned(),
            since => format!("{since}.."),
        };
        put!(
            code,
            "({}, {versions}) => Self::{},",
            entry.value,
            camel(&entry.name)
        );
    }
    put!(code, "_ => return Err(raw),\n}})\n}}\n}}");
    Ok(())
}

/// The type of a number that has several meanings at once.
fn bits(name: &str, enumeration: &Enumeration, code: &mut String) -> Result<(), Unwritable> {
    distinct(
        "entry",
        enumeration.entries.iter().map(|it| capitals(&it.name)),
    )?;
    put!(code, "#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]");
    put!(code, "pub struct {name}(u32);");
    put!(code, "\nimpl {name} {{");
    for entry in &enumeration.entries {
        document(entry, code);
        put!(
            code,
            "pub const {}: Self = Self({});",
            capitals(&entry.name),
            entry.value
        );
    }
    put!(
        code,
        "\n/// The meanings of `raw` for an object of this version. `raw` itself if a part of it has none there."
    );
    put!(
        code,
        "pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {{"
    );
    // The bits that each version adds.
    let mut added = BTreeMap::new();
    for entry in &enumeration.entries {
        *added.entry(entry.since).or_insert(0) |= entry.value;
    }
    let added: Vec<_> = added
        .into_iter()
        .map(|(since, bits)| format!("({since}, {bits:#x})"))
        .collect();
    put!(
        code,
        "if wire::is_known(raw, version, &[{}]) {{ Ok(Self(raw)) }} else {{ Err(raw) }}\n}}",
        added.join(", ")
    );
    put!(code, "\n/// The number that goes on the wire.");
    put!(code, "pub const fn to_wire(self) -> u32 {{ self.0 }}");
    put!(
        code,
        "\n/// Whether every meaning of `other` is among these."
    );
    put!(
        code,
        "pub const fn contains(self, other: Self) -> bool {{ self.0 & other.0 == other.0 }}"
    );
    put!(code, "\n/// These meanings and those of `other`.");
    put!(
        code,
        "pub const fn with(self, other: Self) -> Self {{ Self(self.0 | other.0) }}\n}}"
    );
    Ok(())
}

fn document(entry: &Entry, code: &mut String) {
    let fallback = format!("`{}`.", entry.name);
    put!(code, "/// {}", said(&entry.summary, &fallback));
    if let Some(notes) = versions(entry.since, entry.deprecated_since) {
        put!(code, "///\n/// {notes}");
    }
}

/// The code that the tests share: every message of `protocols`, between its type and its arguments in a row, and
/// every enumeration. Not laid out. Each of `protocols` is one that [`write()`] takes.
pub fn write_test(protocols: &[&Protocol]) -> String {
    let mut code = String::new();
    put!(
        code,
        "//! Every message of the protocols that Yuna has the code of, between its type and its arguments in a"
    );
    put!(
        code,
        "//! row, and every enumeration: what the tests compare."
    );
    put!(code, "//!");
    put!(
        code,
        "//! Written by `crates/yuna-wayland-generator`: change the generator, never this file.\n"
    );
    put!(code, "use yuna_wayland::protocol;");
    put!(
        code,
        "use yuna_wayland::wire::{{Argument, NotSent, ObjectId, Received, Request, Sent, Server}};\n"
    );

    put!(
        code,
        "/// Reads a request as its type, and gives its arguments in the protocol's order. Whether it has a type."
    );
    put!(
        code,
        "pub fn read(request: Request<'_>, mut each: impl FnMut(Received<'_>)) -> bool {{"
    );
    put!(code, "match request.interface.name {{");
    for (path, interface) in modules(protocols) {
        if !has_typed_requests(interface) {
            continue;
        }
        put!(
            code,
            "\"{}\" => match request.read().expect(\"a request of its type\") {{",
            interface.name
        );
        for message in &interface.requests {
            put!(
                code,
                "{path}::Request::{}{} => {{",
                camel(&message.name),
                pattern(message)
            );
            for argument in &message.arguments {
                put!(
                    code,
                    "each({});",
                    given(&argument.kind, &plain(&argument.name))
                );
            }
            put!(code, "}}");
        }
        put!(code, "}},");
    }
    put!(code, "_ => return false,\n}}\ntrue\n}}\n");

    put!(
        code,
        "/// Sends an event, made as its type from its arguments in the protocol's order."
    );
    put!(
        code,
        "pub fn tell<C>(server: &mut Server<C>, object: ObjectId, event: (&str, u16), arguments: &[Sent<'_>]) -> Result<(), NotSent> {{"
    );
    put!(code, "match (event, arguments) {{");
    for (path, interface) in modules(protocols) {
        for (opcode, message) in interface.events.iter().enumerate() {
            let given: Vec<_> = message
                .arguments
                .iter()
                .map(|argument| given(&argument.kind, &plain(&argument.name)))
                .collect();
            // What the pattern borrows, the event holds.
            let fields: Vec<_> = message
                .arguments
                .iter()
                .map(|argument| match argument.kind {
                    Kind::Text { nullable: false } | Kind::Array => plain(&argument.name),
                    _ => format!("{0}: *{0}", plain(&argument.name)),
                })
                .collect();
            let fields = if fields.is_empty() {
                String::new()
            } else {
                format!("{{ {} }}", fields.join(", "))
            };
            put!(
                code,
                "((\"{}\", {opcode}), [{}]) => server.tell(object, {path}::Event::{}{fields}),",
                interface.name,
                given.join(", "),
                camel(&message.name)
            );
        }
    }
    put!(
        code,
        "_ => panic!(\"no such event: {{event:?}}, {{arguments:?}}\"),\n}}\n}}\n"
    );

    put!(
        code,
        "/// What a number means, as the number of the meaning found."
    );
    put!(code, "pub type Reads = fn(u32, u32) -> Result<u32, u32>;\n");
    put!(
        code,
        "/// Every enumeration: its interface, its name, and what reads it."
    );
    put!(code, "pub const ENUMERATIONS: &[(&str, &str, Reads)] = &[");
    for (path, interface) in modules(protocols) {
        for enumeration in &interface.enumerations {
            let number = if enumeration.bitfield {
                "it.to_wire()"
            } else {
                "it as u32"
            };
            put!(
                code,
                "(\"{}\", \"{}\", |raw, version| {path}::{}::from_wire(raw, version).map(|it| {number})),",
                interface.name,
                enumeration.name,
                camel(&enumeration.name)
            );
        }
    }
    put!(code, "];");
    code
}

/// Every interface, with its module's path from outside the crate.
fn modules<'p>(protocols: &[&'p Protocol]) -> impl Iterator<Item = (String, &'p Interface)> {
    protocols.iter().flat_map(|protocol| {
        let of = plain(&protocol.name);
        let interfaces = protocol.interfaces.iter();
        interfaces.map(move |it| (format!("protocol::{of}::{}", plain(&it.name)), it))
    })
}

/// Whether an interface's requests are written as a type. `wl_registry`'s are not: no object is there to give when
/// Yuna's wire reads its only one.
fn has_typed_requests(interface: &Interface) -> bool {
    !interface.requests.is_empty() && interface.name != BIND.0
}

/// Whether messages hold something borrowed: a text, an array, or one of `others`.
fn borrows(messages: &[Message], others: &[Kind]) -> bool {
    let mut arguments = messages.iter().flat_map(|message| &message.arguments);
    arguments
        .any(|it| matches!(it.kind, Kind::Text { .. } | Kind::Array) || others.contains(&it.kind))
}

/// The fields of a message, each given its own name.
fn pattern(message: &Message) -> String {
    if message.arguments.is_empty() {
        return String::new();
    }
    let names: Vec<_> = message.arguments.iter().map(|it| plain(&it.name)).collect();
    format!("{{ {} }}", names.join(", "))
}

/// A value as an argument in a row, or the pattern that takes it from there.
fn given(kind: &Kind, name: &str) -> String {
    sent(kind, name).replace("wire::", "")
}

/// A value as an argument that is written.
fn sent(kind: &Kind, name: &str) -> String {
    match kind {
        Kind::Int => format!("wire::Argument::Int({name})"),
        Kind::Uint => format!("wire::Argument::Uint({name})"),
        Kind::Fixed => format!("wire::Argument::Fixed({name})"),
        Kind::Text { nullable: false } => format!("wire::Argument::Text(Some({name}))"),
        Kind::Text { nullable: true } => format!("wire::Argument::Text({name})"),
        Kind::Object {
            nullable: false, ..
        } => format!("wire::Argument::Object(Some({name}))"),
        Kind::Object { nullable: true, .. } => format!("wire::Argument::Object({name})"),
        Kind::NewObject { .. } => format!("wire::Argument::NewObject({name})"),
        Kind::Array => format!("wire::Argument::Array({name})"),
        Kind::Descriptor => format!("wire::Argument::Descriptor({name})"),
    }
}

/// The versions that have something, unless all do.
fn versions(since: u32, deprecated_since: Option<u32>) -> Option<String> {
    let mut notes = Vec::new();
    if since > 1 {
        notes.push(format!("Since version {since}."));
    }
    if let Some(version) = deprecated_since {
        notes.push(format!("Advised against since version {version}."));
    }
    (!notes.is_empty()).then(|| notes.join(" "))
}

/// A summary as documentation, or `fallback` where the protocol says nothing: what its characters would mean there is
/// taken from them.
fn said(summary: &str, fallback: &str) -> String {
    if summary.is_empty() {
        return fallback.to_owned();
    }
    let mut said = String::new();
    for character in summary.chars() {
        if matches!(character, '\\' | '`' | '*' | '[' | ']' | '<' | '>') {
            said.push('\\');
        }
        said.push(character);
    }
    said
}

/// Refuses two of one name, once written in Rust.
fn distinct(what: &str, names: impl Iterator<Item = String>) -> Result<(), Unwritable> {
    let mut known = HashSet::new();
    for name in names {
        if let Some(name) = known.replace(name) {
            return Err(Unwritable(format!(
                "two of `{what}` would be named `{name}`"
            )));
        }
    }
    Ok(())
}
