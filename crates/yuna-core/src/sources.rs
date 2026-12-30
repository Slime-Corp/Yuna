//! The event loop, as the code around the core has it: its own sources in it, whose callbacks are
//! given nothing of the core's. Each only notes what came; its owner acts on it between two rounds,
//! through the [`Compositor`](crate::Compositor).

use std::io;
use std::os::fd::AsFd;
use std::time::Duration;

use yuna_loop::{After, LoopHandle, Messages, Ready, Rearm, Received, SourceKey};

use crate::rest::Wake;
use crate::state::State;

/// Puts sources in the compositor's event loop, and takes them out. A clone is the same loop's.
///
/// Each is inserted with its name, a [`Wake`], by which the rest auditor counts it. When each kind runs, and in
/// which order, is [`LoopHandle`]'s contract. Once the compositor has gone, every call but
/// [`remove`](Sources::remove), which then does nothing, fails.
#[derive(Debug, Clone)]
pub struct Sources(LoopHandle<State>);

impl Sources {
    pub(crate) fn of(handle: LoopHandle<State>) -> Sources {
        Sources(handle)
    }

    /// Watches `file` until it is `ready`, then runs `callback` with it, in each round while it stays so
    /// ([`LoopHandle::watch`]).
    pub fn watch<F: AsFd + 'static>(
        &self,
        name: Wake,
        file: F,
        ready: Ready,
        mut callback: impl FnMut(&F) -> After + 'static,
    ) -> io::Result<SourceKey> {
        self.0
            .watch(name, file, ready, move |file, _| callback(file))
    }

    /// Runs `callback` in `after`, on real time ([`LoopHandle::timer`]).
    pub fn timer(
        &self,
        name: Wake,
        after: Duration,
        mut callback: impl FnMut() -> Rearm + 'static,
    ) -> io::Result<SourceKey> {
        self.0.timer(name, after, move |_| callback())
    }

    /// Runs `callback` with each of `messages`, then once with [`Received::Closed`]
    /// ([`LoopHandle::on_message`]).
    pub fn on_message<T: 'static>(
        &self,
        name: Wake,
        messages: Messages<T>,
        mut callback: impl FnMut(Received<T>) + 'static,
    ) -> io::Result<SourceKey> {
        self.0
            .on_message(name, messages, move |message, _| callback(message))
    }

    /// Has a source wake the loop again ([`LoopHandle::enable`]).
    pub fn enable(&self, key: SourceKey) -> io::Result<()> {
        self.0.enable(key)
    }

    /// Has a source wake the loop no more until it is enabled again ([`LoopHandle::disable`]).
    pub fn disable(&self, key: SourceKey) -> io::Result<()> {
        self.0.disable(key)
    }

    /// Takes a source out of the loop; nothing for one that left already ([`LoopHandle::remove`]).
    pub fn remove(&self, key: SourceKey) {
        self.0.remove(key);
    }
}
