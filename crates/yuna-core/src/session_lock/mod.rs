//! `ext-session-lock-v1` (version 1): who holds the lock, and the surfaces it shows
//! ([the rules](../../../../docs/rules/session-lock.md)), in the shape of a protocol module
//! ([the shape](../../../../docs/rules/protocol-modules.md)).
//!
//! - **One lock is kept, the session's.** Any other `ext_session_lock_v1` is *inert*: one refused, or
//!   one that ended. Nothing is kept of it, nor of its surfaces, so that no client makes this module
//!   grow; what it asks changes nothing.
//! - **A session is locked from the request on**, before its locker is told: the core hides it at once,
//!   and says when every output showed a frame drawn since ([`SessionLock::shown_everywhere`]).
//! - **A lock outlives its locker.** Only `unlock_and_destroy` ends it, or a `destroy` before `locked`
//!   was sent, which gives up a lock that hid nothing yet.
//! - **A surface shows on one output, at its size**: a commit of any other is its client's error.
//!   The size is told once when it is made, then each time it changes.

use std::collections::VecDeque;

use yuna_types::OutputId;
use yuna_wayland::session_lock::{
    Configure, LockError, LockEvent, LockRequest, LockSurfaceError, LockSurfaceRequest,
    ManagerRequest,
};
use yuna_wayland::{ObjectHandle, ObjectId, ProtocolError, Serial};

/// The most sizes told to one surface that its client did not acknowledge. Past it, the last is told
/// once the client acknowledges one, so that a client that never does takes a bounded memory.
const MOST_UNACKNOWLEDGED: usize = 32;

/// What this module reads of the core.
pub(crate) trait SessionLockView {
    /// Whether `surface` has another role than a lock surface's.
    fn has_other_role(&self, surface: &ObjectId) -> bool;

    /// Whether `surface` has a buffer, committed or only attached.
    fn has_buffer(&self, surface: &ObjectId) -> bool;

    /// The output that a client's `wl_output` names, if it is still there.
    fn output_of(&self, output: &ObjectId) -> Option<OutputId>;

    /// The size of `output` in whole logical units, if it is still there.
    fn size_of(&self, output: OutputId) -> Option<(u32, u32)>;

    /// A new serial.
    fn next_serial(&self) -> Serial;
}

/// What the core is to do, before the request returns.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SessionLockChange {
    /// End a client for a protocol error.
    PostError(ProtocolError),
    /// The session is locked from now on: hide it, and cut its input.
    Lock,
    /// The session is unlocked.
    Unlock,
    /// Send an event of a lock.
    SendLockEvent { object: ObjectId, event: LockEvent },
    /// Tell a lock surface its size.
    Configure {
        object: ObjectId,
        configure: Configure,
    },
    /// Give `surface` the role of a lock surface.
    AssignRole { surface: ObjectId },
    /// Tell `surface` the scale of `output`, which it will show on.
    TellScale { surface: ObjectId, output: OutputId },
    /// `surface` shows on `output` from now on.
    EnterOutput { surface: ObjectId, output: OutputId },
    /// `surface` no longer shows on `output`.
    LeaveOutput { surface: ObjectId, output: OutputId },
    /// Give the keyboard to the surface that has it now ([`SessionLock::keyboard_focus`]).
    UpdateKeyboardFocus,
    /// Arm the next refresh of `output`; `content` says that it has something new to draw.
    ScheduleRefresh { output: OutputId, content: bool },
}

/// Which lock of the session it is: each that begins has its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LockNumber(u64);

/// A commit that a client asks of a lock surface, as it would be once applied.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CommitAsked {
    pub buffer: BufferAsked,
    /// Its `buffer_scale`.
    pub scale: i32,
    /// Whether its `buffer_transform` swaps the width and the height.
    pub is_turned: bool,
    /// The size of its viewport's source, and its destination.
    pub source: Option<(f64, f64)>,
    pub destination: Option<(i32, i32)>,
}

/// What a commit does to its surface's buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BufferAsked {
    /// It attaches one, of this size in pixels; none when that is not known, its client having
    /// destroyed it.
    Attached(Option<(i32, i32)>),
    /// It takes away the one there was.
    Removed,
    /// It leaves it as it is.
    Kept,
}

