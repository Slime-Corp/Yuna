//! What other threads reach the loop with: a wake, and a bounded channel.

use std::fmt;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};

use rustix::event::{EventfdFlags, eventfd};

/// A handle that wakes the loop from any thread, and the source to insert
/// ([`LoopHandle::on_wake`](crate::LoopHandle::on_wake)). Fails out of descriptors.
pub fn waker() -> io::Result<(Waker, Wakes)> {
    let count = Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?);
    Ok((Waker(count.clone()), Wakes(count)))
}

/// Wakes the loop. Its clones wake the same source.
///
/// Dropping it, the last one too, wakes nobody, and the source stays until it is removed: a part of Yuna that
/// never calls it, or that ends, costs no wake.
#[derive(Debug, Clone)]
pub struct Waker(Arc<OwnedFd>);

impl Waker {
    /// Runs the source's callback in the loop's next round. Several calls before it run it once. Does nothing
    /// once the source left the loop.
    pub fn wake(&self) {
        // An eventfd takes any count but the one that would pass its limit: it is then far from 0, and the loop
        // wakes for what it holds.
        let _ = rustix::io::write(&*self.0, &1u64.to_ne_bytes());
    }
}

/// The loop's end of a [`Waker`].
#[derive(Debug)]
pub struct Wakes(Arc<OwnedFd>);

impl Wakes {
    /// Takes the wakes that came: whether there were some.
    pub(crate) fn take(&self) -> bool {
        rustix::io::read(&*self.0, &mut [0; 8]).is_ok()
    }
}

impl AsFd for Wakes {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

/// A channel to the loop that holds `bound` messages at most, 1 at least, and the source to insert
/// ([`LoopHandle::on_message`](crate::LoopHandle::on_message)). Fails out of descriptors.
pub fn channel<T>(bound: usize) -> io::Result<(Sender<T>, Messages<T>)> {
    let bound = bound.max(1);
    let (queue, receiver) = sync_channel(bound);
    let (waker, wakes) = waker()?;
    let sender = Sender {
        queue,
        waker: Arc::new(WakeWhenDropped(waker.clone())),
    };
    let messages = Messages {
        receiver,
        wakes,
        waker,
        bound,
    };
    Ok((sender, messages))
}

/// The channel's loop is gone, or its source left it: the message is given back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Disconnected<T>(pub T);

impl<T> fmt::Display for Disconnected<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the event loop no longer takes this channel's messages")
    }
}

impl<T: fmt::Debug> std::error::Error for Disconnected<T> {}

/// Why [`Sender::try_send`] sent nothing: the message is given back.
pub use std::sync::mpsc::TrySendError;

/// The sending end of a [`channel`]. Once the last of its clones is dropped, the loop is told
/// [`Received::Closed`], after every message.
pub struct Sender<T> {
    queue: SyncSender<T>,
    /// After `queue`: once it wakes the loop, no sender is left.
    waker: Arc<WakeWhenDropped>,
}

struct WakeWhenDropped(Waker);

impl Drop for WakeWhenDropped {
    fn drop(&mut self) {
        self.0.wake();
    }
}

impl<T> Sender<T> {
    /// Sends `message`, and waits for a place while the channel is full: never from the loop's own thread,
    /// which alone makes one.
    pub fn send(&self, message: T) -> Result<(), Disconnected<T>> {
        self.queue
            .send(message)
            .map_err(|refused| Disconnected(refused.0))?;
        self.waker.0.wake();
        Ok(())
    }

    /// Sends `message` if the channel has a place.
    pub fn try_send(&self, message: T) -> Result<(), TrySendError<T>> {
        self.queue.try_send(message)?;
        self.waker.0.wake();
        Ok(())
    }
}

impl<T> Clone for Sender<T> {
    fn clone(&self) -> Sender<T> {
        Sender {
            queue: self.queue.clone(),
            waker: self.waker.clone(),
        }
    }
}

impl<T> fmt::Debug for Sender<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Sender")
    }
}

/// What the loop takes from a [`channel`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Received<T> {
    /// A message, in the order they were sent.
    Message(T),
    /// Every sender is gone, and every message was given: the source leaves the loop.
    Closed,
}

/// The loop's end of a [`channel`].
pub struct Messages<T> {
    receiver: Receiver<T>,
    pub(crate) wakes: Wakes,
    waker: Waker,
    pub(crate) bound: usize,
}

impl<T> Messages<T> {
    /// The next message, or the channel's end; none while it is empty.
    pub(crate) fn next(&self) -> Option<Received<T>> {
        match self.receiver.try_recv() {
            Ok(message) => Some(Received::Message(message)),
            Err(TryRecvError::Disconnected) => Some(Received::Closed),
            Err(TryRecvError::Empty) => None,
        }
    }

    /// Has the next round look at it again.
    pub(crate) fn wake_again(&self) {
        self.waker.wake();
    }
}

impl<T> AsFd for Messages<T> {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.wakes.as_fd()
    }
}

impl<T> fmt::Debug for Messages<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Messages {{ bound: {} }}", self.bound)
    }
}
