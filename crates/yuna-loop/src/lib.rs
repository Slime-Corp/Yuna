//! Yuna's event loop ([the rules](../../../docs/rules/event-loop.md)): one thread waits for all that
//! may wake it, then runs what each asked to be done.
//!
//! This crate is level 2 of the crate map. It waits with epoll, and with one timerfd for every time.
//!
//! **Sources.** A source is one thing that may wake the loop, with the callback that serves it:
//!
//! - a file descriptor that can be read or written, or whose other end is gone ([`LoopHandle::watch`]);
//! - a timer, on real time ([`LoopHandle::timer`]);
//! - a wake from another thread ([`waker`], [`LoopHandle::on_wake`]);
//! - a bounded channel from another thread ([`channel`], [`LoopHandle::on_message`]).
//!
//! **Names.** Each is inserted with a name, of the type that the loop's data chooses ([`Woken`]): the data is
//! told the name of each source that runs, once a round, before the callback: none runs unnamed. A wake that finds
//! nothing left, as when the round before took its message, runs nothing and names nothing.
//!
//! **A round** ([`EventLoop::round`]) waits, then runs the descriptors, the wakes and the channels in the order in
//! which the kernel saw them ready, then the timers due, the earliest first, and of two due at the same time
//! the one armed first. What a callback changes holds at once: a source that it removes or disables does not run,
//! even if it was ready in the same round. A source that it inserts, and a timer that it arms, wait for
//! the next round, so that a round always ends.
//!
//! **Bounds.** A source runs once a round at most. A channel gives as many messages as it may hold, and one more, then
//! waits for the next round. How much a descriptor's callback reads is that callback's to bound: what it leaves wakes
//! the next round, after the other sources that are ready.
//!
//! **At rest** nothing runs: the thread sleeps in the kernel, and the timerfd is set only while a time is waited for.

mod event_loop;
mod messages;
mod sources;

pub use event_loop::{EventLoop, LoopHandle, SourceKey, Woken};
pub use messages::{
    Disconnected, Messages, Received, Sender, TrySendError, Waker, Wakes, channel, waker,
};
pub use sources::{After, Ready, Rearm};
