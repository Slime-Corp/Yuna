//! `wlr-layer-shell-unstable-v1` (version 5), written in Yuna's protocol-module shape (M2.21).
//!
//! # Shape
//!
//! - Names only `yuna_wayland`, `yuna_surfaces`, and `yuna_types`: neither Smithay, nor
//!   `wayland-server`, nor `State`.
//! - Holds all layer-surface state in its own store, keyed by `yuna_wayland::ObjectId`, never in
//!   the library's object user data.
//! - Reads the rest of the compositor through the narrow read-only [`LayerShellView`] trait, and
//!   returns a list of typed [`LayerShellChange`] values that the core applies immediately before
//!   the request returns.
//! - Double-buffered state (`layer`, `desired_size`, `anchor`, `exclusive_zone`, `exclusive_edge`,
//!   `margin`, `keyboard_interactivity`) uses [`Buffered`], applied when the surface's commit
//!   applies.
//! - Pre-commit protocol checks ([`LayerShell::pre_commit`]) run before Smithay commits the
//!   surface; on error, the surface is marked failed so the following commit applies nothing.
//!
//! A popup that `get_popup` gives a layer surface is xdg-shell's (`xdg_shell/`), which is told its parent;
//! `popups.rs` opens and places it.

mod place;

use std::collections::HashMap;
use std::time::Duration;

use rustc_hash::FxHashMap;
use yuna_surfaces::{Buffered, UpdateNumber};
use yuna_types::OutputId;
use yuna_wayland::layer_shell::{
    Anchor, KeyboardInteractivity, Layer, Margin, ShellError, ShellRequest, SurfaceError,
    SurfaceEvent, SurfaceRequest,
};
use yuna_wayland::{ClientId, ObjectHandle, ObjectId, ProtocolError, Serial};

use place::{OutputZone, PlaceInput, arrange_output};

/// The most live layer surfaces one client may create at once (ADR-0131): a shell that puts a
/// background, a bar, a dock and an overlay on each of 16 outputs. Past this bound, a new layer
/// surface is sent `closed` immediately and not stored.
pub const MAX_LAYER_SURFACES_PER_CLIENT: usize = 64;

/// The most live layer surfaces Yuna holds across all clients (ADR-0131): four such shells, as each
/// commit of one looks at all of them.
pub const MAX_LAYER_SURFACES: usize = 256;

/// Narrow read-only view of the core that the layer-shell module reads while handling a request or
/// commit.
pub(crate) trait LayerShellView {
    /// Whether `surface` already has another Wayland role assigned (not `zwlr_layer_surface_v1`).
    fn surface_has_other_role(&self, surface: &ObjectId) -> bool;

    /// Whether `surface` currently has a committed buffer.
    fn surface_has_buffer(&self, surface: &ObjectId) -> bool;

    /// Whether `surface` currently has a pending (uncommitted) buffer attached.
    fn surface_has_pending_buffer(&self, surface: &ObjectId) -> bool;

    /// Resolves a client's `wl_output` object handle to its [`OutputId`], if still live.
    fn output_of(&self, output: &ObjectId) -> Option<OutputId>;

    /// The seat's active output (or first output), used when `get_layer_surface` passes `NULL`.
    fn default_output(&self) -> Option<OutputId>;

    /// Whether the seat focuses a window.
    fn a_window_is_focused(&self) -> bool;

    /// Logical `(width, height)` of `output`, if it exists.
    fn output_logical_size(&self, output: OutputId) -> Option<(i32, i32)>;

    /// The commit number that will take `surface`'s next commit.
    fn next_commit(&self, surface: &ObjectId) -> UpdateNumber;

    /// Allocates the next Wayland serial for a `configure` event.
    fn next_serial(&self) -> Serial;
}

/// Typed changes returned by [`LayerShell`] and applied immediately by the core.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LayerShellChange {
    /// Post a protocol error on a client's object, ending that client alone.
    PostError(ProtocolError),
    /// Assign `zwlr_layer_surface_v1` as `surface`'s role.
    AssignRole { surface: ObjectId },
    /// Send a `zwlr_layer_surface_v1` event (`configure` or `closed`).
    SendEvent {
        object: ObjectId,
        event: SurfaceEvent,
    },
    /// Enter `surface`'s tree on `output` and tell its preferred scale.
    EnterOutput { surface: ObjectId, output: OutputId },
    /// Leave `surface`'s tree from `output`.
    LeaveOutput { surface: ObjectId, output: OutputId },
    /// Tell `surface`'s tree `output`'s preferred scale before its first buffer.
    TellScale { surface: ObjectId, output: OutputId },
    /// Update `output`'s reserved exclusive-zone insets in the layout model.
    SetOutputInsets {
        output: OutputId,
        top: f64,
        right: f64,
        bottom: f64,
        left: f64,
    },
    /// Re-evaluate the seat's keyboard focus.
    UpdateKeyboardFocus,
    /// Arm a refresh on `output` (`content` is true when visuals changed). With
    /// `under_fullscreen`, all that changed is in the layers a fullscreen window hides: nothing is
    /// to draw while one covers the output.
    ScheduleRefresh {
        output: OutputId,
        content: bool,
        under_fullscreen: bool,
    },
    /// The `xdg_popup` `popup`, made without a parent, is `surface`'s; no surface's when that is gone.
    PopupGiven {
        popup: ObjectId,
        surface: Option<ObjectId>,
    },
}

/// Double-buffered properties of a `zwlr_layer_surface_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SurfaceState {
    layer: Layer,
    desired_size: (u32, u32),
    anchor: Anchor,
    exclusive_zone: i32,
    exclusive_edge: Anchor,
    margin: Margin,
    keyboard_interactivity: KeyboardInteractivity,
}

impl SurfaceState {
    fn new(layer: Layer) -> SurfaceState {
        SurfaceState {
            layer,
            desired_size: (0, 0),
            anchor: Anchor::NONE,
            exclusive_zone: 0,
            exclusive_edge: Anchor::NONE,
            margin: Margin::default(),
            keyboard_interactivity: KeyboardInteractivity::None,
        }
    }

    /// Whether any layout-affecting field differs from `other`.
    fn layout_differs(&self, other: &SurfaceState) -> bool {
        self.layer != other.layer
            || self.desired_size != other.desired_size
            || self.anchor != other.anchor
            || self.exclusive_zone != other.exclusive_zone
            || self.exclusive_edge != other.exclusive_edge
            || self.margin != other.margin
    }
}

