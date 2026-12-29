//! One message as bytes: its header, its arguments read from it and written to it.
//!
//! A message is a row of 32-bit words in the machine's own order: the object it is for, then its
//! size in bytes in the high half and its number in the low one, then its arguments. A text or an
//! array is its length then its bytes, up to the next whole word. A descriptor takes no word: it
//! comes beside the bytes, in the order of the messages.

use std::collections::VecDeque;
use std::ops::Range;
use std::os::fd::{BorrowedFd, OwnedFd};

use super::fixed::Fixed;
use super::incoming::DESCRIPTORS_AT_ONCE;
use super::interface::{Interface, Kind};
use super::objects::ObjectId;

/// The longest message, header included, as in libwayland, whose clients refuse a longer event and whose server
/// ends the client of a longer request.
pub const MAX_MESSAGE_BYTES: usize = 4096;

/// The bytes of a message's header.
pub(crate) const HEADER_BYTES: usize = 8;

/// The value of an argument. `D` holds a descriptor: [`Received`] owns it, [`Sent`] borrows it.
#[derive(Debug)]
pub enum Argument<'a, D> {
    /// A signed number.
    Int(i32),
    /// A number.
    Uint(u32),
    /// A fractional number.
    Fixed(Fixed),
    /// A text's bytes, without the zero that ends it on the wire. The protocol asks for UTF-8, which
    /// libwayland does not check: neither does Yuna's wire.
    Text(Option<&'a [u8]>),
    /// An object that exists.
    Object(Option<ObjectId>),
    /// An object that the message makes. In a request, it exists already when the request is
    /// handled.
    NewObject(ObjectId),
    /// Bytes.
    Array(&'a [u8]),
    /// A file descriptor.
    Descriptor(D),
}

/// An argument of a request, from a client.
pub type Received<'a> = Argument<'a, OwnedFd>;

/// An argument of an event, for a client.
pub type Sent<'a> = Argument<'a, BorrowedFd<'a>>;

/// A message's first two words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Header {
    pub object: u32,
    pub opcode: u16,
    /// The bytes of the whole message as its sender says, header included.
    pub size: u16,
}

impl Header {
    /// The header that begins `bytes`, or nothing while it is not whole.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let mut words = Words::new(bytes);
        let (object, second) = (words.next()?, words.next()?);
        Some(Self {
            object,
            #[expect(
                clippy::cast_possible_truncation,
                reason = "the low half is the number"
            )]
            opcode: second as u16,
            size: (second >> 16) as u16,
        })
    }

    fn to_bytes(self) -> [u8; HEADER_BYTES] {
        let mut bytes = [0; HEADER_BYTES];
        bytes[..4].copy_from_slice(&self.object.to_ne_bytes());
        let second = u32::from(self.size) << 16 | u32::from(self.opcode);
        bytes[4..].copy_from_slice(&second.to_ne_bytes());
        bytes
    }
}

/// The words of a message, read in order. Bytes after the last whole word are left out, as
/// libwayland leaves them.
struct Words<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Words<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn next(&mut self) -> Option<u32> {
        let word = self.bytes.get(self.at..)?.first_chunk()?;
        self.at += 4;
        Some(u32::from_ne_bytes(*word))
    }

    /// The place of `length` bytes. Those that fill their last word are passed too.
    fn bytes(&mut self, length: u32) -> Option<Range<usize>> {
        let length = usize::try_from(length).ok()?;
        let end = self.at.checked_add(length.checked_next_multiple_of(4)?)?;
        if end > self.bytes.len() {
            return None;
        }
        let start = std::mem::replace(&mut self.at, end);
        Some(start..start + length)
    }
}

