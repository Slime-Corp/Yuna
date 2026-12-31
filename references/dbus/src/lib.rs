//! Yuna's former client of D-Bus beside `uwui-dbus`, which took its place: what each reads of the same bytes, told in
//! the same words, so that the tests compare them.
//!
//! `uwui-dbus` was written from the former client. Where the two differ, it is on purpose. `tests/differences.rs` shows
//! these:
//!
//! - The former client reads one structure, `(so)`, and its fields as arguments, `so`, alike, since zbus parses both to the
//!   same type; uwui's tells them apart. Where Yuna reads one structure it asks for either, as [`Reading::of_uwui`]
//!   does, so that a program for which zbus writes the second is still read.
//! - uwui's refuses a header that breaks the rules it sends by: a name or a path that is none, a field that comes twice or
//!   of code 0, more than 64 KiB. The former client read them, and would not have sent them.
//! - uwui's leaves out the reply serial of a message that is no reply.
//! - A message that announces file descriptors is given by uwui's, without them; the former client dropped it, and its
//!   caller waited for ever.
//! - A message past 4 MiB is given by uwui's with its header alone; the former client's connection failed.
//! - When a stream can be followed no further, uwui's gives first the messages that came before; the former client lost
//!   those of the same read.
//! - uwui's refuses to write a string that holds a zero, for which a bus disconnects its sender.
//! - Arguments sent as one structure, `(ss)` for two strings, are no longer read as two.
//! - uwui's reads 262,144 values of a body at most: a node of an interface's tree that says it has more than some 87,000
//!   children is shown with none, and the walk says that something is left out.
//!
//! And these are tested in uwui's repository alone:
//!
//! - uwui's says all of its authentication at once, and asks for file descriptors, which it then refuses. The system
//!   closes them as they are read, which may wait: `yuna-mcp`'s buses let none through to Yuna.
//! - A bus that refuses `Hello` ends the connection, with its reason; the former client waited for ever.
//! - A write that fails is told only once what the bus had sent before it left is read.
//! - The user's bus is `XDG_RUNTIME_DIR`'s when `DBUS_SESSION_BUS_ADDRESS` is empty too. Of a list of addresses, each is
//!   tried, abstract sockets among them, and a malformed one refuses the list; the former client took the first path.

pub mod replaced;

use std::collections::BTreeMap;

use uwui_dbus::{FromBus, ObjectPath, Type, Variant};
use zbus::wire::{OwnedObjectPath, OwnedVariant, Variant as OldVariant};

/// A message as a client read it: its header, and its body as each of the types that Yuna asks of one, none where
/// the body is of another.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// Its header: its kind, its flags and its serial first.
    pub header: Vec<String>,
    /// Its reply serial.
    pub reply_serial: Option<u32>,
    /// Its body read as each type, by the type's signature.
    pub bodies: BTreeMap<&'static str, String>,
}

/// Adds to `$bodies` what `$message` gives for each signature, read by `$read` as `$type`.
macro_rules! bodies {
    ($($signature:literal => $read:expr;)*) => {{
        let mut bodies = BTreeMap::new();
        $(if let Some(value) = $read {
            bodies.insert($signature, value);
        })*
        bodies
    }};
}

/// `message`'s arguments as `T`, told as `Debug` tells them.
fn told<T: uwui_dbus::Arguments + FromBus + std::fmt::Debug>(
    message: &uwui_dbus::Message,
) -> Option<String> {
    message.body::<T>().ok().map(|value| format!("{value:?}"))
}

/// `message`'s one argument, told as `Debug` tells it.
fn one<T: Type + FromBus>(message: &uwui_dbus::Message) -> Option<T> {
    message.body::<(T,)>().ok().map(|(value,)| value)
}

/// `message`'s one structure, or its fields as arguments, as Yuna reads it.
fn structure<T: uwui_dbus::Arguments + FromBus>(message: &uwui_dbus::Message) -> Option<T> {
    one::<T>(message).or_else(|| message.body::<T>().ok())
}

fn references(list: Vec<(String, ObjectPath)>) -> String {
    let list = list.iter().map(|(name, path)| (name, path.as_str()));
    format!("{:?}", list.collect::<Vec<_>>())
}

fn old_references(list: Vec<(String, OwnedObjectPath)>) -> String {
    let list = list.iter().map(|(name, path)| (name, path.as_str()));
    format!("{:?}", list.collect::<Vec<_>>())
}

/// `variant`'s type and value, where its type is one that Yuna reads; its type alone elsewhere.
fn variant_told(variant: &Variant) -> String {
    let value = match variant.signature() {
        "s" => variant.get::<String>().map(|value| format!("{value:?}")),
        "b" => variant.get::<bool>().map(|value| format!("{value:?}")),
        "i" => variant.get::<i32>().map(|value| format!("{value:?}")),
        "u" => variant.get::<u32>().map(|value| format!("{value:?}")),
        "d" => variant.get::<f64>().map(|value| format!("{value:?}")),
        _ => None,
    };
    format!("{} {}", variant.signature(), value.unwrap_or_default())
}