/// What a commit does to its surface's buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BufferChange {
    /// It attaches one.
    Attached,
    /// It takes away the one there was, if any.
    Removed,
    /// It leaves it as it is.
    Kept,
}

/// The `configure` events sent to a layer surface since its creation. They are counted across an
/// unmap: a client cannot tell one that was on its way when it unmapped from the first one of its
/// next mapping, and may acknowledge either.
#[derive(Debug, Clone, Copy)]
struct Sent {
    /// The serial of the first one.
    first: Serial,
    /// The serial of the last one.
    last: Serial,
}

impl Sent {
    /// Whether `serial` is from the first to the last sent. Serials count up and wrap; those that
    /// went to other objects meanwhile pass too, which harms nobody.
    fn covers(&self, serial: Serial) -> bool {
        serial.0.wrapping_sub(self.first.0) <= self.last.0.wrapping_sub(self.first.0)
    }
}

/// One live `zwlr_layer_surface_v1` in Yuna's store.
#[derive(Debug)]
struct Record {
    /// Monotonically increasing creation sequence, for deterministic stacking within a layer.
    order: u64,
    /// Monotonically increasing map/focus sequence, so the latest exclusive surface wins focus.
    focus_order: u64,
    client: ClientId,
    object: ObjectId,
    surface: ObjectId,
    output: OutputId,
    /// The layer it was created in, which it returns to once unmapped.
    created_in: Layer,
    state: Buffered<SurfaceState>,
    /// The `configure` events sent, if any was.
    sent: Option<Sent>,
    /// Whether one was sent since its creation or its last unmap.
    configured: bool,
    /// Whether the client acknowledged one since then, and so may attach a buffer.
    acknowledged: bool,
    /// Whether it has a buffer as of its last commit, which may not have applied yet.
    has_buffer: bool,
    /// Whether the surface currently has a buffer attached and is shown.
    mapped: bool,
    /// Closed by the compositor (e.g. output removed) or failed a protocol check: further
    /// requests and commits are ignored.
    closed: bool,
    /// Last `(width, height)` sent in `configure`.
    last_configure: Option<(u32, u32)>,
    /// Output-local top-left position `(x, y)` in logical units, updated when arranged.
    position: (i32, i32),
    /// When its frame callbacks were last sent.
    called_back: Option<Duration>,
}

impl Record {
    fn is_shown(&self) -> bool {
        self.mapped && !self.closed
    }

    /// Whether a fullscreen window that covers its output hides it.
    fn is_under_fullscreen(&self) -> bool {
        self.state.current().layer != Layer::Overlay
    }
}

/// A mapped layer surface as read by rendering, hit-testing and frame callbacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MappedLayer<'a> {
    pub surface: &'a ObjectId,
    /// Output-local top-left corner `(x, y)` in logical units.
    pub position: (i32, i32),
}

/// The `wlr-layer-shell-unstable-v1` protocol module's state.
#[derive(Debug, Default)]
pub(crate) struct LayerShell {
    /// Next creation order number.
    next_order: u64,
    /// Next focus-priority sequence number.
    next_focus_order: u64,
    /// Records by `zwlr_layer_surface_v1` object id.
    by_object: HashMap<ObjectId, Record>,
    /// Index from `wl_surface` object id to its live `zwlr_layer_surface_v1` object id.
    by_surface: HashMap<ObjectId, ObjectId>,
    /// Number of live records per client, for [`MAX_LAYER_SURFACES_PER_CLIENT`].
    per_client: HashMap<ClientId, usize>,
    /// Last working-area insets sent to the layout per output, so unchanged insets do not mark
    /// the layout dirty.
    output_insets: FxHashMap<OutputId, OutputZone>,
    /// The outputs that a fullscreen window covers, or is about to once its motion ends: a surface
    /// under it does not take the keyboard, which nothing on the screen would explain.
    covered: Vec<OutputId>,
    /// The `wl_surface` currently holding click-driven `on_demand` (or lower-layer `exclusive`)
    /// keyboard focus, if any.
    on_demand_focus: Option<ObjectId>,
}

impl LayerShell {
    /// Handles a request on `zwlr_layer_shell_v1`.
    pub(crate) fn handle_shell_request(
        &mut self,
        view: &impl LayerShellView,
        object: &ObjectHandle,
        request: ShellRequest,
    ) -> Vec<LayerShellChange> {
        let mut changes = Vec::new();
        let ShellRequest::GetLayerSurface {
            id,
            surface,
            output,
            layer,
            // Nothing reads it yet.
            namespace: _,
        } = request
        else {
            return changes;
        };

        let Ok(layer) = Layer::from_wire(layer) else {
            changes.push(LayerShellChange::PostError(
                ShellError::InvalidLayer.on(object.id().clone(), "invalid layer value"),
            ));
            return changes;
        };

        if self.by_surface.contains_key(&surface) || view.surface_has_other_role(&surface) {
            changes.push(LayerShellChange::PostError(
                ShellError::Role.on(object.id().clone(), "the surface already has a role"),
            ));
            return changes;
        }

        if view.surface_has_buffer(&surface) || view.surface_has_pending_buffer(&surface) {
            changes.push(LayerShellChange::PostError(
                ShellError::AlreadyConstructed.on(
                    object.id().clone(),
                    "the surface already has a buffer attached or committed",
                ),
            ));
            return changes;
        }

        // Resolve the output: an explicit output that is gone, or no output on the seat at all,
        // closes the layer surface immediately.
        let resolved_output = match output {
            Some(ref output_obj) => view.output_of(output_obj),
            None => view.default_output(),
        };
        let Some(output_id) = resolved_output else {
            changes.push(LayerShellChange::AssignRole { surface });
            changes.push(LayerShellChange::SendEvent {
                object: id.id().clone(),
                event: SurfaceEvent::Closed,
            });
            return changes;
        };

        // Enforce per-client and global caps (ADR-0131) without ending the client.
        let client_count = self.per_client.get(object.client()).copied().unwrap_or(0);
        if self.by_object.len() >= MAX_LAYER_SURFACES
            || client_count >= MAX_LAYER_SURFACES_PER_CLIENT
        {
            tracing::warn!(
                total = self.by_object.len(),
                of_client = client_count,
                "a layer surface is closed immediately: past the bound of layer surfaces"
            );
            changes.push(LayerShellChange::AssignRole { surface });
            changes.push(LayerShellChange::SendEvent {
                object: id.id().clone(),
                event: SurfaceEvent::Closed,
            });
            return changes;
        }

        let order = self.next_order;
        self.next_order += 1;
        let object_id = id.id().clone();
        let client = id.client().clone();
        let initial = SurfaceState::new(layer);
        let mut buffered = Buffered::new(initial.clone());
        *buffered.pending_mut() = initial;

        self.by_surface.insert(surface.clone(), object_id.clone());
        *self.per_client.entry(client.clone()).or_default() += 1;
        self.by_object.insert(
            object_id,
            Record {
                order,
                focus_order: 0,
                client,
                object: id.into_handle().id().clone(),
                surface: surface.clone(),
                output: output_id,
                created_in: layer,
                state: buffered,
                sent: None,
                configured: false,
                acknowledged: false,
                has_buffer: false,
                mapped: false,
                closed: false,
                last_configure: None,
                position: (0, 0),
                called_back: None,
            },
        );

        changes.push(LayerShellChange::AssignRole {
            surface: surface.clone(),
        });
        changes.push(LayerShellChange::TellScale {
            surface,
            output: output_id,
        });
        changes
    }