impl CommitAsked {
    /// The size of the surface with a buffer of `buffer` pixels, in logical units.
    fn size_with(&self, buffer: (i32, i32)) -> (i32, i32) {
        if let Some(destination) = self.destination {
            return destination;
        }
        if let Some((width, height)) = self.source {
            // Whole without a destination, or its client is ended for it.
            return (width as i32, height as i32);
        }
        let scale = self.scale.max(1);
        let (width, height) = (buffer.0 / scale, buffer.1 / scale);
        if self.is_turned {
            (height, width)
        } else {
            (width, height)
        }
    }
}

/// The session's lock, if it is locked.
#[derive(Debug, Default)]
pub(crate) struct SessionLock {
    held: Option<Lock>,
    /// The number of the last one.
    last: u64,
}

#[derive(Debug)]
struct Lock {
    number: LockNumber,
    /// None once its locker is dead.
    holder: Option<Holder>,
    /// The holder's, one an output at most: those that show, in the order they came to, then the others.
    surfaces: Vec<LockSurface>,
    /// The surface pressed last, which takes the keyboard.
    pressed: Option<ObjectId>,
}

/// The `ext_session_lock_v1` that may unlock.
#[derive(Debug)]
struct Holder {
    object: ObjectId,
    /// Whether it was sent `locked`.
    is_told: bool,
    /// Whether it took over from a dead one: giving it up does not unlock.
    relieves: bool,
}

#[derive(Debug)]
struct LockSurface {
    object: ObjectId,
    surface: ObjectId,
    output: OutputId,
    /// The sizes told and not acknowledged, the oldest first.
    unacknowledged: VecDeque<(Serial, (u32, u32))>,
    /// The last size told.
    told: Option<(u32, u32)>,
    /// Whether a size is still to tell, once its client acknowledges one.
    owes_size: bool,
    /// The last size acknowledged.
    acknowledged: Option<(u32, u32)>,
    /// The size of the buffer it has as of its last commit, in pixels, if that is known; none before
    /// its first.
    buffer: Option<Option<(i32, i32)>>,
    /// Whether a commit with a buffer applied.
    is_shown: bool,
}

impl LockSurface {
    /// Tells its client the size of its output, if that is news.
    fn configure(&mut self, view: &impl SessionLockView) -> Option<SessionLockChange> {
        let size = view.size_of(self.output)?;
        self.owes_size = false;
        if self.told == Some(size) {
            return None;
        }
        if self.unacknowledged.len() >= MOST_UNACKNOWLEDGED {
            self.owes_size = true;
            return None;
        }
        let serial = view.next_serial();
        self.unacknowledged.push_back((serial, size));
        self.told = Some(size);
        Some(SessionLockChange::Configure {
            object: self.object.clone(),
            configure: Configure {
                serial,
                width: size.0,
                height: size.1,
            },
        })
    }

    /// What its going changes.
    fn left(self) -> [SessionLockChange; 2] {
        [
            SessionLockChange::LeaveOutput {
                surface: self.surface,
                output: self.output,
            },
            SessionLockChange::ScheduleRefresh {
                output: self.output,
                content: self.is_shown,
            },
        ]
    }
}

impl SessionLock {
    pub(crate) fn is_locked(&self) -> bool {
        self.held.is_some()
    }

    /// The lock that the session is under.
    pub(crate) fn number(&self) -> Option<LockNumber> {
        self.held.as_ref().map(|lock| lock.number)
    }

    /// The lock whose holder waits to be told `locked`.
    pub(crate) fn awaited(&self) -> Option<LockNumber> {
        let lock = self.held.as_ref()?;
        let holder = lock.holder.as_ref()?;
        (!holder.is_told).then_some(lock.number)
    }

    /// The surface that `output` shows.
    pub(crate) fn shown_on(&self, output: OutputId) -> Option<&ObjectId> {
        let mut surfaces = self.held.as_ref()?.surfaces.iter();
        let shown = surfaces.find(|it| it.output == output && it.is_shown)?;
        Some(&shown.surface)
    }

