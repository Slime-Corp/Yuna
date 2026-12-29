//! What a client sent and Yuna has not handled yet.

use std::collections::VecDeque;
use std::io::IoSliceMut;
use std::mem::MaybeUninit;
use std::os::fd::{BorrowedFd, OwnedFd};

use rustix::io::Errno;
use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, recvmsg};

use super::message::{Arguments, HEADER_BYTES, Header, MAX_MESSAGE_BYTES};

/// The most descriptors that one read or one write carries, as in libwayland, whose clients expect and send no
/// more: a read loses those past them.
pub(crate) const DESCRIPTORS_AT_ONCE: usize = 28;

/// The most descriptors that wait for their message, as in libwayland: a client with a long backlog
/// sends its descriptors ahead of its bytes.
pub(crate) const MAX_WAITING_DESCRIPTORS: usize = 1024;

/// What a read gave.
#[derive(Debug)]
pub(crate) enum Reading {
    /// Bytes came.
    Some,
    /// None was there.
    Nothing,
    /// The client closed its side.
    End,
    /// More descriptors wait than [`MAX_WAITING_DESCRIPTORS`].
    TooManyDescriptors,
    /// The socket failed.
    Failed(Errno),
}

/// The bytes and the descriptors received. The bytes hold one message at least once it is whole, so a
/// message is always read in one piece.
#[derive(Debug)]
pub(crate) struct Incoming {
    bytes: Box<[u8; MAX_MESSAGE_BYTES]>,
    /// The bytes not handled yet are those from `start` to `end`.
    start: usize,
    end: usize,
    descriptors: VecDeque<OwnedFd>,
    /// Those of the request being handled.
    pub arguments: Arguments,
}

impl Incoming {
    pub fn new() -> Self {
        Self {
            bytes: Box::new([0; MAX_MESSAGE_BYTES]),
            start: 0,
            end: 0,
            descriptors: VecDeque::new(),
            arguments: Arguments::default(),
        }
    }

    /// Reads once from the socket, never waiting: as many bytes as there is room for.
    ///
    /// There is always room: whole messages are handled as they come, and the header of one too long to fit
    /// ends its client.
    pub fn receive(&mut self, socket: BorrowedFd<'_>) -> Reading {
        self.bytes.copy_within(self.start..self.end, 0);
        self.end -= self.start;
        self.start = 0;

        let mut space =
            [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(DESCRIPTORS_AT_ONCE))];
        let mut control = RecvAncillaryBuffer::new(&mut space);
        let read = rustix::io::retry_on_intr(|| {
            recvmsg(
                socket,
                &mut [IoSliceMut::new(&mut self.bytes[self.end..])],
                &mut control,
                RecvFlags::DONTWAIT | RecvFlags::CMSG_CLOEXEC,
            )
        });
        let read = match read {
            Ok(read) => read,
            Err(Errno::AGAIN) => return Reading::Nothing,
            // It left without reading all that it was told.
            Err(Errno::CONNRESET) => return Reading::End,
            Err(error) => return Reading::Failed(error),
        };
        let before = self.descriptors.len();
        for message in control.drain() {
            if let RecvAncillaryMessage::ScmRights(descriptors) = message {
                // The space may hold one or two more, by where it is in memory.
                self.descriptors
                    .extend(descriptors.take(DESCRIPTORS_AT_ONCE));
            }
        }
        let came = self.descriptors.len() - before;
        if read.flags.contains(ReturnFlags::CTRUNC) && came < DESCRIPTORS_AT_ONCE {
            // The kernel dropped some that there was room for: Yuna holds as many as it may, and the client's
            // message would seem wrong.
            return Reading::Failed(Errno::MFILE);
        }
        if self.descriptors.len() > MAX_WAITING_DESCRIPTORS {
            return Reading::TooManyDescriptors;
        }
        if read.bytes == 0 {
            return Reading::End;
        }
        self.end += read.bytes;
        Reading::Some
    }

    /// The header of the next message, once it is whole.
    pub fn header(&self) -> Option<Header> {
        Header::read(&self.bytes[self.start..self.end])
    }

    /// Takes the next message, once all of it came. A message that says it is shorter than its header has no
    /// body.
    pub fn take(&mut self, header: Header) -> Option<Taken<'_>> {
        let size = usize::from(header.size);
        if self.end - self.start < size {
            return None;
        }
        let message = self.start..self.start + size;
        self.start = message.end;
        Some(Taken {
            body: self.bytes[message].get(HEADER_BYTES..).unwrap_or(&[]),
            waiting: &mut self.descriptors,
            arguments: &mut self.arguments,
        })
    }
}

/// A message whole, and what reading it takes.
pub(crate) struct Taken<'a> {
    pub body: &'a [u8],
    /// The descriptors that wait for their message.
    pub waiting: &'a mut VecDeque<OwnedFd>,
    /// Where its arguments go.
    pub arguments: &'a mut Arguments,
}