/// An argument read and checked, as plain data: a text or an array is its place in the message's body, so that
/// the memory of a row of them serves for every message.
#[derive(Clone, Debug)]
pub(crate) enum Parsed {
    Int(i32),
    Uint(u32),
    Fixed(Fixed),
    Text(Option<Range<usize>>),
    Object(Option<ObjectId>),
    /// The number of an object not made yet.
    ToMake(u32),
    NewObject(ObjectId),
    Array(Range<usize>),
    /// The next of the message's descriptors.
    Descriptor,
}

impl Parsed {
    /// The argument itself. Nothing for an object that was not made, or a descriptor that is not there.
    pub fn argument<'a>(
        &self,
        body: &'a [u8],
        descriptors: &mut impl Iterator<Item = OwnedFd>,
    ) -> Option<Received<'a>> {
        Some(match self {
            Self::Int(number) => Argument::Int(*number),
            Self::Uint(number) => Argument::Uint(*number),
            Self::Fixed(number) => Argument::Fixed(*number),
            Self::Text(text) => Argument::Text(match text {
                Some(place) => Some(body.get(place.clone())?),
                None => None,
            }),
            Self::Object(object) => Argument::Object(*object),
            Self::ToMake(_) => return None,
            Self::NewObject(object) => Argument::NewObject(*object),
            Self::Array(place) => Argument::Array(body.get(place.clone())?),
            Self::Descriptor => Argument::Descriptor(descriptors.next()?),
        })
    }
}

/// The arguments of the request being handled. Its memory is kept from one to the next.
#[derive(Debug, Default)]
pub(crate) struct Arguments {
    pub values: Vec<Parsed>,
    pub descriptors: Vec<OwnedFd>,
}

impl Arguments {
    /// Forgets the arguments, and closes the descriptors that nobody took.
    pub fn clear(&mut self) {
        self.values.clear();
        self.descriptors.clear();
    }

    /// Reads those of a request from its `body`, the message without its header, and its descriptors from
    /// those that wait. `find` gives the object of a number, if it is of the interface that the protocol asks for, where it
    /// asks for one. Nothing when a part is missing or of a wrong form. What follows the last argument is ignored, as
    /// libwayland ignores it.
    pub fn read(
        &mut self,
        kinds: &[Kind],
        body: &[u8],
        waiting: &mut VecDeque<OwnedFd>,
        find: impl Fn(u32, Option<&'static Interface>) -> Option<ObjectId>,
    ) -> Option<()> {
        self.clear();
        let mut words = Words::new(body);
        for kind in kinds {
            self.values.push(match kind {
                Kind::Int => Parsed::Int(words.next()?.cast_signed()),
                Kind::Uint => Parsed::Uint(words.next()?),
                Kind::Fixed => Parsed::Fixed(Fixed::from_bits(words.next()?.cast_signed())),
                Kind::Text { nullable } => match words.next()? {
                    0 if *nullable => Parsed::Text(None),
                    0 => return None,
                    length => {
                        let place = words.bytes(length)?;
                        let (end, text) = body[place.clone()].split_last()?;
                        if *end != 0 || text.contains(&0) {
                            return None;
                        }
                        Parsed::Text(Some(place.start..place.end - 1))
                    }
                },
                Kind::Object {
                    nullable,
                    interface,
                } => match words.next()? {
                    0 if *nullable => Parsed::Object(None),
                    0 => return None,
                    number => Parsed::Object(Some(find(number, *interface)?)),
                },
                Kind::NewObject { .. } => match words.next()? {
                    0 => return None,
                    number => Parsed::ToMake(number),
                },
                Kind::Array => {
                    let length = words.next()?;
                    Parsed::Array(words.bytes(length)?)
                }
                Kind::Descriptor => {
                    self.descriptors.push(waiting.pop_front()?);
                    Parsed::Descriptor
                }
            });
        }
        Some(())
    }
}

/// Why an event could not be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unwritable {
    /// The arguments are not those that the protocol names.
    Arguments,
    /// The message would be longer than [`MAX_MESSAGE_BYTES`], or carry more than [`DESCRIPTORS_AT_ONCE`].
    TooLong,
}