    /// Handles a request on `zwlr_layer_surface_v1`.
    pub(crate) fn handle_surface_request(
        &mut self,
        view: &impl LayerShellView,
        object: &ObjectHandle,
        request: SurfaceRequest,
    ) -> Vec<LayerShellChange> {
        let mut changes = Vec::new();
        if matches!(request, SurfaceRequest::Destroy) {
            self.remove_by_object(view, object.id(), &mut changes);
            return changes;
        }

        if let SurfaceRequest::GetPopup { popup } = request {
            let record = self.by_object.get(object.id());
            let surface = record.map(|record| record.surface.clone());
            changes.push(LayerShellChange::PopupGiven { popup, surface });
            return changes;
        }

        let Some(record) = self.by_object.get_mut(object.id()) else {
            return changes;
        };
        if record.closed {
            return changes;
        }

        let next_commit = view.next_commit(&record.surface);
        match request {
            SurfaceRequest::SetSize { width, height } => {
                record.state.pending_mut().desired_size = (width, height);
                record.state.commit(next_commit);
            }
            SurfaceRequest::SetAnchor { anchor } => match Anchor::from_wire(anchor) {
                Ok(anchor) => {
                    record.state.pending_mut().anchor = anchor;
                    record.state.commit(next_commit);
                }
                Err(_) => {
                    record.closed = true;
                    changes.push(LayerShellChange::PostError(
                        SurfaceError::InvalidAnchor
                            .on(object.id().clone(), "invalid anchor bitfield"),
                    ));
                }
            },
            SurfaceRequest::SetExclusiveZone { zone } => {
                record.state.pending_mut().exclusive_zone = zone;
                record.state.commit(next_commit);
            }
            SurfaceRequest::SetMargin {
                top,
                right,
                bottom,
                left,
            } => {
                record.state.pending_mut().margin = Margin {
                    top,
                    right,
                    bottom,
                    left,
                };
                record.state.commit(next_commit);
            }
            SurfaceRequest::SetKeyboardInteractivity { interactivity } => {
                match KeyboardInteractivity::from_wire(interactivity, object.version()) {
                    Ok(interactivity) => {
                        record.state.pending_mut().keyboard_interactivity = interactivity;
                        record.state.commit(next_commit);
                    }
                    Err(_) => {
                        record.closed = true;
                        changes.push(LayerShellChange::PostError(
                            SurfaceError::InvalidKeyboardInteractivity
                                .on(object.id().clone(), "invalid keyboard interactivity value"),
                        ));
                    }
                }
            }
            SurfaceRequest::AckConfigure { serial } => {
                // Not part of the commit: it only lets the client attach a buffer from now on. The
                // protocol names no error for a serial never sent, which counts for nothing.
                record.acknowledged |= record.sent.is_some_and(|sent| sent.covers(serial));
            }
            SurfaceRequest::SetLayer { layer } => match Layer::from_wire(layer) {
                Ok(layer) => {
                    record.state.pending_mut().layer = layer;
                    record.state.commit(next_commit);
                }
                Err(_) => {
                    record.closed = true;
                    // The shell's own error, on the layer surface, which has none for it: as
                    // wlroots does, for the shell's object may be gone.
                    changes.push(LayerShellChange::PostError(
                        ShellError::InvalidLayer.on(object.id().clone(), "invalid layer value"),
                    ));
                }
            },
            SurfaceRequest::SetExclusiveEdge { edge } => {
                let parsed = Anchor::from_wire(edge)
                    .ok()
                    .filter(|a| a.is_empty() || a.is_single_edge());
                match parsed {
                    Some(edge) => {
                        record.state.pending_mut().exclusive_edge = edge;
                        record.state.commit(next_commit);
                    }
                    None => {
                        record.closed = true;
                        changes.push(LayerShellChange::PostError(
                            SurfaceError::InvalidExclusiveEdge.on(
                                object.id().clone(),
                                "exclusive edge must be empty or a single anchor edge",
                            ),
                        ));
                    }
                }
            }
            SurfaceRequest::Destroy | SurfaceRequest::GetPopup { .. } => unreachable!(),
        }
        changes
    }

