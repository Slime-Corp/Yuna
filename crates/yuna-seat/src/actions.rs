//! The latest presses and releases that clients were sent: what shows that a request answers one.

use std::collections::VecDeque;

use yuna_types::{ClientId, SurfaceId};

use crate::Origin;

/// How many actions a seat remembers, the latest: a client answers one at once, or after a dialog's
/// few clicks and words. An older one is as if it had never been sent.
pub const MAX_ACTIONS: usize = 128;

/// A key, a button or a finger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    /// A key of a keyboard.
    Key,
    /// A button of a pointer.
    Button,
    /// A finger on a touchscreen.
    Touch,
}

/// A press or a release that a client was sent. An `enter` is none: surfaces come and go under the
/// pointer without the user doing anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Action {
    /// The serial it was sent with.
    pub serial: u32,
    /// The client it was sent to.
    pub client: ClientId,
    /// The surface that the pointer, the keyboard or the finger was on.
    pub surface: SurfaceId,
    /// Who made it.
    pub origin: Origin,
    /// What was pressed or released, put down or lifted.
    pub kind: ActionKind,
    /// Whether it was pressed, or put down.
    pub pressed: bool,
}

/// The latest [`MAX_ACTIONS`] actions, and how many there ever were.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Actions {
    count: u64,
    latest: VecDeque<Action>,
}

impl Actions {
    pub(crate) fn add(&mut self, action: Action) {
        if self.latest.len() == MAX_ACTIONS {
            self.latest.pop_front();
        }
        self.latest.push_back(action);
        self.count += 1;
    }

    /// The number of the last action, from 1; 0 before any. A serial wraps, a number does not.
    pub(crate) fn count(&self) -> u64 {
        self.count
    }

    /// The action of `serial` sent to `client`, if it is remembered, and its number.
    pub(crate) fn find(&self, serial: u32, client: ClientId) -> Option<(u64, &Action)> {
        let later = self
            .latest
            .iter()
            .rev()
            .position(|action| action.serial == serial && action.client == client)?;
        let action = &self.latest[self.latest.len() - 1 - later];
        Some((self.count - later as u64, action))
    }

    /// Whether a key was pressed after the action of `serial` sent to `client`, or that action is forgotten.
    pub(crate) fn typed_since(&self, serial: u32, client: ClientId) -> bool {
        let is_it = |action: &&Action| (action.serial, action.client) == (serial, client);
        let is_key = |action: &&Action| action.pressed && action.kind == ActionKind::Key;
        let mut latest = self.latest.iter().rev();
        latest
            .find(|action| is_it(action) || is_key(action))
            .is_none_or(|action| !is_it(&action))
    }

    /// The last key pressed, whichever client it went to.
    pub(crate) fn last_key_press(&self) -> Option<&Action> {
        self.latest
            .iter()
            .rev()
            .find(|action| action.pressed && action.kind == ActionKind::Key)
    }
}
