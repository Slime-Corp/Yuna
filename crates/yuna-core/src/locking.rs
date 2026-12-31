//! What the session's lock does to the core
//! ([the rules](../../../docs/rules/session-lock.md)); who holds it, and the requests of its locker, are
//! `session_lock/`'s.
//!
//! - **The picture.** From the lock's request on, no image of an output is what it shows: each is
//!   drawn whole, the scene locked (`scene/mod.rs`), and the captures that waited for a frame drawn
//!   before take the next one. One drawn before and not given to its screen yet never is (`showing.rs`). The windows, the layer surfaces and the X11 menus count as hidden
//!   until the unlock, by the way that hides a window from its outputs (`frames.rs`).
//! - **The input.** The seat lets go of what held it, a menu, a drag, a button pressed; then the
//!   keyboard is the lock surface's, and nothing else is found under the pointer
//!   ([`State::hit_test`]).
//! - **`locked`** is told once every output showed a frame drawn since: each says so at the refresh
//!   its screen tells (`showing.rs`).

use smithay::backend::renderer::buffer_dimensions;
use smithay::desktop::utils::with_surfaces_surface_tree;
use smithay::utils::SERIAL_COUNTER;
use smithay::wayland::compositor::{
    BufferAssignment, SurfaceAttributes, get_role, give_role, with_states,
};
use smithay::wayland::viewporter::ViewportCachedState;
use wayland_server::protocol::wl_output::Transform;
use wayland_server::protocol::wl_surface::WlSurface;
use wayland_server::{DisplayHandle, Resource};
use yuna_motion::Change;
use yuna_types::OutputId;
use yuna_wayland::session_lock::{
    LockRequest, LockSurfaceRequest, ManagerRequest, SURFACE_ROLE, SessionLockDispatch,
};
use yuna_wayland::{Display, ObjectHandle, ObjectId, Serial};

use crate::drawing::frames::discard_presentation_feedback;
use crate::output::OutputState;
use crate::rest::DrawCause;
use crate::session_lock::{
    BufferAsked, CommitAsked, LockNumber, SessionLock, SessionLockChange, SessionLockView,
};
use crate::state::{State, has_pending_buffer, live_wl_surface, output_of_object};

/// Why a window cannot be captured, read or acted on.
pub const LOCKED: &str =
    "the seat is locked: nothing of its windows shows until its locker unlocks it";

/// What the lock's protocol reads of the core.
struct CoreView<'a> {
    display: &'a DisplayHandle,
    outputs: &'a [OutputState],
}

impl SessionLockView for CoreView<'_> {
    fn has_other_role(&self, surface: &ObjectId) -> bool {
        let surface = live_wl_surface(self.display, surface);
        let role = surface.and_then(|surface| get_role(&surface));
        role.is_some_and(|role| role != SURFACE_ROLE)
    }

    fn has_buffer(&self, surface: &ObjectId) -> bool {
        let surface = live_wl_surface(self.display, surface);
        surface.is_some_and(|surface| {
            crate::shell::has_buffer(&surface) || has_pending_buffer(&surface)
        })
    }

    fn output_of(&self, output: &ObjectId) -> Option<OutputId> {
        output_of_object(self.display, self.outputs, output)
    }

    fn size_of(&self, output: OutputId) -> Option<(u32, u32)> {
        let output = self.outputs.iter().find(|shown| shown.id == output)?;
        Some((output.rect.w.round() as u32, output.rect.h.round() as u32))
    }

    fn next_serial(&self) -> Serial {
        Serial(SERIAL_COUNTER.next_serial().into())
    }
}

impl State {
    pub(crate) fn is_locked(&self) -> bool {
        self.session_lock.is_locked()
    }