/// Writes an event in `bytes`, in the place of what it held. `suits` says whether an object may stand
/// where the protocol asks for the interface given, if it names one.
pub(crate) fn write(
    bytes: &mut Vec<u8>,
    object: u32,
    opcode: u16,
    kinds: &[Kind],
    arguments: &[Sent<'_>],
    suits: impl Fn(ObjectId, Option<&'static Interface>) -> bool,
) -> Result<(), Unwritable> {
    if arguments.len() != kinds.len() {
        return Err(Unwritable::Arguments);
    }
    let descriptors = kinds.iter().filter(|kind| matches!(kind, Kind::Descriptor));
    if descriptors.count() > DESCRIPTORS_AT_ONCE {
        return Err(Unwritable::TooLong);
    }
    bytes.clear();
    bytes.extend_from_slice(&[0; HEADER_BYTES]);
    for (kind, argument) in kinds.iter().zip(arguments) {
        match (kind, argument) {
            (Kind::Int, Argument::Int(number)) => push(bytes, number.cast_unsigned()),
            (Kind::Uint, Argument::Uint(number)) => push(bytes, *number),
            (Kind::Fixed, Argument::Fixed(number)) => push(bytes, number.to_bits().cast_unsigned()),
            (Kind::Text { nullable: true }, Argument::Text(None))
            | (Kind::Object { nullable: true, .. }, Argument::Object(None)) => push(bytes, 0),
            (Kind::Text { .. }, Argument::Text(Some(text))) if !text.contains(&0) => {
                push_bytes(bytes, text, &[0])?;
            }
            (Kind::Object { interface, .. }, Argument::Object(Some(object)))
            | (Kind::NewObject { interface }, Argument::NewObject(object))
                if suits(*object, *interface) =>
            {
                push(bytes, object.number());
            }
            (Kind::Array, Argument::Array(array)) => push_bytes(bytes, array, &[])?,
            (Kind::Descriptor, Argument::Descriptor(_)) => {}
            _ => return Err(Unwritable::Arguments),
        }
    }
    let size = u16::try_from(bytes.len())
        .ok()
        .filter(|size| usize::from(*size) <= MAX_MESSAGE_BYTES)
        .ok_or(Unwritable::TooLong)?;
    let header = Header {
        object,
        opcode,
        size,
    };
    bytes[..HEADER_BYTES].copy_from_slice(&header.to_bytes());
    Ok(())
}

fn push(bytes: &mut Vec<u8>, word: u32) {
    bytes.extend_from_slice(&word.to_ne_bytes());
}

/// The length of `content` then `end`, the two, and zeros up to the next whole word.
fn push_bytes(bytes: &mut Vec<u8>, content: &[u8], end: &[u8]) -> Result<(), Unwritable> {
    let length = content.len() + end.len();
    // Before the copy, so that no text however long is copied for nothing.
    let length = u32::try_from(length)
        .ok()
        .filter(|_| length <= MAX_MESSAGE_BYTES)
        .ok_or(Unwritable::TooLong)?;
    push(bytes, length);
    bytes.extend_from_slice(content);
    bytes.extend_from_slice(end);
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::fd::AsFd;

    use super::*;

    /// More could not all go ahead of a short message's end.
    #[test]
    fn an_event_carries_as_many_descriptors_as_a_write() {
        let (reader, _) = std::io::pipe().expect("a pipe");
        let written = |count| {
            let kinds = vec![Kind::Descriptor; count];
            let given: Vec<_> = (0..count)
                .map(|_| Argument::Descriptor(reader.as_fd()))
                .collect();
            write(&mut Vec::new(), 1, 0, &kinds, &given, |_, _| true)
        };
        assert_eq!(written(DESCRIPTORS_AT_ONCE), Ok(()));
        assert_eq!(written(DESCRIPTORS_AT_ONCE + 1), Err(Unwritable::TooLong));
    }
}
