//! What a window and a popup have in common: the configures told, and what each commit makes current.

use std::collections::VecDeque;

use yuna_surfaces::{Buffered, UpdateNumber};
use yuna_wayland::xdg_shell::XdgSurfaceError;
use yuna_wayland::{ObjectId, ProtocolError, Serial};

use crate::layer_shell::BufferChange;

/// The most configures told to one surface that its client did not acknowledge. Past it, the last is
/// told once the client acknowledges one, so that a client that never does takes a bounded memory. A
/// game slow to answer has a quarter of a second of them at 240 Hz.
const MOST_UNACKNOWLEDGED: usize = 64;

/// A rectangle of a surface, in whole logical units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Area {
    pub at: (i32, i32),
    pub size: (i32, i32),
}

/// The configures of a surface, each with what it said.
#[derive(Debug)]
pub(super) struct Configures<S> {
    /// Those not acknowledged, the oldest first.
    sent: VecDeque<(Serial, S)>,
    /// What the last one said; none before the first, and once the surface is unmapped.
    told: Option<S>,
    /// The last one acknowledged; none as `told`.
    acknowledged: Option<(Serial, S)>,
    /// Whether one is still to send, once the client acknowledges another.
    is_owed: bool,
}

impl<S> Default for Configures<S> {
    fn default() -> Self {
        Configures {
            sent: VecDeque::new(),
            told: None,
            acknowledged: None,
            is_owed: false,
        }
    }
}

impl<S: Copy> Configures<S> {
    pub(super) fn told(&self) -> Option<S> {
        self.told
    }

    /// Notes that `state` is told, with the serial that `serial` gives, or that it is owed, when too many
    /// wait: none is told then. The first is always told, or a client unmapped with that many on their way
    /// would wait for ever; one is added so for each buffer it shows, which takes an acknowledgement.
    pub(super) fn tell(&mut self, state: S, serial: impl FnOnce() -> Serial) -> Option<Serial> {
        self.is_owed = self.told.is_some() && self.sent.len() >= MOST_UNACKNOWLEDGED;
        if self.is_owed {
            return None;
        }
        let serial = serial();
        self.sent.push_back((serial, state));
        self.told = Some(state);
        Some(serial)
    }

    /// The client acknowledges `serial`, and those told before it. False if none waits by that name.
    pub(super) fn acknowledge(&mut self, serial: Serial) -> bool {
        let Some(at) = self.sent.iter().position(|(sent, _)| *sent == serial) else {
            return false;
        };
        self.acknowledged = self.sent.drain(..=at).next_back();
        true
    }

    /// Whether one was owed, which no longer is.
    pub(super) fn take_owed(&mut self) -> bool {
        std::mem::take(&mut self.is_owed)
    }

    /// The surface is unmapped: it starts again by a first configure. Those on their way stay known, since
    /// its client cannot tell one of them from that first one, and may acknowledge either.
    fn restart(&mut self) {
        self.told = None;
        self.acknowledged = None;
        self.is_owed = false;
    }
}

/// What a surface's requests write for its next commit.
#[derive(Debug, Clone)]
pub(super) struct Doubled<S> {
    /// The window geometry its client set.
    pub geometry: Option<Area>,
    /// A window's smallest and largest sizes; 0 on an axis for none.
    pub min_size: (i32, i32),
    pub max_size: (i32, i32),
    /// The last configure acknowledged; none on a surface without a buffer.
    pub acknowledged: Option<(Serial, S)>,
}

impl<S> Default for Doubled<S> {
    fn default() -> Self {
        Doubled {
            geometry: None,
            min_size: (0, 0),
            max_size: (0, 0),
            acknowledged: None,
        }
    }
}

/// A role object, an `xdg_toplevel` or an `xdg_popup`, on its surface.
#[derive(Debug)]
pub(super) struct Role<S> {
    pub object: ObjectId,
    pub xdg_surface: ObjectId,
    /// Whether the surface has a buffer as of the last commit asked, applied or not.
    pub has_buffer: bool,
    pub configures: Configures<S>,
    doubled: Buffered<Doubled<S>>,
}

impl<S: Copy> Role<S> {
    /// One on a surface that may have a buffer already, which its client is ended for at its next commit.
    pub(super) fn new(object: ObjectId, xdg_surface: ObjectId, has_buffer: bool) -> Role<S> {
        Role {
            object,
            xdg_surface,
            has_buffer,
            configures: Configures::default(),
            doubled: Buffered::new(Doubled::default()),
        }
    }

    /// The state applied last.
    pub(super) fn current(&self) -> &Doubled<S> {
        self.doubled.current()
    }

    /// Writes the state of the commit `number`, the next.
    pub(super) fn write(&mut self, number: UpdateNumber, write: impl FnOnce(&mut Doubled<S>)) {
        write(self.doubled.pending_mut());
        self.doubled.commit(number);
    }

    /// A commit of the surface applied, whose number `commit` gives.
    pub(super) fn applied(&mut self, commit: impl FnOnce() -> UpdateNumber) {
        if self.doubled.is_waiting() {
            self.doubled.apply_through(commit());
        }
    }

    /// The client asks for a commit that does `buffer`, which nothing took yet and whose number `commit`
    /// gives. True if it unmaps the surface: all that its client set is forgotten.
    pub(super) fn pre_commit(
        &mut self,
        buffer: BufferChange,
        commit: impl FnOnce() -> UpdateNumber,
    ) -> Result<bool, ProtocolError> {
        let has_buffer = match buffer {
            BufferChange::Attached => true,
            BufferChange::Removed => false,
            BufferChange::Kept => self.has_buffer,
        };
        let had_buffer = std::mem::replace(&mut self.has_buffer, has_buffer);
        if has_buffer {
            let Some(acknowledged) = self.configures.acknowledged else {
                return Err(XdgSurfaceError::UnconfiguredBuffer.on(
                    self.xdg_surface.clone(),
                    "the surface has a buffer before its first ack_configure",
                ));
            };
            let before = self.doubled.pending().acknowledged;
            if before.map(|(serial, _)| serial) != Some(acknowledged.0) {
                self.write(commit(), |state| state.acknowledged = Some(acknowledged));
            }
            return Ok(false);
        }
        if had_buffer {
            self.configures.restart();
            self.write(commit(), |state| *state = Doubled::default());
        }
        Ok(had_buffer)
    }
}