    /// The surface made for `output`, shown yet or not.
    pub(crate) fn made_for(&self, output: OutputId) -> Option<&ObjectId> {
        let mut surfaces = self.held.as_ref()?.surfaces.iter();
        Some(&surfaces.find(|it| it.output == output)?.surface)
    }

    /// The output of the lock surface `surface`, shown yet or not.
    pub(crate) fn output_of(&self, surface: &ObjectId) -> Option<OutputId> {
        let mut surfaces = self.held.as_ref()?.surfaces.iter();
        Some(surfaces.find(|it| it.surface == *surface)?.output)
    }

    /// The surface that has the keyboard while the session is locked: the one pressed last, else the
    /// first shown.
    pub(crate) fn keyboard_focus(&self) -> Option<&ObjectId> {
        let lock = self.held.as_ref()?;
        let shown = || lock.surfaces.iter().filter(|it| it.is_shown);
        let pressed = shown().find(|it| lock.pressed.as_ref() == Some(&it.surface));
        pressed.or_else(|| shown().next()).map(|it| &it.surface)
    }

    pub(crate) fn handle_manager_request(
        &mut self,
        request: ManagerRequest,
    ) -> Vec<SessionLockChange> {
        let ManagerRequest::Lock { id } = request else {
            return Vec::new();
        };
        let object = id.into_handle().id().clone();
        match &mut self.held {
            Some(Lock {
                holder: Some(_), ..
            }) => vec![SessionLockChange::SendLockEvent {
                object,
                event: LockEvent::Finished,
            }],
            // Its locker is dead. Any other takes over, since nothing names the one that may; a
            // desktop's configuration does, and is to be asked here (ADR-0108, Stage 2b).
            Some(lock) => {
                lock.holder = Some(Holder {
                    object,
                    is_told: false,
                    relieves: true,
                });
                Vec::new()
            }
            None => {
                self.last += 1;
                self.held = Some(Lock {
                    number: LockNumber(self.last),
                    holder: Some(Holder {
                        object,
                        is_told: false,
                        relieves: false,
                    }),
                    surfaces: Vec::new(),
                    pressed: None,
                });
                vec![SessionLockChange::Lock]
            }
        }
    }

    /// Every output showed a frame drawn since the session is locked: its holder is told, once.
    pub(crate) fn shown_everywhere(&mut self) -> Option<SessionLockChange> {
        let holder = self.held.as_mut()?.holder.as_mut()?;
        if std::mem::replace(&mut holder.is_told, true) {
            return None;
        }
        Some(SessionLockChange::SendLockEvent {
            object: holder.object.clone(),
            event: LockEvent::Locked,
        })
    }

    pub(crate) fn handle_lock_request(
        &mut self,
        view: &impl SessionLockView,
        object: &ObjectHandle,
        request: LockRequest,
    ) -> Vec<SessionLockChange> {
        let error = |error: LockError, why| {
            vec![SessionLockChange::PostError(
                error.on(object.id().clone(), why),
            )]
        };
        let lock = self.held_by(object.id());
        let holder = lock.as_ref().and_then(|lock| lock.holder.as_ref());
        let (is_told, relieves) =
            holder.map_or((false, false), |holder| (holder.is_told, holder.relieves));
        match request {
            LockRequest::Destroy if is_told => {
                // Its client is ended: `lock_destroyed` leaves the session locked.
                error(LockError::InvalidDestroy, "the session is locked")
            }
            LockRequest::Destroy => match lock {
                Some(_) if relieves => self.lose_holder(),
                Some(_) => self.unlock(),
                None => Vec::new(),
            },
            LockRequest::UnlockAndDestroy if is_told => self.unlock(),
            LockRequest::UnlockAndDestroy => {
                error(LockError::InvalidUnlock, "locked was never sent")
            }
            LockRequest::GetLockSurface {
                id,
                surface,
                output,
            } => {
                if view.has_other_role(&surface) || self.output_of(&surface).is_some() {
                    return error(LockError::Role, "the surface already has a role");
                }
                if view.has_buffer(&surface) {
                    return error(
                        LockError::AlreadyConstructed,
                        "the surface already has a buffer attached or committed",
                    );
                }
                let mut changes = vec![SessionLockChange::AssignRole {
                    surface: surface.clone(),
                }];
                // An output that went shows nothing, and an inert lock's surface neither.
                let (Some(output), Some(lock)) =
                    (view.output_of(&output), self.held_by(object.id()))
                else {
                    return changes;
                };
                if lock.surfaces.iter().any(|it| it.output == output) {
                    return error(
                        LockError::DuplicateOutput,
                        "the output already has a lock surface",
                    );
                }
                let mut made = LockSurface {
                    object: id.into_handle().id().clone(),
                    surface: surface.clone(),
                    output,
                    unacknowledged: VecDeque::new(),
                    told: None,
                    owes_size: false,
                    acknowledged: None,
                    buffer: None,
                    is_shown: false,
                };
                // The scale first, so that its client draws once, at the right one.
                changes.push(SessionLockChange::TellScale { surface, output });
                changes.extend(made.configure(view));
                lock.surfaces.push(made);
                changes
            }
        }
    }