    /// Pre-commit protocol checks for `surface`, run before Smithay caches or applies the commit.
    ///
    /// Returns a [`LayerShellChange::PostError`] if the pending state breaks the protocol, and
    /// marks the layer surface closed so the commit Smithay runs immediately afterwards applies
    /// nothing. A commit that unmaps the surface takes its state back to what it was at its
    /// creation, as the protocol asks, whatever the requests before it set.
    pub(crate) fn pre_commit(
        &mut self,
        view: &impl LayerShellView,
        surface: &ObjectId,
        buffer: BufferChange,
    ) -> Vec<LayerShellChange> {
        let mut changes = Vec::new();
        let Some(object_id) = self.by_surface.get(surface).cloned() else {
            return changes;
        };
        let Some(record) = self.by_object.get_mut(&object_id) else {
            return changes;
        };
        if record.closed {
            return changes;
        }

        // A first commit may take away a buffer that was never there: it unmaps nothing.
        let had_buffer = record.has_buffer;
        match buffer {
            BufferChange::Attached => record.has_buffer = true,
            BufferChange::Removed => record.has_buffer = false,
            BufferChange::Kept => {}
        }
        if had_buffer && !record.has_buffer {
            *record.state.pending_mut() = SurfaceState::new(record.created_in);
            record.state.commit(view.next_commit(surface));
            return changes;
        }

        // The client must acknowledge a `configure` before it attaches a buffer.
        let may_attach = record.configured && record.acknowledged;
        if buffer == BufferChange::Attached && !may_attach {
            record.closed = true;
            changes.push(LayerShellChange::PostError(
                SurfaceError::InvalidSurfaceState.on(
                    record.object.clone(),
                    "cannot attach a buffer before acknowledging a configure",
                ),
            ));
            return changes;
        }

        let pending = record.state.pending();
        if (pending.desired_size.0 == 0 && !pending.anchor.anchored_horizontally())
            || (pending.desired_size.1 == 0 && !pending.anchor.anchored_vertically())
        {
            record.closed = true;
            changes.push(LayerShellChange::PostError(SurfaceError::InvalidSize.on(
                record.object.clone(),
                "zero size requires opposite edges to be anchored",
            )));
            return changes;
        }

        if !pending.exclusive_edge.is_empty() && !pending.anchor.contains(pending.exclusive_edge) {
            record.closed = true;
            changes.push(LayerShellChange::PostError(
                SurfaceError::InvalidExclusiveEdge.on(
                    record.object.clone(),
                    "exclusive edge must be one of the anchored edges",
                ),
            ));
            return changes;
        }

        changes
    }

    /// Applies the double-buffered state of `surface` at `commit`, updates mapping and placement,
    /// and returns all resulting changes.
    pub(crate) fn surface_applied(
        &mut self,
        view: &impl LayerShellView,
        surface: &ObjectId,
        commit: UpdateNumber,
        has_buffer: bool,
        committed_content: bool,
    ) -> Vec<LayerShellChange> {
        let mut changes = Vec::new();
        let Some(object_id) = self.by_surface.get(surface).cloned() else {
            return changes;
        };
        let Some(record) = self.by_object.get_mut(&object_id) else {
            return changes;
        };
        if record.closed {
            return changes;
        }

        let prev_state = record.state.current().clone();
        record.state.apply_through(commit);
        let next_state = record.state.current().clone();
        let layout_changed = prev_state.layout_differs(&next_state);
        let focus_props_changed = prev_state.keyboard_interactivity
            != next_state.keyboard_interactivity
            || prev_state.layer != next_state.layer;
        let output = record.output;
        let was_mapped = record.mapped;

        // The first `configure` answers the first commit, whatever its size; later ones tell a
        // size that changed.
        let must_configure_this = !was_mapped && !has_buffer && !record.configured;
        let mut focus_changed = focus_props_changed && was_mapped;
        let mut visual_changed = false;

        match (was_mapped, has_buffer) {
            (false, false) => {
                // Initial commit (or re-map initial commit after unmapping), or a state update
                // before the first buffer.
            }
            (false, true) => {
                // Mapping with its first buffer.
                record.mapped = true;
                self.next_focus_order += 1;
                record.focus_order = self.next_focus_order;
                // With no window to take it from, it has the keyboard as a new window would.
                let over_windows = matches!(next_state.layer, Layer::Overlay | Layer::Top);
                if next_state.keyboard_interactivity == KeyboardInteractivity::OnDemand
                    && over_windows
                    && !view.a_window_is_focused()
                {
                    self.on_demand_focus = Some(surface.clone());
                }
                changes.push(LayerShellChange::EnterOutput {
                    surface: surface.clone(),
                    output,
                });
                focus_changed = true;
                visual_changed = true;
            }
            (true, true) => {
                // Already mapped: update state and redraw.
                if focus_props_changed
                    && next_state.keyboard_interactivity == KeyboardInteractivity::Exclusive
                {
                    self.next_focus_order += 1;
                    record.focus_order = self.next_focus_order;
                }
                visual_changed = committed_content || layout_changed;
            }
            (true, false) => {
                // Unmapping by committing a NULL buffer: returns to post-creation state.
                record.mapped = false;
                record.configured = false;
                record.last_configure = None;
                if self.on_demand_focus.as_ref() == Some(surface) {
                    self.on_demand_focus = None;
                }
                changes.push(LayerShellChange::LeaveOutput {
                    surface: surface.clone(),
                    output,
                });
                focus_changed = true;
                visual_changed = true;
            }
        }

        // If interactivity dropped to None while it held on_demand focus, drop that focus.
        if self.on_demand_focus.as_ref() == Some(surface)
            && next_state.keyboard_interactivity == KeyboardInteractivity::None
        {
            self.on_demand_focus = None;
            focus_changed = true;
        }

        // A new image alone, an animated background's at each refresh, moves nothing.
        if must_configure_this || layout_changed || was_mapped != has_buffer {
            let force_configure = must_configure_this.then_some(object_id);
            self.rearrange_output(view, output, force_configure.as_ref(), &mut changes);
        }

        if focus_changed {
            changes.push(LayerShellChange::UpdateKeyboardFocus);
        }
        if visual_changed || (was_mapped && has_buffer) {
            let overlay = [prev_state.layer, next_state.layer].contains(&Layer::Overlay);
            changes.push(LayerShellChange::ScheduleRefresh {
                output,
                content: visual_changed,
                under_fullscreen: !overlay,
            });
        }
        changes
    }

    /// A `wl_surface` was destroyed.
    pub(crate) fn surface_destroyed(
        &mut self,
        view: &impl LayerShellView,
        surface: &ObjectId,
    ) -> Vec<LayerShellChange> {
        let mut changes = Vec::new();
        if let Some(object_id) = self.by_surface.get(surface).cloned() {
            self.remove_by_object(view, &object_id, &mut changes);
        }
        changes
    }

    /// A `zwlr_layer_surface_v1` object was destroyed (by request or client disconnect).
    pub(crate) fn object_destroyed(
        &mut self,
        view: &impl LayerShellView,
        object: &ObjectId,
    ) -> Vec<LayerShellChange> {
        let mut changes = Vec::new();
        self.remove_by_object(view, object, &mut changes);
        changes
    }

    /// An output's size or scale changed: re-arrange its layer surfaces and send updated
    /// configures where sizes changed.
    pub(crate) fn output_configured(
        &mut self,
        view: &impl LayerShellView,
        output: OutputId,
    ) -> Vec<LayerShellChange> {
        let mut changes = Vec::new();
        self.rearrange_output(view, output, None, &mut changes);
        changes
    }

