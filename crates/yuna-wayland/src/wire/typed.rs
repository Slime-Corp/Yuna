//! Messages as types: what [`protocol`](crate::protocol) makes of each interface's requests and events.

use std::os::fd::OwnedFd;
use std::slice;
use std::vec;

use super::fixed::Fixed;
use super::interface::Interface;
use super::message::{Parsed, Received, Sent};
use super::objects::ObjectId;

/// The requests of an interface, a variant each. [`Request::read`](super::Request::read) makes one.
pub trait TypedRequest<'a>: Sized {
    /// The interface.
    const INTERFACE: &'static Interface;

    /// The request of this number, of these values. Nothing if they are not its own.
    fn read(opcode: u16, values: &mut Values<'a>) -> Option<Self>;
}

/// The events of an interface, a variant each. [`Server::tell`](super::Server::tell) sends one.
pub trait TypedEvent {
    /// The interface.
    const INTERFACE: &'static Interface;

    /// Gives `send_as` the event's number and its arguments.
    fn write<T>(&self, send_as: impl FnOnce(u16, &[Sent<'_>]) -> T) -> T;
}

/// The arguments of a request, in order. A descriptor that is not taken is closed.
pub struct Values<'a> {
    pub(super) body: &'a [u8],
    pub(super) values: slice::Iter<'a, Parsed>,
    pub(super) descriptors: vec::Drain<'a, OwnedFd>,
}

impl<'a> Iterator for Values<'a> {
    type Item = Received<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        self.values
            .next()?
            .argument(self.body, &mut self.descriptors)
    }
}

/// The next argument, as its kind: nothing if it is of another.
impl<'a> Values<'a> {
    /// A signed number.
    #[inline]
    pub fn int(&mut self) -> Option<i32> {
        match self.values.next()? {
            Parsed::Int(number) => Some(*number),
            _ => None,
        }
    }

    /// A number.
    #[inline]
    pub fn uint(&mut self) -> Option<u32> {
        match self.values.next()? {
            Parsed::Uint(number) => Some(*number),
            _ => None,
        }
    }

    /// A fractional number.
    #[inline]
    pub fn fixed(&mut self) -> Option<Fixed> {
        match self.values.next()? {
            Parsed::Fixed(number) => Some(*number),
            _ => None,
        }
    }

    /// A text that is there.
    #[inline]
    pub fn text(&mut self) -> Option<&'a [u8]> {
        self.text_or_none()?
    }

    /// A text that may be absent.
    #[inline]
    pub fn text_or_none(&mut self) -> Option<Option<&'a [u8]>> {
        match self.values.next()? {
            Parsed::Text(Some(place)) => Some(Some(self.body.get(place.clone())?)),
            Parsed::Text(None) => Some(None),
            _ => None,
        }
    }

    /// An object that is there.
    #[inline]
    pub fn object(&mut self) -> Option<ObjectId> {
        self.object_or_none()?
    }

    /// An object that may be absent.
    #[inline]
    pub fn object_or_none(&mut self) -> Option<Option<ObjectId>> {
        match self.values.next()? {
            Parsed::Object(object) => Some(*object),
            _ => None,
        }
    }

    /// An object that the request made.
    #[inline]
    pub fn new_object(&mut self) -> Option<ObjectId> {
        match self.values.next()? {
            Parsed::NewObject(object) => Some(*object),
            _ => None,
        }
    }

    /// Bytes.
    #[inline]
    pub fn array(&mut self) -> Option<&'a [u8]> {
        match self.values.next()? {
            Parsed::Array(place) => self.body.get(place.clone()),
            _ => None,
        }
    }

    /// A file descriptor.
    #[inline]
    pub fn descriptor(&mut self) -> Option<OwnedFd> {
        match self.values.next()? {
            Parsed::Descriptor => self.descriptors.next(),
            _ => None,
        }
    }
}

/// Whether each bit of `raw` means something for an object of this version. `added`: the versions that add some, each
/// with its bits.
pub(crate) const fn is_known(raw: u32, version: u32, added: &[(u32, u32)]) -> bool {
    let mut known = 0;
    let mut at = 0;
    while at < added.len() {
        let (since, bits) = added[at];
        if version >= since {
            known |= bits;
        }
        at += 1;
    }
    raw & !known == 0
}
