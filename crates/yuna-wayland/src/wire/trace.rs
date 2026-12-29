//! A line for each message, in the form of libwayland's `WAYLAND_DEBUG=server`, which whoever debugs a client knows.

use std::fmt::Write as _;
use std::os::fd::{AsFd, AsRawFd};

use super::client::ClientId;
use super::interface::{Interface, Kind, Message};
use super::message::{Argument, Arguments, Parsed, Sent};
use super::objects::{ObjectId, Objects};

/// Told of each message, read or written: its client, and its line, without the time.
pub type Trace = Box<dyn FnMut(ClientId, &str)>;

/// A message's object, its interface, and what the protocol says of the message.
#[derive(Clone, Copy)]
pub(crate) struct Traced {
    pub object: ObjectId,
    pub interface: &'static Interface,
    pub message: &'static Message,
}

impl Traced {
    /// Tells of a request, whose objects still live. Apart from the code that reads one, which it would slow when
    /// nobody asks for a trace.
    #[cold]
    pub fn request(self, trace: &mut Trace, body: &[u8], arguments: &Arguments, objects: &Objects) {
        let mut line = self.start("");
        let mut descriptors = arguments.descriptors.iter().map(AsFd::as_fd);
        for (at, (kind, value)) in self
            .message
            .arguments
            .iter()
            .zip(&arguments.values)
            .enumerate()
        {
            separate(&mut line, at);
            match value {
                Parsed::ToMake(number) => new_object(&mut line, kind, *number),
                value => {
                    if let Some(value) = value.argument(body, &mut descriptors) {
                        argument(&mut line, kind, &value, objects);
                    }
                }
            }
        }
        line.push(')');
        trace(self.object.client(), &line);
    }

    /// Tells of an event, apart as well.
    #[cold]
    pub fn event(self, trace: &mut Trace, arguments: &[Sent<'_>], objects: &Objects) {
        let mut line = self.start(" -> ");
        for (at, (kind, value)) in self.message.arguments.iter().zip(arguments).enumerate() {
            separate(&mut line, at);
            argument(&mut line, kind, value, objects);
        }
        line.push(')');
        trace(self.object.client(), &line);
    }

    fn start(self, direction: &str) -> String {
        let (interface, number) = (self.interface.name, self.object.number());
        format!("{direction}{interface}#{number}.{}(", self.message.name)
    }
}

fn separate(line: &mut String, at: usize) {
    if at > 0 {
        line.push_str(", ");
    }
}

/// Writes in a line, which never fails.
macro_rules! put {
    ($line:expr, $($what:tt)*) => {
        write!($line, $($what)*).expect("a text takes everything")
    };
}

fn argument(line: &mut String, kind: &Kind, value: &Sent<'_>, objects: &Objects) {
    match value {
        Argument::Int(number) => put!(line, "{number}"),
        Argument::Uint(number) => put!(line, "{number}"),
        Argument::Fixed(number) => {
            let bits = number.to_bits();
            let sign = if bits < 0 { "-" } else { "" };
            let (whole, part) = (bits.unsigned_abs() / 256, bits.unsigned_abs() % 256);
            // The 256th part of 10^8.
            put!(line, "{sign}{whole}.{:08}", part * 390_625);
        }
        Argument::Text(None) | Argument::Object(None) => line.push_str("nil"),
        Argument::Text(Some(text)) => {
            line.push('"');
            for character in String::from_utf8_lossy(text).chars() {
                if is_harmful(character) {
                    line.extend(character.escape_default());
                } else {
                    line.push(character);
                }
            }
            line.push('"');
        }
        Argument::Object(Some(object)) => {
            let interface = objects.get(*object).map(|object| object.interface.name);
            put!(
                line,
                "{}#{}",
                interface.unwrap_or("[unknown]"),
                object.number()
            );
        }
        Argument::NewObject(object) => new_object(line, kind, object.number()),
        Argument::Array(array) => put!(line, "array[{}]", array.len()),
        Argument::Descriptor(descriptor) => put!(line, "fd {}", descriptor.as_raw_fd()),
    }
}

/// Whether a character of a client's text could command the terminal that shows it, make a line of its own, or change the
/// order in which the line is read.
fn is_harmful(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
}

fn new_object(line: &mut String, kind: &Kind, number: u32) {
    let interface = match kind {
        Kind::NewObject {
            interface: Some(interface),
        } => interface.name,
        _ => "[unknown]",
    };
    put!(line, "new id {interface}#{number}");
}