    /// An output was removed: send `closed` to every layer surface on it and drop their mapping.
    pub(crate) fn output_removed(&mut self, output: OutputId) -> Vec<LayerShellChange> {
        let mut changes = Vec::new();
        self.output_insets.remove(&output);
        self.covered.retain(|&covered| covered != output);
        let mut focus_changed = false;
        let ids: Vec<ObjectId> = self
            .by_object
            .values()
            .filter(|r| r.output == output && !r.closed)
            .map(|r| r.object.clone())
            .collect();
        for id in ids {
            if let Some(record) = self.by_object.get_mut(&id) {
                record.closed = true;
                let was_mapped = std::mem::replace(&mut record.mapped, false);
                let surface = record.surface.clone();
                if self.on_demand_focus.as_ref() == Some(&surface) {
                    self.on_demand_focus = None;
                    focus_changed = true;
                }
                if was_mapped {
                    changes.push(LayerShellChange::LeaveOutput { surface, output });
                    focus_changed = true;
                }
                changes.push(LayerShellChange::SendEvent {
                    object: id,
                    event: SurfaceEvent::Closed,
                });
            }
        }
        if focus_changed {
            changes.push(LayerShellChange::UpdateKeyboardFocus);
        }
        changes
    }

    /// The pointer clicked on layer surface `surface`: grants it `on_demand` (or lower-layer
    /// `exclusive`) keyboard focus, once no `top`/`overlay` exclusive surface holds it. A click on one
    /// that takes no keyboard, a wallpaper, takes it off the one that had it, as a click on an
    /// empty screen does.
    pub(crate) fn surface_clicked(&mut self, surface: &ObjectId) -> Vec<LayerShellChange> {
        let mut changes = Vec::new();
        let Some(object_id) = self.by_surface.get(surface) else {
            return changes;
        };
        let Some(record) = self.by_object.get(object_id) else {
            return changes;
        };
        if !record.is_shown() {
            return changes;
        }
        let focus = takes_keyboard_on_click(record.state.current()).then_some(surface);
        if self.on_demand_focus.as_ref() != focus {
            self.on_demand_focus = focus.cloned();
            changes.push(LayerShellChange::UpdateKeyboardFocus);
        }
        changes
    }

    /// A fullscreen window covers `output`, or no longer does. The click-driven keyboard focus of a
    /// surface it hides ends; an `exclusive` one has the keyboard again once it shows.
    pub(crate) fn set_covered(&mut self, output: OutputId, covered: bool) {
        self.covered.retain(|&other| other != output);
        if !covered {
            return;
        }
        self.covered.push(output);
        let focused = self.on_demand_focus.as_ref();
        let focused = focused.and_then(|surface| self.record_of(surface));
        if focused.is_some_and(|record| !self.is_seen(record)) {
            self.on_demand_focus = None;
        }
    }

    /// Clears any click-driven layer-surface keyboard focus (e.g. when a regular window is
    /// clicked or focused). Returns whether focus actually cleared.
    pub(crate) fn clear_on_demand_focus(&mut self) -> bool {
        self.on_demand_focus.take().is_some()
    }

    /// Whether no client has a layer surface: a frame then asks nothing more of this module.
    pub(crate) fn is_empty(&self) -> bool {
        self.by_object.is_empty()
    }

    /// Whether `surface` is a known layer surface (mapped or not).
    pub(crate) fn is_layer_surface(&self, surface: &ObjectId) -> bool {
        self.by_surface.contains_key(surface)
    }

    /// Whether `surface` is one whose content shows nowhere: not mapped, or under a fullscreen
    /// window that covers its output, as `covered` says of an output.
    pub(crate) fn is_hidden(
        &self,
        surface: &ObjectId,
        covered: impl FnOnce(OutputId) -> bool,
    ) -> bool {
        self.record_of(surface).is_none_or(|record| {
            !record.is_shown() || record.is_under_fullscreen() && covered(record.output)
        })
    }

    /// The output `surface` is assigned to, if it is a known live layer surface.
    pub(crate) fn output_of(&self, surface: &ObjectId) -> Option<OutputId> {
        let record = self.record_of(surface)?;
        (!record.closed).then_some(record.output)
    }

    /// The output that shows layer surface `surface`, and its corner there. None while it has no image, or
    /// under a fullscreen window.
    pub(crate) fn shown_at(&self, surface: &ObjectId) -> Option<(OutputId, (i32, i32))> {
        let record = self.record_of(surface)?;
        self.is_seen(record)
            .then_some((record.output, record.position))
    }

    fn record_of(&self, surface: &ObjectId) -> Option<&Record> {
        self.by_object.get(self.by_surface.get(surface)?)
    }

    /// The frame callbacks of layer surface `surface` were sent at `now`.
    pub(crate) fn called_back(&mut self, surface: &ObjectId, now: Duration) {
        let object_id = self.by_surface.get(surface);
        if let Some(record) = object_id.and_then(|id| self.by_object.get_mut(id)) {
            record.called_back = Some(now);
        }
    }

    /// When the frame callbacks of layer surface `surface` were last sent, if ever.
    pub(crate) fn last_called_back(&self, surface: &ObjectId) -> Option<Duration> {
        self.record_of(surface)?.called_back
    }

    /// Mapped layer surfaces on `output` in `layer`, ordered bottom to top (creation order).
    pub(crate) fn mapped_on(&self, output: OutputId, layer: Layer) -> Vec<MappedLayer<'_>> {
        let mut items: Vec<(u64, MappedLayer<'_>)> = self
            .by_object
            .values()
            .filter(|r| r.output == output && r.is_shown() && r.state.current().layer == layer)
            .map(|r| {
                (
                    r.order,
                    MappedLayer {
                        surface: &r.surface,
                        position: r.position,
                    },
                )
            })
            .collect();
        items.sort_by_key(|(order, _)| *order);
        items.into_iter().map(|(_, item)| item).collect()
    }

    /// Every mapped layer surface on `output`, across all layers, each with whether a fullscreen
    /// window that covers the output hides it.
    pub(crate) fn mapped_surfaces_on(&self, output: OutputId) -> Vec<(&ObjectId, bool)> {
        let mut items: Vec<&Record> = self
            .by_object
            .values()
            .filter(|r| r.output == output && r.is_shown())
            .collect();
        items.sort_by_key(|record| record.order);
        items
            .into_iter()
            .map(|record| (&record.surface, record.is_under_fullscreen()))
            .collect()
    }

