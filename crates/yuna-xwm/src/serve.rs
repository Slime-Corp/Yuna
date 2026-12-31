//! The manager serving: carrying out Yuna's commands, moving the selections' transfers and the drags, and handling
//! X11's events, Yuna's commands taken between them too; and its writing of the root's lists of windows. When
//! nothing is left to do, it gives its turn back until something wakes it (`shared.rs`).
//!
//! Its transfers and drags have time limits, on Yuna's clock, real or manual: before it sleeps, the manager says
//! which comes first ([`Shared::limit`](super::Shared)), and Yuna's loop gives it a turn then. An advance of the manual
//! clock gives it that turn at the limit's own time, so that what the limit does is part of the advance.
//!
//! It is apart from what each wake does, X11's events in `x11_events.rs` and Yuna's commands
//! in `commands.rs`, so that the order of one round, and why the manager sleeps where it does,
//! reads in one place. The state it serves with, [`Manager`], is `lib.rs`'s.

use std::convert::Infallible;

use uwui_x11::protocol::xproto::atom;

use super::wire::Came;
use super::{Failure, Manager};

impl Manager<'_> {
    /// Reads X11's events and Yuna's commands, and moves the transfers of selections and the
    /// drags, until Xwayland closes the connection. Nothing is polled: without a time limit, only what comes
    /// wakes it.
    pub(super) async fn serve(&mut self) -> Result<Infallible, Failure> {
        loop {
            self.take_commands().await?;
            self.bridge.run().await?;
            self.xdnd.run(&self.bridge)?;
            let xdnd = &self.xdnd;
            self.bridge.keep_drag_moves(
                |drag| xdnd.follows_x11(drag),
                |drag| xdnd.follows_wayland(drag),
            );
            // Flushed before the events are read: a flush reads X11's packets into the connection's own queue,
            // which wakes nobody. Handling events sends requests too: flushed again, and the queue read again,
            // until a flush leaves nothing to handle. At the sleep, the queue and the socket are both empty.
            loop {
                // Once the events at hand are handled, as the lists are: a thousand windows gone together
                // cost one restack.
                self.restack()?;
                self.write_lists();
                self.connection.flush().await?;
                let mut handled = false;
                while let Some(came) = self.connection.next()? {
                    handled = true;
                    match came {
                        Came::Happened(happened) => self.event(happened).await?,
                        Came::Refused(refusal) => self.refused(refusal)?,
                    }
                    self.connection.send_much().await?;
                    // Yuna's commands are taken between events too: a flood of events, which
                    // may last seconds, never keeps them waiting, nor reads as the stall Yuna's
                    // watchdog ends (yuna-core's `xwayland/mod.rs`).
                    self.take_commands().await?;
                    self.shared.pause().await;
                }
                if !handled {
                    break;
                }
            }
            let limit = [
                self.bridge.next_deadline(),
                self.xdnd.next_deadline(&self.bridge),
            ]
            .into_iter()
            .flatten()
            .min();
            self.shared.limit.set(limit);
            // What came while it waited for X11, for which no wake comes again.
            let is_due = limit.is_some_and(|limit| limit <= self.shared.now());
            if is_due || self.shared.owed.borrow().untaken_since().is_some() {
                self.shared.pause().await;
                continue;
            }
            for (pipe, ready) in self.bridge.waits() {
                self.shared.wakes.once(pipe, ready)?;
            }
            self.connection.sleep().await?;
        }
    }

    /// Marks the root's `_NET_CLIENT_LIST` and `_NET_CLIENT_LIST_STACKING` changed: they are set
    /// once the events and commands at hand are handled, so that a thousand windows mapped or
    /// gone together set them once, not a thousand times.
    pub(super) fn publish_lists(&mut self) {
        self.lists_changed = true;
    }

    /// Sets the root's lists of windows, if they changed. Errors go to the event queue: nothing
    /// waits for them.
    fn write_lists(&mut self) {
        if !std::mem::take(&mut self.lists_changed) {
            return;
        }
        for (atom, list) in [
            (self.atoms._NET_CLIENT_LIST, &self.clients),
            (self.atoms._NET_CLIENT_LIST_STACKING, &self.stacking),
        ] {
            if let Err(error) = self.connection.set32(self.root, atom, atom::WINDOW, list) {
                tracing::debug!(%error, "the root's lists of windows cannot be set");
            }
        }
    }
}
