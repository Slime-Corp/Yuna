//! What a client has not taken yet of what Yuna tells it.

use std::collections::VecDeque;
use std::io::IoSlice;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use rustix::io::Errno;
use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags, sendmsg};

use super::incoming::{DESCRIPTORS_AT_ONCE, MAX_WAITING_DESCRIPTORS};
use super::message::MAX_MESSAGE_BYTES;

/// The bytes kept for a client that took everything: a burst's are given back.
const KEPT_BYTES: usize = MAX_MESSAGE_BYTES;

/// Where a client's flush stopped.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Flushing {
    /// The client's socket holds everything.
    Done,
    /// The socket is full.
    Full,
    /// The client closed its side: it takes nothing any more.
    Closed,
    /// The socket failed otherwise.
    Failed(Errno),
}

/// The events and their descriptors, in order.
#[derive(Debug)]
pub(crate) struct Outgoing {
    bytes: VecDeque<u8>,
    descriptors: VecDeque<OwnedFd>,
    limit: usize,
}

impl Outgoing {
    /// `limit`: the most bytes that wait.
    pub fn new(limit: usize) -> Self {
        Self {
            bytes: VecDeque::new(),
            descriptors: VecDeque::new(),
            limit,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// The bytes that wait.
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// The memory held for them.
    pub fn capacity(&self) -> usize {
        self.bytes.capacity()
    }

    pub fn has_room(&self, bytes: usize, descriptors: usize) -> bool {
        self.bytes.len() + bytes <= self.limit
            && self.descriptors.len() + descriptors <= MAX_WAITING_DESCRIPTORS
    }

    /// Adds a whole message, which [`Self::has_room`] for, and copies of its descriptors. Nothing of it when one cannot
    /// be copied, so that no message goes without them.
    pub fn push<'a>(
        &mut self,
        message: &[u8],
        descriptors: impl Iterator<Item = BorrowedFd<'a>>,
    ) -> rustix::io::Result<()> {
        let copies: Vec<_> = descriptors
            .map(|descriptor| rustix::io::fcntl_dupfd_cloexec(descriptor, 0))
            .collect::<Result<_, _>>()?;
        let needed = self.bytes.len() + message.len();
        if needed > self.bytes.capacity() {
            // Doubled, as it would be by itself, but never past the limit.
            let capacity = needed.max(self.limit.min(2 * self.bytes.capacity()));
            self.bytes.reserve_exact(capacity - self.bytes.len());
        }
        self.bytes.extend(message);
        self.descriptors.extend(copies);
        Ok(())
    }

    /// Writes what waits in the socket, never waiting itself.
    ///
    /// Descriptors go with the first bytes sent, so ahead of their message or with it, never after. When more
    /// wait than one write carries, each write but the last carries one byte: all of them are then gone
    /// before the messages that name them are whole, each of 8 bytes at least for 28 descriptors at most.
    pub fn flush(&mut self, socket: BorrowedFd<'_>) -> Flushing {
        while !self.bytes.is_empty() {
            match self.send_once(socket) {
                Ok(sent) => {
                    self.bytes.drain(..sent);
                    let carried = self.descriptors.len().min(DESCRIPTORS_AT_ONCE);
                    self.descriptors.drain(..carried);
                }
                Err(Errno::AGAIN) => return Flushing::Full,
                Err(error) => {
                    self.clear();
                    return match error {
                        Errno::PIPE | Errno::CONNRESET => Flushing::Closed,
                        _ => Flushing::Failed(error),
                    };
                }
            }
        }
        self.bytes.shrink_to(KEPT_BYTES);
        self.descriptors.shrink_to(DESCRIPTORS_AT_ONCE);
        Flushing::Done
    }

    /// Forgets what waits.
    pub fn clear(&mut self) {
        self.bytes = VecDeque::new();
        self.descriptors = VecDeque::new();
    }

    fn send_once(&self, socket: BorrowedFd<'_>) -> rustix::io::Result<usize> {
        let (first, second) = self.bytes.as_slices();
        let everything = [IoSlice::new(first), IoSlice::new(second)];
        let one_byte = [IoSlice::new(&first[..1])];
        let bytes = if self.descriptors.len() > DESCRIPTORS_AT_ONCE {
            &one_byte[..]
        } else {
            &everything[..]
        };

        let carried: Vec<_> = self
            .descriptors
            .iter()
            .take(DESCRIPTORS_AT_ONCE)
            .map(AsFd::as_fd)
            .collect();
        let mut space =
            [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(DESCRIPTORS_AT_ONCE))];
        let mut control = SendAncillaryBuffer::new(&mut space);
        if !carried.is_empty() {
            let fits = control.push(SendAncillaryMessage::ScmRights(&carried));
            debug_assert!(fits, "the space is made for as many descriptors");
        }
        rustix::io::retry_on_intr(|| {
            sendmsg(
                socket,
                bytes,
                &mut control,
                SendFlags::DONTWAIT | SendFlags::NOSIGNAL,
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use rustix::io::{FdFlags, fcntl_getfd};

    use super::*;

    /// Whatever the size of the first event, from which the memory doubles.
    #[test]
    fn the_memory_held_is_never_past_the_limit() {
        let limit = 1 << 16;
        for first in (8..=256).step_by(4) {
            let mut outgoing = Outgoing::new(limit);
            let mut size = first;
            while outgoing.has_room(size, 0) {
                outgoing
                    .push(&vec![0; size], std::iter::empty())
                    .expect("no descriptor");
                size = 12;
            }
            assert!(
                outgoing.capacity() <= limit,
                "{} bytes from {first}",
                outgoing.capacity()
            );
        }
    }

    /// The programs that Yuna starts get no copy.
    #[test]
    fn the_copies_of_descriptors_close_on_exec() {
        let (reader, _) = std::io::pipe().expect("a pipe");
        let mut outgoing = Outgoing::new(MAX_MESSAGE_BYTES);
        outgoing
            .push(&[0; 8], std::iter::once(reader.as_fd()))
            .expect("copied");
        let flags = fcntl_getfd(&outgoing.descriptors[0]).expect("its flags");
        assert!(flags.contains(FdFlags::CLOEXEC));
    }
}