    /// The `wl_surface` of the layer surface that should currently hold keyboard focus, if any.
    pub(crate) fn keyboard_focus(&self) -> Option<&ObjectId> {
        if let Some(surface) = self.exclusive_keyboard_surface() {
            return Some(surface);
        }
        let record = self.record_of(self.on_demand_focus.as_ref()?)?;
        let takes = takes_keyboard_on_click(record.state.current());
        (takes && self.is_seen(record)).then_some(&record.surface)
    }

    /// Whether the surface of `record` shows, or will once a window's motion ends.
    fn is_seen(&self, record: &Record) -> bool {
        let hidden = record.is_under_fullscreen() && self.covered.contains(&record.output);
        record.is_shown() && !hidden
    }

    /// Highest-priority mapped `Overlay` or `Top` surface with `Exclusive` keyboard interactivity.
    fn exclusive_keyboard_surface(&self) -> Option<&ObjectId> {
        self.by_object
            .values()
            .filter(|r| {
                self.is_seen(r)
                    && r.state.current().keyboard_interactivity == KeyboardInteractivity::Exclusive
                    && matches!(r.state.current().layer, Layer::Overlay | Layer::Top)
            })
            .max_by_key(|r| (r.state.current().layer, r.focus_order))
            .map(|r| &r.surface)
    }

    /// Removes a record by its `zwlr_layer_surface_v1` object id and re-arranges its output if
    /// needed.
    fn remove_by_object(
        &mut self,
        view: &impl LayerShellView,
        object: &ObjectId,
        changes: &mut Vec<LayerShellChange>,
    ) {
        let Some(record) = self.by_object.remove(object) else {
            return;
        };
        if self.by_surface.get(&record.surface) == Some(object) {
            self.by_surface.remove(&record.surface);
        }
        if let Some(count) = self.per_client.get_mut(&record.client) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.per_client.remove(&record.client);
            }
        }
        let had_focus = self.on_demand_focus.as_ref() == Some(&record.surface);
        if had_focus {
            self.on_demand_focus = None;
        }
        if record.mapped {
            let under_fullscreen = record.is_under_fullscreen();
            changes.push(LayerShellChange::LeaveOutput {
                surface: record.surface,
                output: record.output,
            });
            self.rearrange_output(view, record.output, None, changes);
            changes.push(LayerShellChange::UpdateKeyboardFocus);
            changes.push(LayerShellChange::ScheduleRefresh {
                output: record.output,
                content: true,
                under_fullscreen,
            });
        } else if had_focus {
            changes.push(LayerShellChange::UpdateKeyboardFocus);
        }
    }

    /// Re-arranges every active layer surface on `output`, emits `configure` events where sizes
    /// changed (or for `force_configure`), and updates the output's working-area insets if they
    /// changed.
    fn rearrange_output(
        &mut self,
        view: &impl LayerShellView,
        output: OutputId,
        force_configure: Option<&ObjectId>,
        changes: &mut Vec<LayerShellChange>,
    ) {
        let Some(size) = view.output_logical_size(output) else {
            return;
        };
        let mut order: Vec<(u64, ObjectId)> = self
            .by_object
            .values()
            .filter(|r| {
                r.output == output
                    && !r.closed
                    && (r.configured || force_configure == Some(&r.object))
            })
            .map(|r| (r.order, r.object.clone()))
            .collect();
        order.sort_by_key(|(seq, _)| *seq);

        let inputs: Vec<PlaceInput> = order
            .iter()
            .map(|(_, id)| {
                let record = &self.by_object[id];
                let current = record.state.current();
                PlaceInput {
                    layer: current.layer,
                    anchor: current.anchor,
                    desired_size: current.desired_size,
                    margin: current.margin,
                    exclusive_zone: current.exclusive_zone,
                    exclusive_edge: current.exclusive_edge,
                    mapped: record.mapped,
                }
            })
            .collect();

        let (zone, placed) = arrange_output(size, &inputs);
        let (mut any_moved, mut overlay_moved) = (false, false);
        for ((_, id), placed) in order.into_iter().zip(placed) {
            let Some(record) = self.by_object.get_mut(&id) else {
                continue;
            };
            if record.position != placed.position && record.mapped {
                any_moved = true;
                overlay_moved |= !record.is_under_fullscreen();
            }
            record.position = placed.position;

            let forced = force_configure == Some(&id);
            let size_changed = record.last_configure != Some(placed.configure);
            if forced || (record.configured && size_changed) {
                record.last_configure = Some(placed.configure);
                let serial = view.next_serial();
                let first = record.sent.map_or(serial, |sent| sent.first);
                record.sent = Some(Sent {
                    first,
                    last: serial,
                });
                if !record.configured {
                    record.configured = true;
                    record.acknowledged = false;
                }
                changes.push(LayerShellChange::SendEvent {
                    object: id,
                    event: SurfaceEvent::Configure {
                        serial,
                        width: placed.configure.0,
                        height: placed.configure.1,
                    },
                });
            }
        }

        if self.output_insets.get(&output) != Some(&zone) {
            self.output_insets.insert(output, zone);
            changes.push(LayerShellChange::SetOutputInsets {
                output,
                top: zone.top,
                right: zone.right,
                bottom: zone.bottom,
                left: zone.left,
            });
        }

        if any_moved {
            changes.push(LayerShellChange::ScheduleRefresh {
                output,
                content: true,
                under_fullscreen: !overlay_moved,
            });
        }
    }
}

