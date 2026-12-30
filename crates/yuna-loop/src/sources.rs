//! What a source is to the loop: a descriptor to watch or a time to wait for, and what to run then.

use std::os::fd::{AsFd, BorrowedFd};
use std::time::Duration;

use rustix::event::epoll::EventFlags;

use crate::Woken;
use crate::messages::{Messages, Received, Wakes};

/// What a watched descriptor is waited for. A hang-up and an error are always told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ready {
    /// It can be read, or was closed at its other end.
    ToRead,
    /// It can be written.
    ToWrite,
    /// Its other end is gone, or it failed: nothing else wakes the loop.
    HungUp,
}

impl Ready {
    pub(crate) fn flags(self) -> EventFlags {
        match self {
            Ready::ToRead => EventFlags::IN,
            Ready::ToWrite => EventFlags::OUT,
            Ready::HungUp => EventFlags::empty(),
        }
    }
}

/// What becomes of a descriptor's source once its callback ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum After {
    /// It stays: still ready, it runs again in the next round.
    Continue,
    /// It is no longer watched, until [`LoopHandle::enable`](crate::LoopHandle::enable).
    Disable,
    /// It leaves the loop, and what it holds is dropped.
    Remove,
}

/// What becomes of a timer once its callback ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rearm {
    /// It leaves the loop.
    Never,
    /// It runs again this long after its callback ended.
    After(Duration),
}

/// What the loop does with a source that ran.
pub(crate) enum Outcome {
    File(After),
    Timer(Rearm),
}

/// A source in the loop, whatever its kind.
pub(crate) trait Source<D: Woken> {
    /// The descriptor the loop watches for it, none for a timer.
    fn file(&self) -> Option<BorrowedFd<'_>>;

    /// Runs its callback, once `data` was told that `name` woke the loop; neither when nothing came. `wanted` says
    /// whether the source may still run, which its own callback changes: for one that runs several times.
    fn run(&mut self, name: D::Name, data: &mut D, wanted: &dyn Fn() -> bool) -> Outcome;
}

pub(crate) struct Watched<F, C> {
    pub(crate) file: F,
    pub(crate) callback: C,
}

impl<D, F, C> Source<D> for Watched<F, C>
where
    D: Woken,
    F: AsFd,
    C: FnMut(&F, &mut D) -> After,
{
    fn file(&self) -> Option<BorrowedFd<'_>> {
        Some(self.file.as_fd())
    }

    fn run(&mut self, name: D::Name, data: &mut D, _: &dyn Fn() -> bool) -> Outcome {
        data.woken_by(name);
        Outcome::File((self.callback)(&self.file, data))
    }
}

pub(crate) struct Timer<C> {
    pub(crate) callback: C,
}

impl<D, C> Source<D> for Timer<C>
where
    D: Woken,
    C: FnMut(&mut D) -> Rearm,
{
    fn file(&self) -> Option<BorrowedFd<'_>> {
        None
    }

    fn run(&mut self, name: D::Name, data: &mut D, _: &dyn Fn() -> bool) -> Outcome {
        data.woken_by(name);
        Outcome::Timer((self.callback)(data))
    }
}

pub(crate) struct OnWake<C> {
    pub(crate) wakes: Wakes,
    pub(crate) callback: C,
}

impl<D, C> Source<D> for OnWake<C>
where
    D: Woken,
    C: FnMut(&mut D),
{
    fn file(&self) -> Option<BorrowedFd<'_>> {
        Some(self.wakes.file())
    }

    fn run(&mut self, name: D::Name, data: &mut D, _: &dyn Fn() -> bool) -> Outcome {
        if self.wakes.take() {
            data.woken_by(name);
            (self.callback)(data);
        }
        Outcome::File(After::Continue)
    }
}

pub(crate) struct OnMessage<T, C> {
    pub(crate) messages: Messages<T>,
    pub(crate) callback: C,
}

impl<D, T, C> Source<D> for OnMessage<T, C>
where
    D: Woken,
    C: FnMut(Received<T>, &mut D),
{
    fn file(&self) -> Option<BorrowedFd<'_>> {
        Some(self.messages.wakes.file())
    }

    fn run(&mut self, name: D::Name, data: &mut D, wanted: &dyn Fn() -> bool) -> Outcome {
        // Before the messages are taken: one sent from here on wakes the loop again, and is the only kind that the bound
        // below leaves for the next round.
        self.messages.wakes.take();
        let mut told = false;
        // One more than it holds: the end of a channel found full is told with its messages.
        for _ in 0..=self.messages.bound {
            let Some(received) = self.messages.next() else {
                return Outcome::File(After::Continue);
            };
            if !std::mem::replace(&mut told, true) {
                data.woken_by(name);
            }
            let closed = matches!(received, Received::Closed);
            (self.callback)(received, data);
            if closed {
                return Outcome::File(After::Remove);
            }
            if !wanted() {
                // The wake of what is left was taken above: it is given back, for once the source is enabled. When nothing
                // is left, that costs one round for nothing: the queue tells only by giving what it holds.
                self.messages.wake_again();
                break;
            }
        }
        Outcome::File(After::Continue)
    }
}