fn old_variant_told(variant: &OldVariant<'_>) -> String {
    let value = match variant {
        OldVariant::Str(value) => format!("{:?}", value.as_str()),
        OldVariant::Bool(value) => format!("{value:?}"),
        OldVariant::I32(value) => format!("{value:?}"),
        OldVariant::U32(value) => format!("{value:?}"),
        OldVariant::F64(value) => format!("{value:?}"),
        _ => String::new(),
    };
    format!("{} {value}", variant.value_signature())
}

impl Reading {
    /// What `uwui-dbus` read.
    pub fn of_uwui(message: &uwui_dbus::Message) -> Reading {
        let m = message;
        Reading {
            header: vec![
                format!("{:?} {} {}", m.kind, m.flags, m.serial),
                format!("{:?} {:?} {:?}", m.path, m.interface, m.member),
                format!("{:?} {:?} {:?}", m.error_name, m.destination, m.sender),
            ],
            reply_serial: m.reply_serial,
            bodies: bodies! {
                "s" => told::<(String,)>(m);
                "u" => told::<(u32,)>(m);
                "i" => told::<(i32,)>(m);
                "b" => told::<(bool,)>(m);
                "au" => told::<(Vec<u32>,)>(m);
                "as" => told::<(Vec<String>,)>(m);
                "ss" => told::<(String, String)>(m);
                "sss" => told::<(String, String, String)>(m);
                "(iiii)" => structure::<(i32, i32, i32, i32)>(m).map(|value| format!("{value:?}"));
                "(so)" => structure::<(String, ObjectPath)>(m).map(|value| references(vec![value]));
                "a(so)" => one::<Vec<(String, ObjectPath)>>(m).map(references);
                "v" => one::<Variant>(m).map(|value| variant_told(&value));
                "a{sv}" => one::<std::collections::HashMap<String, Variant>>(m).map(|values| {
                    let values = values.iter().map(|(name, value)| (name, variant_told(value)));
                    format!("{:?}", values.collect::<BTreeMap<_, _>>())
                });
            },
        }
    }

    /// What the former client read.
    pub fn of_replaced(message: &replaced::Message) -> Reading {
        fn told<T: serde::de::DeserializeOwned + std::fmt::Debug>(
            message: &replaced::Message,
            signature: &str,
        ) -> Option<String> {
            one::<T>(message, signature).map(|value| format!("{value:?}"))
        }
        /// One argument, told as uwui's tuple of one.
        fn single<T: serde::de::DeserializeOwned + std::fmt::Debug>(
            message: &replaced::Message,
            signature: &str,
        ) -> Option<String> {
            one::<T>(message, signature).map(|value| format!("{:?}", (value,)))
        }
        fn one<T: serde::de::DeserializeOwned>(
            message: &replaced::Message,
            signature: &str,
        ) -> Option<T> {
            message.body::<T>(signature).ok()
        }
        let m = message;
        Reading {
            header: vec![
                format!("{:?} {} {}", m.kind, m.flags, m.serial),
                format!("{:?} {:?} {:?}", m.path, m.interface, m.member),
                format!("{:?} {:?} {:?}", m.error_name, m.destination, m.sender),
            ],
            reply_serial: m.reply_serial,
            bodies: bodies! {
                "s" => single::<String>(m, "s");
                "u" => single::<u32>(m, "u");
                "i" => single::<i32>(m, "i");
                "b" => single::<bool>(m, "b");
                "au" => single::<Vec<u32>>(m, "au");
                "as" => single::<Vec<String>>(m, "as");
                "ss" => told::<(String, String)>(m, "ss");
                "sss" => told::<(String, String, String)>(m, "sss");
                "(iiii)" => told::<(i32, i32, i32, i32)>(m, "(iiii)");
                "(so)" => one::<(String, OwnedObjectPath)>(m, "(so)")
                    .map(|value| old_references(vec![value]));
                "a(so)" => one::<Vec<(String, OwnedObjectPath)>>(m, "a(so)").map(old_references);
                "v" => one::<OwnedVariant>(m, "v").map(|value| old_variant_told(&value));
                "a{sv}" => one::<std::collections::HashMap<String, OwnedVariant>>(m, "a{sv}")
                    .map(|values| {
                        let values = values.iter().map(|(name, value)| (name, old_variant_told(value)));
                        format!("{:?}", values.collect::<BTreeMap<_, _>>())
                    });
            },
        }
    }
}