/// Whether a surface in `state` takes the keyboard once clicked. `exclusive` does in the two layers
/// under the windows, where the protocol gives it no more than a window has.
fn takes_keyboard_on_click(state: &SurfaceState) -> bool {
    match state.keyboard_interactivity {
        KeyboardInteractivity::None => false,
        KeyboardInteractivity::OnDemand => true,
        KeyboardInteractivity::Exclusive => {
            matches!(state.layer, Layer::Bottom | Layer::Background)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::HashSet;

    use super::*;
    use yuna_wayland::NewObject;

    struct FakeView {
        roles: HashSet<ObjectId>,
        buffers: HashMap<ObjectId, (i32, i32)>,
        pending_buffers: HashSet<ObjectId>,
        outputs: HashMap<OutputId, (i32, i32)>,
        output_objects: HashMap<ObjectId, OutputId>,
        default_output: Option<OutputId>,
        window_focused: bool,
        commits: HashMap<ObjectId, u64>,
        serial: Cell<u32>,
    }

    impl FakeView {
        fn new() -> FakeView {
            let mut outputs = HashMap::new();
            outputs.insert(OutputId(1), (1920, 1080));
            FakeView {
                roles: HashSet::new(),
                buffers: HashMap::new(),
                pending_buffers: HashSet::new(),
                outputs,
                output_objects: HashMap::new(),
                default_output: Some(OutputId(1)),
                window_focused: true,
                commits: HashMap::new(),
                serial: Cell::new(1),
            }
        }

        fn bump_commit(&mut self, surface: &ObjectId) -> UpdateNumber {
            let n = self.commits.entry(surface.clone()).or_insert(0);
            *n += 1;
            UpdateNumber(*n)
        }
    }

    impl LayerShellView for FakeView {
        fn surface_has_other_role(&self, surface: &ObjectId) -> bool {
            self.roles.contains(surface)
        }

        fn surface_has_buffer(&self, surface: &ObjectId) -> bool {
            self.buffers.contains_key(surface)
        }

        fn surface_has_pending_buffer(&self, surface: &ObjectId) -> bool {
            self.pending_buffers.contains(surface)
        }

        fn output_of(&self, output: &ObjectId) -> Option<OutputId> {
            self.output_objects.get(output).copied()
        }

        fn default_output(&self) -> Option<OutputId> {
            self.default_output
        }

        fn a_window_is_focused(&self) -> bool {
            self.window_focused
        }

        fn output_logical_size(&self, output: OutputId) -> Option<(i32, i32)> {
            self.outputs.get(&output).copied()
        }

        fn next_commit(&self, surface: &ObjectId) -> UpdateNumber {
            UpdateNumber(self.commits.get(surface).copied().unwrap_or(0) + 1)
        }

        fn next_serial(&self) -> Serial {
            let s = self.serial.get();
            self.serial.set(s.wrapping_add(1));
            Serial(s)
        }
    }

    fn create_bar(
        module: &mut LayerShell,
        view: &mut FakeView,
        client: u64,
        surface_id: u32,
        layer_id: u32,
    ) -> (ObjectHandle, ObjectId) {
        let shell = ObjectHandle::synthetic(client, 1, 5);
        let obj = ObjectHandle::synthetic(client, layer_id, 5);
        let surface = ObjectId::synthetic(client, surface_id);
        let changes = module.handle_shell_request(
            view,
            &shell,
            ShellRequest::GetLayerSurface {
                id: NewObject::new(obj.clone()),
                surface: surface.clone(),
                output: None,
                layer: Layer::Top as u32,
                namespace: "bar".to_owned(),
            },
        );
        assert!(changes.contains(&LayerShellChange::AssignRole {
            surface: surface.clone(),
        }));
        view.roles.insert(surface.clone());
        (obj, surface)
    }

    #[test]
    fn top_bar_configures_reserves_insets_and_takes_exclusive_focus() {
        let mut module = LayerShell::default();
        let mut view = FakeView::new();
        let (obj, surface) = create_bar(&mut module, &mut view, 1, 10, 11);

        // Anchor top + left + right, height 40, exclusive zone 40, exclusive keyboard.
        assert!(
            module
                .handle_surface_request(
                    &view,
                    &obj,
                    SurfaceRequest::SetAnchor {
                        anchor: Anchor::TOP.union(Anchor::LEFT).union(Anchor::RIGHT).bits(),
                    },
                )
                .is_empty()
        );
        assert!(
            module
                .handle_surface_request(
                    &view,
                    &obj,
                    SurfaceRequest::SetSize {
                        width: 0,
                        height: 40,
                    },
                )
                .is_empty()
        );
        assert!(
            module
                .handle_surface_request(&view, &obj, SurfaceRequest::SetExclusiveZone { zone: 40 })
                .is_empty()
        );
        assert!(
            module
                .handle_surface_request(
                    &view,
                    &obj,
                    SurfaceRequest::SetKeyboardInteractivity {
                        interactivity: KeyboardInteractivity::Exclusive as u32,
                    },
                )
                .is_empty()
        );

        // Initial commit (no buffer) -> pre-commit passes, sends configure (1920, 40).
        assert!(
            module
                .pre_commit(&view, &surface, BufferChange::Kept)
                .is_empty()
        );
        let commit1 = view.bump_commit(&surface);
        let changes = module.surface_applied(&view, &surface, commit1, false, false);
        assert!(changes.contains(&LayerShellChange::SendEvent {
            object: obj.id().clone(),
            event: SurfaceEvent::Configure {
                serial: Serial(1),
                width: 1920,
                height: 40,
            },
        }));
        // Not mapped yet: no exclusive insets or keyboard focus yet.
        assert_eq!(module.keyboard_focus(), None);

        // Client acks and commits a buffer -> maps, reserves 40px top inset, takes focus.
        module.handle_surface_request(
            &view,
            &obj,
            SurfaceRequest::AckConfigure { serial: Serial(1) },
        );
        assert!(
            module
                .pre_commit(&view, &surface, BufferChange::Attached)
                .is_empty()
        );
        view.buffers.insert(surface.clone(), (1920, 40));
        let commit2 = view.bump_commit(&surface);
        let changes = module.surface_applied(&view, &surface, commit2, true, true);
        assert!(changes.contains(&LayerShellChange::SetOutputInsets {
            output: OutputId(1),
            top: 40.0,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        }));
        assert!(changes.contains(&LayerShellChange::UpdateKeyboardFocus));
        assert_eq!(module.keyboard_focus(), Some(&surface));
    }

    #[test]
    fn pre_commit_rejects_buffer_before_configure_and_zero_size_without_anchors() {
        let mut module = LayerShell::default();
        let mut view = FakeView::new();
        let (obj, surface) = create_bar(&mut module, &mut view, 1, 10, 11);

        // Buffer attached before initial configure -> InvalidSurfaceState.
        let err = module.pre_commit(&view, &surface, BufferChange::Attached);
        assert_eq!(
            err,
            vec![LayerShellChange::PostError(
                SurfaceError::InvalidSurfaceState.on(
                    obj.id().clone(),
                    "cannot attach a buffer before acknowledging a configure",
                )
            )]
        );

        // Zero size with no anchors -> InvalidSize.
        let (obj2, surface2) = create_bar(&mut module, &mut view, 2, 20, 21);
        let err2 = module.pre_commit(&view, &surface2, BufferChange::Kept);
        assert_eq!(
            err2,
            vec![LayerShellChange::PostError(SurfaceError::InvalidSize.on(
                obj2.id().clone(),
                "zero size requires opposite edges to be anchored",
            ))]
        );
    }

    #[test]
    fn pre_commit_rejects_exclusive_edge_not_in_anchors() {
        let mut module = LayerShell::default();
        let mut view = FakeView::new();
        let (obj, surface) = create_bar(&mut module, &mut view, 1, 10, 11);
        module.handle_surface_request(
            &view,
            &obj,
            SurfaceRequest::SetAnchor {
                anchor: Anchor::TOP.bits(),
            },
        );
        module.handle_surface_request(
            &view,
            &obj,
            SurfaceRequest::SetSize {
                width: 100,
                height: 40,
            },
        );
        module.handle_surface_request(
            &view,
            &obj,
            SurfaceRequest::SetExclusiveEdge {
                edge: Anchor::BOTTOM.bits(),
            },
        );
        let err = module.pre_commit(&view, &surface, BufferChange::Kept);
        assert_eq!(
            err,
            vec![LayerShellChange::PostError(
                SurfaceError::InvalidExclusiveEdge.on(
                    obj.id().clone(),
                    "exclusive edge must be one of the anchored edges",
                )
            )]
        );
    }

    #[test]
    fn on_demand_focus_takes_focus_on_click_and_yields_on_clear() {
        let mut module = LayerShell::default();
        let mut view = FakeView::new();
        let (obj, surface) = create_bar(&mut module, &mut view, 1, 10, 11);
        module.handle_surface_request(
            &view,
            &obj,
            SurfaceRequest::SetSize {
                width: 200,
                height: 40,
            },
        );
        module.handle_surface_request(
            &view,
            &obj,
            SurfaceRequest::SetKeyboardInteractivity {
                interactivity: KeyboardInteractivity::OnDemand as u32,
            },
        );
        let c1 = view.bump_commit(&surface);
        module.surface_applied(&view, &surface, c1, false, false);
        view.buffers.insert(surface.clone(), (200, 40));
        let c2 = view.bump_commit(&surface);
        module.surface_applied(&view, &surface, c2, true, true);

        // On-demand does not steal focus when mapped.
        assert_eq!(module.keyboard_focus(), None);
        // Click grants it focus.
        let changes = module.surface_clicked(&surface);
        assert_eq!(changes, vec![LayerShellChange::UpdateKeyboardFocus]);
        assert_eq!(module.keyboard_focus(), Some(&surface));
        // Clicking a regular window clears it.
        assert!(module.clear_on_demand_focus());
        assert_eq!(module.keyboard_focus(), None);
    }

    #[test]
    fn a_value_the_protocol_does_not_name_ends_the_client() {
        let all_layers = ShellError::InvalidLayer;
        for (request, error) in [
            (
                SurfaceRequest::SetAnchor { anchor: 16 },
                SurfaceError::InvalidAnchor
                    .on(ObjectId::synthetic(1, 11), "invalid anchor bitfield"),
            ),
            (
                SurfaceRequest::SetKeyboardInteractivity { interactivity: 3 },
                SurfaceError::InvalidKeyboardInteractivity.on(
                    ObjectId::synthetic(1, 11),
                    "invalid keyboard interactivity value",
                ),
            ),
            (
                SurfaceRequest::SetLayer { layer: 4 },
                all_layers.on(ObjectId::synthetic(1, 11), "invalid layer value"),
            ),
            (
                SurfaceRequest::SetExclusiveEdge {
                    edge: Anchor::TOP.union(Anchor::LEFT).bits(),
                },
                SurfaceError::InvalidExclusiveEdge.on(
                    ObjectId::synthetic(1, 11),
                    "exclusive edge must be empty or a single anchor edge",
                ),
            ),
        ] {
            let (mut module, mut view) = (LayerShell::default(), FakeView::new());
            let (object, _) = create_bar(&mut module, &mut view, 1, 10, 11);
            assert_eq!(
                module.handle_surface_request(&view, &object, request),
                [LayerShellChange::PostError(error)]
            );
        }
    }

    /// Asks for a layer surface of `client`, its `n`th object, and says whether it was given:
    /// refused, it is told `closed` and nothing is kept of it.
    fn ask(module: &mut LayerShell, view: &FakeView, client: u64, n: u32) -> bool {
        let object = ObjectHandle::synthetic(client, 1000 + n, 5);
        let changes = module.handle_shell_request(
            view,
            &ObjectHandle::synthetic(client, 1, 5),
            ShellRequest::GetLayerSurface {
                id: NewObject::new(object.clone()),
                surface: ObjectId::synthetic(client, 10_000 + n),
                output: None,
                layer: Layer::Top as u32,
                namespace: String::new(),
            },
        );
        let closed = LayerShellChange::SendEvent {
            object: object.id().clone(),
            event: SurfaceEvent::Closed,
        };
        let role = LayerShellChange::AssignRole {
            surface: ObjectId::synthetic(client, 10_000 + n),
        };
        // Refused too, the surface has its role.
        assert_eq!(changes[0], role);
        let refused = changes == [role, closed];
        assert_eq!(module.by_object.contains_key(object.id()), !refused);
        !refused
    }

    #[test]
    fn a_client_holds_its_bound_of_layer_surfaces_and_no_more() {
        let (mut module, view) = (LayerShell::default(), FakeView::new());
        let bound = MAX_LAYER_SURFACES_PER_CLIENT as u32;
        assert!((0..bound).all(|n| ask(&mut module, &view, 1, n)));
        assert!(!ask(&mut module, &view, 1, bound));
        assert!(ask(&mut module, &view, 2, 0), "another client's are apart");
        // One that goes makes room for one.
        module.object_destroyed(&view, &ObjectId::synthetic(1, 1000));
        assert!(ask(&mut module, &view, 1, bound));
        assert!(!ask(&mut module, &view, 1, bound + 1));
    }

    #[test]
    fn all_clients_hold_the_whole_bound_of_layer_surfaces_and_no_more() {
        let (mut module, view) = (LayerShell::default(), FakeView::new());
        let clients = (MAX_LAYER_SURFACES / MAX_LAYER_SURFACES_PER_CLIENT) as u64;
        for client in 1..=clients {
            let mut asked = 0..MAX_LAYER_SURFACES_PER_CLIENT as u32;
            assert!(asked.all(|n| ask(&mut module, &view, client, n)));
        }
        assert!(!ask(&mut module, &view, clients + 1, 0));
        module.object_destroyed(&view, &ObjectId::synthetic(1, 1000));
        assert!(ask(&mut module, &view, clients + 1, 0));
    }
}