    /// Runs `ask` on the session's lock, then applies what it answers.
    fn run_session_lock<C: IntoIterator<Item = SessionLockChange>>(
        &mut self,
        ask: impl FnOnce(&mut SessionLock, &CoreView<'_>) -> C,
    ) -> bool {
        let view = CoreView {
            display: &self.display_handle,
            outputs: &self.outputs,
        };
        let changes = ask(&mut self.session_lock, &view);
        self.apply_session_lock_changes(changes)
    }

    /// Applies `changes`; true if one ends its client for an error.
    fn apply_session_lock_changes(
        &mut self,
        changes: impl IntoIterator<Item = SessionLockChange>,
    ) -> bool {
        let display = Display::from_wayland(self.display_handle.clone());
        let mut is_error = false;
        for change in changes {
            match change {
                SessionLockChange::PostError(error) => {
                    display.post_error(&error);
                    is_error = true;
                }
                SessionLockChange::Lock => self.lock_session(),
                SessionLockChange::Unlock => self.unlock_session(),
                SessionLockChange::SendLockEvent { object, event } => {
                    display.send_lock_event(&object, event);
                }
                SessionLockChange::Configure { object, configure } => {
                    self.counters.configures += 1;
                    display.configure_lock_surface(&object, configure);
                }
                SessionLockChange::AssignRole { surface } => {
                    if let Some(surface) = self.wl_surface_of(&surface) {
                        // It has none, or this one.
                        let _ = give_role(&surface, SURFACE_ROLE);
                    }
                }
                SessionLockChange::TellScale { surface, output } => {
                    if let Some(surface) = self.wl_surface_of(&surface) {
                        self.tell_preferred_scale(&surface, output);
                    }
                }
                SessionLockChange::EnterOutput { surface, output } => {
                    if let Some(surface) = self.wl_surface_of(&surface)
                        && let Some(index) = self.output_index(output)
                    {
                        let shown = &self.outputs[index].output;
                        with_surfaces_surface_tree(&surface, |it, _| shown.enter(it));
                    }
                }
                SessionLockChange::LeaveOutput { surface, output } => {
                    if let Some(surface) = self.wl_surface_of(&surface)
                        && let Some(index) = self.output_index(output)
                    {
                        let shown = &self.outputs[index].output;
                        with_surfaces_surface_tree(&surface, |it, _| shown.leave(it));
                        discard_presentation_feedback(&surface);
                        self.unshown_surface_waits(&surface);
                    }
                }
                SessionLockChange::UpdateKeyboardFocus => self.focus_keyboard(),
                SessionLockChange::ScheduleRefresh { output, content } => {
                    if content {
                        let cause = DrawCause::Commit(self.committing_client);
                        self.schedule_refresh_for_content(output, cause);
                    } else {
                        self.arm_refresh(output);
                    }
                }
            }
        }
        is_error
    }

    /// The session is locked from here: see the module's documentation.
    fn lock_session(&mut self) {
        tracing::info!("the session is locked");
        self.outputs_hold_nothing();
        self.fail_captures_of_windows();
        for (surface, _) in self.covered_layer_surfaces() {
            discard_presentation_feedback(&surface);
        }
        // Before the pointer looks for what is under it: it would wait for their source.
        self.x11_drags_end();
        self.seat_lets_go();
        self.focus_keyboard();
        self.mark_layout_changed(Change::Instant);
    }

    fn unlock_session(&mut self) {
        tracing::info!("the session is unlocked");
        self.outputs_hold_nothing();
        self.focus_keyboard();
        self.mark_layout_changed(Change::Instant);
    }

    /// What the images of the outputs hold, and their frames in flight, is no longer what they show:
    /// each is drawn whole, and the captures that waited for one of those frames take the next.
    fn outputs_hold_nothing(&mut self) {
        for index in 0..self.outputs.len() {
            self.outputs[index].target.draw_whole();
            self.supersede_flight(index);
        }
        self.captures_take_the_next_frame();
    }

    /// The lock that a frame of output `index` drawn now shows, if the output showed none of it yet.
    /// It counts though its locker died: `locked` then waits for the one that takes over.
    pub(crate) fn lock_to_show(&self, index: usize) -> Option<LockNumber> {
        let lock = self.session_lock.number();
        lock.filter(|_| self.outputs[index].showed_lock != lock)
    }

    /// Output `index` showed a frame drawn under `lock`.
    pub(crate) fn output_showed_lock(&mut self, index: usize, lock: LockNumber) {
        self.outputs[index].showed_lock = Some(lock);
        self.tell_locked();
    }

    /// Tells the locker `locked`, if every output showed the lock and it was not told yet.
    fn tell_locked(&mut self) {
        let Some(awaited) = self.session_lock.awaited() else {
            return;
        };
        let mut outputs = self.outputs.iter();
        if outputs.all(|output| output.showed_lock == Some(awaited)) {
            let told = self.session_lock.shown_everywhere();
            self.apply_session_lock_changes(told);
        }
    }

    /// The surface that output `id` shows while the session is locked, if its locker gave one.
    pub(crate) fn lock_surface_on(&self, id: OutputId) -> Option<WlSurface> {
        self.wl_surface_of(self.session_lock.shown_on(id)?)
    }

    /// The lock surface made for output `id`, shown yet or not.
    pub(crate) fn lock_surface_made_for(&self, id: OutputId) -> Option<WlSurface> {
        self.wl_surface_of(self.session_lock.made_for(id)?)
    }

    /// The surface that has the keyboard while the session is locked.
    pub(crate) fn lock_keyboard_focus(&self) -> Option<WlSurface> {
        self.wl_surface_of(self.session_lock.keyboard_focus()?)
    }

    /// The seat's pointer pressed `surface` while the session is locked.
    pub(crate) fn lock_pressed(&mut self, surface: &WlSurface) {
        let id = ObjectId::from_raw(surface.id());
        self.run_session_lock(|lock, _| lock.surface_pressed(&id));
    }

    /// The client of the lock surface `surface` asks for a commit (`waits.rs`). True if it is an
    /// error.
    pub(crate) fn lock_surface_pre_commit(&mut self, surface: &WlSurface) -> bool {
        let asked = with_states(surface, |states| {
            let mut attributes = states.cached_state.get::<SurfaceAttributes>();
            let attributes = attributes.pending();
            let mut viewport = states.cached_state.get::<ViewportCachedState>();
            let viewport = viewport.pending();
            CommitAsked {
                buffer: match &attributes.buffer {
                    Some(BufferAssignment::NewBuffer(buffer)) => {
                        BufferAsked::Attached(buffer_dimensions(buffer).map(|it| (it.w, it.h)))
                    }
                    Some(BufferAssignment::Removed) => BufferAsked::Removed,
                    None => BufferAsked::Kept,
                },
                scale: attributes.buffer_scale,
                is_turned: matches!(
                    attributes.buffer_transform,
                    Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270
                ),
                source: viewport.src.map(|it| (it.size.w, it.size.h)),
                destination: viewport.dst.map(|it| (it.w, it.h)),
            }
        });
        let id = ObjectId::from_raw(surface.id());
        self.run_session_lock(|lock, _| lock.pre_commit(&id, asked))
    }

    /// A commit applied in the tree of the lock surface `root`, `surfaces` those it applied.
    pub(crate) fn lock_surface_committed(&mut self, root: &WlSurface, surfaces: &[WlSurface]) {
        let id = ObjectId::from_raw(root.id());
        let content = std::mem::take(&mut self.committed_content);
        let has_buffer = crate::shell::has_buffer(root);
        if let Some(output) = self.session_lock.output_of(&id)
            && let Some(index) = self.output_index(output)
        {
            for surface in surfaces {
                self.outputs[index].output.enter(surface);
            }
        } else {
            discard_presentation_feedback(root);
            self.unshown_surface_waits(root);
        }
        self.run_session_lock(|lock, _| lock.surface_applied(&id, has_buffer, content));
    }

    /// The `wl_surface` of a lock surface was destroyed.
    pub(crate) fn lock_surface_gone(&mut self, surface: &WlSurface) {
        let id = ObjectId::from_raw(surface.id());
        self.run_session_lock(|lock, _| lock.surface_destroyed(&id));
        self.unshown_surface_stops_waiting(surface);
    }

    /// Output `id` changed size or scale.
    pub(crate) fn lock_output_configured(&mut self, id: OutputId) {
        self.run_session_lock(|lock, view| lock.output_configured(view, id));
    }

    /// Output `id` is about to be removed.
    pub(crate) fn lock_output_removed(&mut self, id: OutputId) {
        self.run_session_lock(|lock, _| lock.output_removed(id));
    }

    /// An output was removed, which `locked` may have waited for alone.
    pub(crate) fn lock_waits_for_one_output_less(&mut self) {
        self.tell_locked();
    }
}

impl SessionLockDispatch for State {
    fn lock_manager_request(&mut self, _: &ObjectHandle, request: ManagerRequest) {
        self.run_session_lock(|lock, _| lock.handle_manager_request(request));
        // At once with no output, or for one that takes over once all of them show the lock.
        self.tell_locked();
    }

    fn lock_request(&mut self, object: &ObjectHandle, request: LockRequest) {
        self.run_session_lock(|lock, view| lock.handle_lock_request(view, object, request));
    }

    fn lock_surface_request(&mut self, object: &ObjectHandle, request: LockSurfaceRequest) {
        self.run_session_lock(|lock, view| lock.handle_surface_request(view, object, request));
    }

    fn lock_destroyed(&mut self, object: &ObjectId) {
        self.run_session_lock(|lock, _| lock.lock_destroyed(object));
    }

    fn lock_surface_destroyed(&mut self, object: &ObjectId) {
        self.run_session_lock(|lock, _| lock.lock_surface_destroyed(object));
    }
}

yuna_wayland::delegate_session_lock!(State);