    pub(crate) fn handle_surface_request(
        &mut self,
        view: &impl SessionLockView,
        object: &ObjectHandle,
        request: LockSurfaceRequest,
    ) -> Vec<SessionLockChange> {
        let serial = match request {
            LockSurfaceRequest::Destroy => return self.lock_surface_destroyed(object.id()),
            LockSurfaceRequest::AckConfigure { serial } => serial,
        };
        let Some(shown) = self.surface_mut(|it| it.object == *object.id()) else {
            return Vec::new();
        };
        let mut told = shown.unacknowledged.iter();
        let Some(at) = told.position(|(told, _)| *told == serial) else {
            return vec![SessionLockChange::PostError(
                LockSurfaceError::InvalidSerial.on(
                    object.id().clone(),
                    "the serial is of no configure that waits to be acknowledged",
                ),
            )];
        };
        shown.acknowledged = shown
            .unacknowledged
            .drain(..=at)
            .next_back()
            .map(|(_, it)| it);
        let owed = shown.owes_size.then(|| shown.configure(view)).flatten();
        owed.into_iter().collect()
    }

    /// The client of `surface` asks for a commit, which nothing took yet: the error it is, if it is
    /// one.
    pub(crate) fn pre_commit(
        &mut self,
        surface: &ObjectId,
        asked: CommitAsked,
    ) -> Option<SessionLockChange> {
        let shown = self.surface_mut(|it| it.surface == *surface)?;
        let object = shown.object.clone();
        let error = |error: LockSurfaceError, why| {
            Some(SessionLockChange::PostError(error.on(object, why)))
        };
        let Some(wanted) = shown.acknowledged else {
            return error(
                LockSurfaceError::CommitBeforeFirstAck,
                "the surface is committed before its first ack_configure",
            );
        };
        match asked.buffer {
            BufferAsked::Attached(size) => shown.buffer = Some(size),
            BufferAsked::Removed => shown.buffer = None,
            BufferAsked::Kept => {}
        }
        let Some(buffer) = shown.buffer else {
            return error(
                LockSurfaceError::NullBuffer,
                "the surface is committed without a buffer",
            );
        };
        let (width, height) = asked.size_with(buffer?);
        let is_as_told =
            u32::try_from(width) == Ok(wanted.0) && u32::try_from(height) == Ok(wanted.1);
        if is_as_told {
            return None;
        }
        error(
            LockSurfaceError::DimensionsMismatch,
            "the surface has another size than the configure acknowledged",
        )
    }

    /// A commit applied in the tree of the lock surface `surface`, which `has_buffer`; `content` says
    /// that it brought something new to draw.
    pub(crate) fn surface_applied(
        &mut self,
        surface: &ObjectId,
        has_buffer: bool,
        content: bool,
    ) -> Vec<SessionLockChange> {
        let Some(Lock { surfaces, .. }) = &mut self.held else {
            return Vec::new();
        };
        let Some(at) = surfaces.iter().position(|it| it.surface == *surface) else {
            return Vec::new();
        };
        let output = surfaces[at].output;
        let mut changes = Vec::new();
        if has_buffer && !surfaces[at].is_shown {
            // Those that show come first, in the order they came to.
            let shown = surfaces.iter().filter(|it| it.is_shown).count();
            surfaces[at].is_shown = true;
            surfaces[shown..=at].rotate_right(1);
            changes.push(SessionLockChange::EnterOutput {
                surface: surface.clone(),
                output,
            });
            changes.push(SessionLockChange::UpdateKeyboardFocus);
        }
        changes.push(SessionLockChange::ScheduleRefresh { output, content });
        changes
    }

    /// The lock surface `surface` was pressed: it takes the keyboard.
    pub(crate) fn surface_pressed(&mut self, surface: &ObjectId) -> Vec<SessionLockChange> {
        let before = self.keyboard_focus().cloned();
        if let Some(lock) = &mut self.held {
            lock.pressed = Some(surface.clone());
        }
        if self.keyboard_focus() == before.as_ref() {
            return Vec::new();
        }
        vec![SessionLockChange::UpdateKeyboardFocus]
    }

    /// An `ext_session_lock_v1` was destroyed. The holder's, neither given up nor unlocked, is a dead
    /// locker's: the session stays locked.
    pub(crate) fn lock_destroyed(&mut self, object: &ObjectId) -> Vec<SessionLockChange> {
        if self.held_by(object).is_some() {
            self.lose_holder()
        } else {
            Vec::new()
        }
    }

    pub(crate) fn lock_surface_destroyed(&mut self, object: &ObjectId) -> Vec<SessionLockChange> {
        self.take_out(|it| it.object == *object)
    }

    /// The `wl_surface` `surface` was destroyed.
    pub(crate) fn surface_destroyed(&mut self, surface: &ObjectId) -> Vec<SessionLockChange> {
        self.take_out(|it| it.surface == *surface)
    }

    /// `output` changed size or scale.
    pub(crate) fn output_configured(
        &mut self,
        view: &impl SessionLockView,
        output: OutputId,
    ) -> Option<SessionLockChange> {
        self.surface_mut(|it| it.output == output)?.configure(view)
    }

    /// `output` is being removed: its surface shows nowhere any more.
    pub(crate) fn output_removed(&mut self, output: OutputId) -> Vec<SessionLockChange> {
        self.take_out(|it| it.output == output)
    }

    /// The session's lock, if `object` holds it.
    fn held_by(&mut self, object: &ObjectId) -> Option<&mut Lock> {
        self.held.as_mut().filter(|lock| {
            let holder = lock.holder.as_ref();
            holder.is_some_and(|holder| holder.object == *object)
        })
    }

    fn surface_mut(&mut self, is_it: impl Fn(&LockSurface) -> bool) -> Option<&mut LockSurface> {
        let mut surfaces = self.held.as_mut()?.surfaces.iter_mut();
        surfaces.find(|it| is_it(it))
    }

    /// Takes out the surface that `is_it` names.
    fn take_out(&mut self, is_it: impl Fn(&LockSurface) -> bool) -> Vec<SessionLockChange> {
        let Some(lock) = &mut self.held else {
            return Vec::new();
        };
        let Some(at) = lock.surfaces.iter().position(is_it) else {
            return Vec::new();
        };
        let mut changes = Vec::from(lock.surfaces.remove(at).left());
        changes.push(SessionLockChange::UpdateKeyboardFocus);
        changes
    }

    /// The holder is no more, and the session stays locked, showing nothing.
    fn lose_holder(&mut self) -> Vec<SessionLockChange> {
        let Some(lock) = &mut self.held else {
            return Vec::new();
        };
        lock.holder = None;
        lock.pressed = None;
        let surfaces = std::mem::take(&mut lock.surfaces);
        let mut changes: Vec<_> = surfaces.into_iter().flat_map(LockSurface::left).collect();
        changes.push(SessionLockChange::UpdateKeyboardFocus);
        changes
    }

    fn unlock(&mut self) -> Vec<SessionLockChange> {
        let mut changes = self.lose_holder();
        self.held = None;
        changes.push(SessionLockChange::Unlock);
        changes
    }
}

#[cfg(test)]
mod tests;
