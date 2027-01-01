//! The compositor's state, and the protocol handlers that are not the shell's: surfaces, shared
//! memory, the seats' handler and the cursors their clients ask.
//! The seats themselves are in `seats.rs`, their input in `input.rs`, `linux-dmabuf` in
//! `dmabuf.rs`, the preferred scale in `scale.rs`, captures in `capture.rs` and
//! `screencopy.rs`.

use crate::colour::Colour;
use crate::command::refusal;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use rustc_hash::FxHashMap;
use smithay::backend::renderer::utils::on_commit_buffer_handler;
use smithay::utils::{Rectangle, SERIAL_COUNTER};
use smithay::wayland::buffer::BufferHandler;
use smithay::wayland::compositor::{
    BufferAssignment, CompositorClientState, CompositorHandler, CompositorState, Damage,
    RegionAttributes, SurfaceAttributes, TraversalAction, add_pre_commit_hook, get_parent,
    get_role, give_role, is_sync_subsurface, with_states, with_surface_tree_downward,
};
use smithay::wayland::dmabuf::get_dmabuf;
use smithay::wayland::shm::{ShmHandler, ShmState};
use wayland_server::backend::{ClientData, ClientId, DisconnectReason, GlobalId, ObjectId};
use wayland_server::protocol::wl_buffer::WlBuffer;
use wayland_server::protocol::wl_surface::WlSurface;
use wayland_server::{Client, DisplayHandle, Resource};
use yuna_clock::ClockMode;
use yuna_ipc::{Departure, ProtocolError};
use yuna_layout::{Layout, OutputInsets};
use yuna_motion::{Change, Motion, Settings};
use yuna_output::Backend;
use yuna_surfaces::UpdateNumber;
use yuna_types::{OutputId, SeatId, WindowId};
use yuna_wayland::layer_shell::{
    Layer as WlrLayer, LayerShellDispatch, SURFACE_ROLE as LAYER_SURFACE_ROLE, ShellRequest,
    SurfaceEvent, SurfaceRequest,
};
use yuna_wayland::seat::CURSOR_ROLE;
use yuna_wayland::session_lock::SURFACE_ROLE as LOCK_SURFACE_ROLE;
use yuna_wayland::xdg_shell::POPUP_ROLE;

use crate::clock::{Clock, monotonic_now};
use crate::compositor::Counters;
use crate::drawing::render::Device;
use crate::drawing::{Captures, Drawing};
use crate::output::{OutputState, Outputs};
use crate::popups::Popups;
use crate::rest::DrawCause;
use crate::screencopy::Screencopy;
use crate::seats::{SeatData, ServedSeat, Serving};
use crate::security_context::{SandboxNumber, Sandboxes};
use crate::selection::Selections;
use crate::shell::Toplevel;
use crate::xwayland::DRAG_ICON_ROLE;
use crate::{ClientArrival, ClientProcess, Error};

/// The owner's seat's id, in every Yuna; an agent's is above it.
pub const OWNER_SEAT: SeatId = SeatId(1);

/// The seat's id in a Yuna that no front numbers: `yuna --headless --agent-seat`'s, and
/// the first seat's of `yuna mcp`.
pub const AGENT_SEAT: SeatId = SeatId(2);

/// The clients the display ended since the end of the last round, which Yuna frees then
/// (`Compositor::flush`). Each client's [`ClientState`] holds it and records its own end there.
pub(crate) type DepartedClients = Arc<Mutex<Vec<Departed>>>;

/// A client the display ended, as its [`ClientState`] recorded it then: what Yuna frees, and
/// tells as `yuna_ipc::Event::ClientLeft` (`events.rs`).
#[derive(Debug)]
pub(crate) struct Departed {
    pub client: ClientId,
    /// Its number in the rest auditor.
    pub number: u64,
    pub process: ClientProcess,
    pub why: Departure,
}

/// Everything the compositor holds, beside its event loop and display.
pub(crate) struct State {
    pub display_handle: DisplayHandle,
    pub clock: Clock,
    pub layout: Layout,
    /// The renderer, what it is fed, and the frames it draws (`drawing/`).
    pub drawing: Drawing,
    /// The captures asked, copied and done (`drawing/`).
    pub captures: Captures,
    pub outputs: Outputs,
    /// The disabled globals of removed outputs, with when each was removed on Yuna's clock:
    /// destroyed later (`output.rs`).
    pub retired_globals: Vec<(Duration, OutputId, GlobalId)>,
    /// Every `xdg_toplevel`, by its surface's id.
    pub toplevels: HashMap<ObjectId, Toplevel>,
    /// The surface of each window the layout holds.
    pub windows: FxHashMap<WindowId, ObjectId>,
    /// The ids of `windows`, in order, kept in step with it where a window opens and closes
    /// (`shell.rs`, `State::check_windows`): what the descriptions of windows walk in the order
    /// windows opened, and a page of windows from its cursor (`Compositor::windows_page`).
    /// `windows` stays a hash map, read in constant time on the paths of every frame.
    pub window_ids: BTreeSet<WindowId>,
    /// The windows no output shows, hidden or refused, that wait for frame callbacks, by when
    /// they are due (`frames.rs`).
    pub hidden_frames: crate::drawing::frames::HiddenFrames,
    /// How many windows the layout holds of each client, for its cap (`shell.rs`).
    pub window_counts: HashMap<crate::shell::WindowOwner, usize>,
    /// The next window's id: ids increase and are never reused.
    pub next_window_id: u64,
    /// Whether the layout changed since it was last arranged.
    pub layout_dirty: bool,
    /// What events tell, marked where it changes, and what they told, once someone watches
    /// (`Compositor::watch_events`); nothing is marked before (`events.rs`).
    pub events: crate::events::EventMarks,
    /// How the layout changed since it was last arranged: the changes made since, combined
    /// ([`Change::and`]), instant on the outputs where one of them must show at once
    /// (`frames.rs`).
    pub layout_change: Change,
    /// The motion of every output's arrangement: what each frame draws, and which windows are
    /// told they are visible (`frames.rs`).
    pub motion: Motion,
    pub counters: Counters,
    /// The seat's sandboxes (`security_context.rs`).
    pub sandboxes: Sandboxes,
    pub departed_clients: DepartedClients,
    /// The clients served since they were last taken, once someone watches them
    /// (`Compositor::watch_client_arrivals`): none is kept otherwise. It holds at most the
    /// clients served between two takes.
    pub client_arrivals: Option<Vec<ClientArrival>>,
    /// Whether Yuna has warned that the kernel gives no pidfd of a client's peer: once for the
    /// compositor ([`ClientProcess::accepted`]).
    pub pidfd_refusal_warned: bool,
    pub compositor_state: CompositorState,
    /// xdg-shell, with xdg-decoration, xdg-dialog and xdg-foreign: what clients say of their windows and popups.
    pub xdg_shell: crate::xdg_shell::XdgShell,
    pub shm_state: ShmState,
    /// The seat it serves, and what follows it.
    pub serving: Serving,
    /// `wl_output` and `xdg-output`: what clients are told of the outputs (`output_objects.rs`).
    pub output_objects: crate::output_objects::OutputObjects,
    /// `wp_presentation`: the feedback asked of what no frame has shown yet (`presentation.rs`).
    pub presentation: crate::presentation::Presentation,
    /// `linux-dmabuf`: what it offers, how the renderer reads what it takes, and the buffers that
    /// clients describe (`dmabuf.rs`).
    pub dmabufs: crate::dmabuf::Dmabufs,
    /// `wp_linux_drm_syncobj_v1`: the points that clients give with their buffers (`explicit_sync.rs`).
    pub explicit_sync: crate::explicit_sync::ExplicitSync,
    /// `wp_viewporter`: each surface's viewport (`viewporter.rs`).
    pub viewporter: crate::viewporter::Viewporter,
    /// `color-representation-v1`: how each surface's client says that its picture is coded
    /// (`colour_representation.rs`).
    pub colour_representation: crate::colour_representation::ColourRepresentation,
    /// `wp_fractional_scale_v1`: who tells each surface its scale (`scale.rs`).
    pub fractional_scale: crate::scale::FractionalScale,
    /// The popups that are open (`popups/tree.rs`).
    pub popups: Popups<WlSurface>,
    /// `xdg-activation-v1`: the tokens asked and given (`activation.rs`).
    pub activation: crate::activation::Activation,
    /// `ext-image-copy-capture-v1` and its sessions (`screencopy.rs`).
    pub screencopy: Screencopy,
    /// `wlr-screencopy`'s frames, and what each manager last copied (`wlr_screencopy.rs`).
    pub wlr_copies: crate::wlr_screencopy::WlrCopies,
    /// The surfaces whose state Smithay has applied so far in the transaction it is applying, in its
    /// order; empty between transactions ([`State::transaction_applied`]).
    pub applied: Vec<WlSurface>,
    /// Those of them in the tree being read: empty between two, kept for its allocation.
    applied_in_tree: Vec<WlSurface>,
    /// Those of them whose tree is still to be read: empty between two transactions, and in nearly
    /// all, which apply one surface; kept for its allocation.
    applied_unread: HashSet<ObjectId>,
    /// Whether the commit being handled attached or removed a buffer: something new to draw.
    pub committed_content: bool,
    /// The number of the client whose commit is being handled, while it is: a frame it arms
    /// names it (`rest.rs`).
    pub committing_client: Option<u64>,
    /// What woke Yuna and what made it draw (`rest.rs`).
    pub rest: crate::rest::RestAudit,
    /// `color-management-v1`'s objects, and what each surface declares (`colour/`).
    pub colour: Colour,
    /// Every Xwayland's X11 windows, and the commands for their managers (`xwayland/windows.rs`).
    pub x11: crate::xwayland::X11Windows,
    /// The commits that wait for their buffer to be drawn.
    pub waits: crate::waits::Waits,
    /// `wlr-layer-shell-unstable-v1`, Yuna's first protocol module in its new shape (M2.21).
    pub layer_shell: crate::layer_shell::LayerShell,
    /// `ext-session-lock-v1`: whether the session is locked, and by whom (`locking.rs`).
    pub session_lock: crate::session_lock::SessionLock,
}

impl State {
    /// The state of a compositor that serves `served`, its outputs and windows numbered from
    /// `first_id`, drawn on `device` and shown on the screens of `backend`, and whose layout's
    /// changes move as `animations` says. Refused
    /// for an agent's seat with the owner's id or below, and for a `first_id` of 0.
    pub(crate) fn new(
        display_handle: DisplayHandle,
        clock_mode: ClockMode,
        (device, backend): (&Device, Box<dyn Backend>),
        (served, first_id): (ServedSeat, u64),
        (options, animations): (yuna_layout::Options, Settings),
    ) -> Result<State, Error> {
        let seat = served.id();
        if served != ServedSeat::Owner && seat <= OWNER_SEAT {
            return Err(Error::Refused(format!(
                "no agent's seat is numbered {}",
                seat.0
            )));
        }
        if first_id == 0 {
            return Err(Error::Refused(
                "no output or window is numbered 0".to_owned(),
            ));
        }
        let dh = &display_handle;
        let renderer = Box::new(crate::drawing::render::vulkan::open(device)?);
        let mut layout = Layout::new(options).map_err(|e| Error::Layout(refusal(e).to_string()))?;
        layout
            .add_seat(seat)
            .map_err(|e| Error::Layout(refusal(e).to_string()))?;
        let data = match served {
            ServedSeat::Owner => SeatData::owner()?,
            ServedSeat::Agent(id) => SeatData::agent(id)?,
        };
        yuna_wayland::create_seat_global::<State>(dh);
        yuna_wayland::create_cursor_shape_global::<State>(dh);
        if matches!(served, ServedSeat::Agent(_)) {
            // Shown to every client but the sandboxed ones.
            yuna_wayland::create_virtual_keyboard_global::<State>(dh, is_trusted);
            yuna_wayland::create_virtual_pointer_global::<State>(dh, is_trusted);
        }
        let dmabufs = crate::dmabuf::create_global(dh, &renderer);
        let explicit_sync = crate::explicit_sync::ExplicitSync::new(dmabufs.offer);
        if explicit_sync.takes_timelines() {
            yuna_wayland::create_drm_syncobj_global::<State>(dh);
        }
        let drawing = Drawing::new(renderer, device);
        let captures = Captures::new(&drawing);
        let clock = Clock::new(clock_mode, monotonic_now);
        let mut rest = crate::rest::RestAudit::new(clock.now());
        rest.add_seat(seat);
        let mut state = State {
            display_handle: display_handle.clone(),
            rest,
            clock,
            layout,
            drawing,
            captures,
            outputs: Outputs::new(backend, first_id),
            retired_globals: Vec::new(),
            toplevels: HashMap::new(),
            windows: FxHashMap::default(),
            window_ids: BTreeSet::new(),
            hidden_frames: crate::drawing::frames::HiddenFrames::default(),
            window_counts: HashMap::new(),
            next_window_id: first_id,
            layout_dirty: false,
            events: crate::events::EventMarks::default(),
            layout_change: Change::Animated,
            motion: Motion::new(animations),
            counters: Counters::default(),
            sandboxes: {
                yuna_wayland::create_security_context_global::<State>(dh, is_trusted);
                Sandboxes::default()
            },
            departed_clients: DepartedClients::default(),
            client_arrivals: None,
            pidfd_refusal_warned: false,
            // Version 6, so that surfaces are told their preferred buffer scale (`scale.rs`).
            compositor_state: CompositorState::new_v6::<State>(dh),
            xdg_shell: {
                yuna_wayland::create_xdg_shell_global::<State>(dh);
                yuna_wayland::create_xdg_decoration_global::<State>(dh);
                yuna_wayland::create_xdg_dialog_global::<State>(dh);
                yuna_wayland::create_xdg_foreign_globals::<State>(dh);
                crate::xdg_shell::XdgShell::default()
            },
            shm_state: ShmState::new::<State>(dh, Vec::new()),
            serving: Serving {
                served,
                seat: Some(data),
                selections: Selections::new(dh),
                text_fields: {
                    crate::text_input::manager_global(dh);
                    None
                },
                virtual_input: crate::virtual_input::VirtualInput::default(),
                stuck: crate::congestion::StuckClients::default(),
                input_device: crate::input::AGENTS_DEVICE,
                input_call: None,
            },
            output_objects: {
                yuna_wayland::create_xdg_output_global::<State>(dh);
                crate::output_objects::OutputObjects::default()
            },
            presentation: {
                yuna_wayland::create_presentation_global::<State>(dh);
                crate::presentation::Presentation::default()
            },
            dmabufs,
            explicit_sync,
            viewporter: {
                yuna_wayland::create_viewporter_global::<State>(dh);
                crate::viewporter::Viewporter::default()
            },
            colour_representation: {
                yuna_wayland::create_colour_representation_global::<State>(dh);
                crate::colour_representation::ColourRepresentation::default()
            },
            fractional_scale: {
                yuna_wayland::create_fractional_scale_global::<State>(dh);
                crate::scale::FractionalScale::default()
            },
            popups: Popups::default(),
            activation: {
                yuna_wayland::create_activation_global::<State>(dh);
                crate::activation::Activation::default()
            },
            screencopy: {
                yuna_wayland::create_image_capture_globals::<State>(dh, is_trusted);
                Screencopy::default()
            },
            wlr_copies: {
                yuna_wayland::create_wlr_screencopy_global::<State>(dh, is_trusted);
                crate::wlr_screencopy::WlrCopies::default()
            },
            applied: Vec::new(),
            applied_in_tree: Vec::new(),
            applied_unread: HashSet::new(),
            committed_content: false,
            committing_client: None,
            colour: {
                yuna_wayland::create_colour_global::<State>(dh);
                Colour::default()
            },
            x11: {
                // Seen by the seat's Xwayland alone (`xwayland/shell.rs`).
                crate::xwayland::shell_global(dh);
                crate::xwayland::X11Windows::default()
            },
            waits: crate::waits::Waits::new().map_err(|e| Error::EventLoop(e.to_string()))?,
            layer_shell: {
                yuna_wayland::create_layer_shell_global::<State>(dh, is_trusted);
                crate::layer_shell::LayerShell::default()
            },
            session_lock: {
                yuna_wayland::create_session_lock_global::<State>(dh, is_trusted);
                crate::session_lock::SessionLock::default()
            },
        };
        if served != ServedSeat::Owner {
            state.act_as_input_method();
        }
        Ok(state)
    }

    pub(crate) fn output_index(&self, id: OutputId) -> Option<usize> {
        self.outputs.iter().position(|o| o.id == id)
    }
}

/// A socket Yuna accepts clients on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ListeningId {
    /// The seat's own.
    Seat,
    /// A sandbox's.
    Sandbox(SandboxNumber),
}

/// Which globals a client is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    /// Every one, as a client that came through the seat's socket.
    Full,
    /// All but the sensitive ones: a program its sandbox isolates (`security_context.rs`).
    Sandboxed,
}

/// Whether `client` may see the sensitive globals: every client but a sandboxed one, and one
/// Yuna did not insert, which cannot happen.
pub(crate) fn is_trusted(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|state| state.access != Access::Sandboxed)
}

/// What Yuna keeps for each client.
#[derive(Debug)]
pub(crate) struct ClientState {
    pub compositor: CompositorClientState,
    /// Which globals it is shown.
    pub access: Access,
    /// The Xwayland it is, by its id, if it is its seat's Xwayland: one Wayland client for all
    /// of the seat's X11 programs
    /// ([ADR-0067](../../../docs/adr/0067-one-xwayland-per-seat-on-demand-behind-a-cookie.md)).
    pub xwayland: Option<u64>,
    /// Whether a window of this client was refused for passing a cap on windows: said once.
    pub window_cap_logged: AtomicBool,
    /// Whether commits of this client were no longer held for passing a bound (`waits.rs`): said
    /// once.
    pub waits_bound_logged: AtomicBool,
    /// How many images of this client Yuna gave the GPU to show while they were still being drawn
    /// in (`Waits::note_unfinished`).
    pub unfinished_images: AtomicU64,
    /// Who it is, read when it connected: what its departure tells.
    pub process: ClientProcess,
    /// Its number in the rest auditor, given when it is inserted (`seats.rs`).
    pub rest_number: u64,
    /// Where the client records that the display ended it: the compositor's list.
    departed: DepartedClients,
    /// Whether it has: the display says it again each time that a client already ended is.
    has_departed: AtomicBool,
}

impl ClientState {
    pub(crate) fn new(
        access: Access,
        process: ClientProcess,
        departed: DepartedClients,
    ) -> ClientState {
        ClientState {
            compositor: CompositorClientState::default(),
            access,
            xwayland: None,
            window_cap_logged: AtomicBool::new(false),
            waits_bound_logged: AtomicBool::new(false),
            unfinished_images: AtomicU64::new(0),
            process,
            rest_number: 0,
            departed,
            has_departed: AtomicBool::new(false),
        }
    }
}

impl ClientData for ClientState {
    fn initialized(&self, _client: ClientId) {}

    /// The display ended the client: it left, broke the protocol, or could not take its events.
    /// Its objects are freed later, by a dispatch that reads a client or at the round's end. The
    /// display calls this under its own lock, so it only records the client, who it was and why,
    /// in the compositor's list: a call back into the display would wait for ever.
    fn disconnected(&self, client: ClientId, reason: DisconnectReason) {
        if self.has_departed.swap(true, Ordering::Relaxed) {
            return;
        }
        tracing::debug!(?reason, xwayland = self.xwayland.is_some(), "a client left");
        let unfinished = self.unfinished_images.load(Ordering::Relaxed);
        if unfinished > 0 {
            tracing::info!(
                pid = self.process.pid,
                images = unfinished,
                "a client left whose images were shown while it still drew in them"
            );
        }
        let why = match reason {
            DisconnectReason::ProtocolError(error) => Departure::ProtocolError(ProtocolError::new(
                error.object_interface,
                error.object_id,
                error.code,
                error.message,
            )),
            DisconnectReason::ConnectionClosed => Departure::Closed,
        };
        let departed = Departed {
            client,
            number: self.rest_number,
            process: self.process.clone(),
            why,
        };
        self.departed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(departed);
    }
}

/// The state Smithay asks for a client that Yuna did not insert: none exists, since every
/// client comes through `insert_client` with a `ClientState`, but a reference must be returned.
static NO_CLIENT_STATE: LazyLock<CompositorClientState> = LazyLock::new(Default::default);

impl CompositorHandler for State {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        client
            .get_data::<ClientState>()
            .map_or(&NO_CLIENT_STATE, |state| &state.compositor)
    }

    fn new_surface(&mut self, surface: &WlSurface) {
        add_pre_commit_hook::<State, _>(surface, |state, _, surface| state.commit_asked(surface));
    }

    /// A surface's state applied, one of a transaction's. A transaction is a commit and the
    /// synchronised subsurfaces under it, whose state it takes, whether they committed or not. It
    /// applies within the request that asked for it, or later if it waited (`waits.rs`), and then
    /// perhaps within another surface's request: what its surfaces need done is done once it is
    /// whole ([`CompositorHandler::transaction_applied`]).
    fn commit(&mut self, surface: &WlSurface) {
        self.applied.push(surface.clone());
    }

    /// Reads each tree that the transaction changed once, from its highest surface that waits for
    /// no parent: nearly always one tree, whose commit was asked at that surface, the last applied.
    /// Others come from subsurfaces that left the tree, or stopped or started waiting for their
    /// parent, between their commit and now.
    fn transaction_applied(&mut self) {
        let mut applied = std::mem::take(&mut self.applied);
        if let Some((last, others)) = applied.split_last() {
            // One lookup of the client, whose surfaces they all are: the seat counts their commits,
            // and the rest auditor too.
            let client = last.client();
            let data = client
                .as_ref()
                .and_then(|client| client.get_data::<ClientState>());
            let committer = data.map(|data| data.rest_number);
            let commits = applied.len() as u64;
            self.counters.commits += commits;
            if let Some(number) = committer {
                if let Some(seat) = &mut self.serving.seat {
                    seat.commits += commits;
                }
                self.rest.client_committed(number, commits);
            }
            let mut unread = std::mem::take(&mut self.applied_unread);
            unread.extend(others.iter().map(Resource::id));
            self.tree_applied(last, committer, &mut unread);
            for surface in others.iter().rev() {
                if unread.remove(&surface.id()) {
                    self.tree_applied(surface, committer, &mut unread);
                }
            }
            self.applied_unread = unread;
        }
        applied.clear();
        self.applied = applied;
    }

    fn subsurface_destroyed(&mut self, surface: &WlSurface, parent: &WlSurface) {
        self.subsurface_gone(surface, parent);
    }

    fn destroyed(&mut self, surface: &WlSurface) {
        self.waits_surface_destroyed(surface);
        if let Some(parent) = get_parent(surface) {
            self.subsurface_gone(surface, &parent);
        }
        // The boundary: each module of Yuna's own drops its record of the surface.
        let id = yuna_wayland::ObjectId::from_raw(surface.id());
        self.colour.surface_destroyed(&id);
        self.explicit_sync.surface_destroyed(&id);
        self.viewporter.surface_destroyed(&id);
        self.colour_representation.surface_destroyed(&id);
        self.fractional_scale.surface_destroyed(&id);
        self.output_objects.surface_destroyed(&id);
        let never_shown = self.presentation.surface_destroyed(&id);
        self.discard_feedback(never_shown);
        self.drawing.surface_destroyed(surface);
        // A client may destroy a toplevel's surface before the toplevel: its window closes then.
        if self.toplevels.contains_key(&surface.id()) {
            self.toplevel_gone(surface);
        } else if get_role(surface) == Some(POPUP_ROLE) {
            self.popup_gone(&id);
        }
        self.xdg_shell_surface_destroyed(&id);
        if get_role(surface) == Some(crate::xwayland::SURFACE_ROLE) {
            self.x11.shell_surfaces.destroyed(&surface.id());
            self.x11_surface_destroyed(surface);
        }
        if get_role(surface) == Some(LAYER_SURFACE_ROLE) {
            self.layer_shell_surface_destroyed(surface);
        }
        if get_role(surface) == Some(LOCK_SURFACE_ROLE) {
            self.lock_surface_gone(surface);
        }
        self.surface_leaves_seat(surface);
    }
}

impl State {
    /// The subsurface `surface` leaves the tree of `parent`, at once: no commit of its parent's need
    /// follow, so its window is drawn again without it here.
    fn subsurface_gone(&mut self, surface: &WlSurface, parent: &WlSurface) {
        let root = tree_root(parent);
        let toplevel = self.window_of_tree(&root);
        let shown_on = self
            .toplevels
            .get(&toplevel.id())
            .and_then(|toplevel| toplevel.shown_on)
            .or_else(|| {
                let root = yuna_wayland::ObjectId::from_raw(toplevel.id());
                let of_the_lock = || self.session_lock.output_of(&root);
                self.layer_shell.output_of(&root).or_else(of_the_lock)
            });
        // A popup's shows on the outputs beside too.
        let beside = self.outputs_beside_of(&yuna_wayland::ObjectId::from_raw(root.id()));
        for output in shown_on.into_iter().chain(beside) {
            self.tree_leaves(output, surface);
            self.schedule_refresh_for_content(output, DrawCause::Commit(client_number(surface)));
        }
    }

    /// A transaction changed the tree of `committed`, the last of its surfaces there that it
    /// applied. `committer` is its client's number in the rest auditor. `unread` holds the other
    /// surfaces applied whose tree was not read yet: those of this tree are taken off.
    fn tree_applied(
        &mut self,
        committed: &WlSurface,
        committer: Option<u64>,
        unread: &mut HashSet<ObjectId>,
    ) {
        let (top, root) = applied_top(committed);
        // Read before the buffer handler takes them: a buffer attached or removed anywhere in the
        // tree is something new to draw. Damage alone is not: Smithay keeps it until a buffer
        // comes, and draws nothing new for it.
        let mut content = false;
        let mut surfaces = std::mem::take(&mut self.applied_in_tree);
        with_surface_tree_downward(
            &top,
            (),
            |_, _, _| TraversalAction::DoChildren(()),
            |surface, states, _| {
                if surface == committed || (!unread.is_empty() && unread.remove(&surface.id())) {
                    surfaces.push(surface.clone());
                    self.viewport_applied(surface, states);
                }
                let mut attributes = states.cached_state.get::<SurfaceAttributes>();
                bound_damage(&mut attributes.current().damage);
                bound_opaque_region(&mut attributes.current().opaque_region);
                let assigned = &attributes.current().buffer;
                content |= assigned.is_some();
                if matches!(assigned, Some(BufferAssignment::Removed)) {
                    self.drawing.surface_emptied(surface);
                }
            },
            |_, _, _| true,
        );
        // It takes the buffers of the whole tree under a surface that waits for no parent, and does
        // nothing for another.
        on_commit_buffer_handler::<State>(&top);
        self.committing_client = committer;
        self.committed_content = content;
        if content {
            self.drawing.contents_changed();
        }
        if let Some(number) = committer {
            // A popup's commit is its window's, as its window's trees hold it.
            let toplevel = self.window_of_tree(&root);
            let window = self.toplevels.get(&toplevel.id()).and_then(|t| t.window);
            let now = self.clock.now();
            if let Some(seat) = &mut self.serving.seat {
                let surface = committed.id().protocol_id();
                seat.record.commit(now, number, surface, window, content);
            }
        }
        for surface in &surfaces {
            self.check_viewport_applied(surface);
            self.tell_surface_preferred_scale(&root, surface);
            // The boundary (`waits.rs`): Smithay has applied the surface's state, so each module
            // of Yuna's own applies its state of the same commit. The X11 shell's notice of a first
            // serial pairs the surface with its X11 window here, so that its window takes this very
            // commit.
            let commit = || crate::waits::applied_commit(surface);
            let id = yuna_wayland::ObjectId::from_raw(surface.id());
            self.colour.surface_applied(&id, commit);
            self.representation_applied(surface, &id);
            self.explicit_sync.surface_applied(&id, commit);
            let never_shown = self.presentation.surface_applied(&id, commit);
            self.discard_feedback(never_shown);
            if get_role(surface) == Some(crate::xwayland::SURFACE_ROLE)
                && let Some(applied) = self.x11.shell_surfaces.applied(surface, commit())
            {
                self.x11_surface_serial(applied.server, surface.clone(), applied.serial);
            }
        }
        if self.toplevels.contains_key(&root.id()) {
            self.toplevel_committed(&root, &surfaces);
        } else if get_role(&root) == Some(POPUP_ROLE) {
            self.popup_committed(&root, &surfaces);
        } else if get_role(&root) == Some(crate::xwayland::SURFACE_ROLE) {
            // An override-redirect window's: a menu or a tooltip.
            self.x11_menu_committed(&root);
        } else if get_role(&root) == Some(LAYER_SURFACE_ROLE) {
            self.layer_shell_committed(&root, &surfaces);
        } else if get_role(&root) == Some(LOCK_SURFACE_ROLE) {
            self.lock_surface_committed(&root, &surfaces);
        } else if matches!(get_role(&root), Some(CURSOR_ROLE | DRAG_ICON_ROLE)) {
            let offset = with_states(&root, |states| {
                let mut attributes = states.cached_state.get::<SurfaceAttributes>();
                attributes.current().buffer_delta.take()
            });
            if let Some(by) = offset {
                let root = yuna_wayland::ObjectId::from_raw(root.id());
                self.pointer_surface_moved(&root, (f64::from(by.x), f64::from(by.y)));
            }
        }
        surfaces.clear();
        self.applied_in_tree = surfaces;
        self.committing_client = None;
        // It may take the pointer elsewhere than before, or be new under it.
        if let Some(seat) = &mut self.serving.seat {
            seat.looks_again |= seat.pointer_moved;
        }
    }

    /// The output that a client's object names.
    pub(crate) fn output_of_object(&self, output: &yuna_wayland::ObjectId) -> Option<OutputId> {
        self.output_objects.output_of(output)
    }
}

/// The most rectangles of damage that a surface's state holds once applied: past it they are joined
/// ([`bound_damage`]). Each is turned into the output's pixels in the frame that shows it, which all
/// share, and kept until then: a client that damages its window piece by piece would have it turn and keep
/// as many as it likes. A toolkit gives a few, a terminal one a line.
const MAX_DAMAGE_RECTS: usize = 256;

/// Joins `damage` past [`MAX_DAMAGE_RECTS`]: what its client gave on its surface into one
/// rectangle, what it gave on its buffer into another. More is drawn again than changed, never less.
fn bound_damage(damage: &mut Vec<Damage>) {
    if damage.len() <= MAX_DAMAGE_RECTS {
        return;
    }
    let (mut on_surface, mut on_buffer) = (None, None);
    for given in damage.drain(..) {
        match given {
            Damage::Surface(rect) => {
                let rect = where_pixels_are(rect);
                on_surface = Some(on_surface.map_or(rect, |joined| rect.merge(joined)));
            }
            Damage::Buffer(rect) => {
                let rect = where_pixels_are(rect);
                on_buffer = Some(on_buffer.map_or(rect, |joined| rect.merge(joined)));
            }
        }
    }
    damage.extend(on_surface.map(Damage::Surface));
    damage.extend(on_buffer.map(Damage::Buffer));
    // The room that the flood took.
    damage.shrink_to(MAX_DAMAGE_RECTS);
}

/// What of `rect` may hold pixels: none are at negative places. A size cannot tell how far the last place is
/// from the first below 0: joined with one there, damage would stop short.
fn where_pixels_are<Kind>(rect: Rectangle<i32, Kind>) -> Rectangle<i32, Kind> {
    let along = |start: i32, length: i32| {
        let end = start.saturating_add(length).max(0);
        (start.max(0), end - start.max(0).min(end))
    };
    let (x, width) = along(rect.loc.x, rect.size.w);
    let (y, height) = along(rect.loc.y, rect.size.h);
    Rectangle::new((x, y).into(), (width, height).into())
}

/// The most rectangles, added or taken away, of what a client says is opaque of a surface. Smithay
/// compares each with all those before it, and with the pieces that they cut one another into, at each new
/// buffer, on the loop: billions of comparisons for 100,000, two million for the worst 256. A toolkit gives
/// a few, for a window's rounded corners; the scene keeps eight.
const MAX_OPAQUE_RECTS: usize = 256;

/// Takes a surface past [`MAX_OPAQUE_RECTS`] for one whose client says nothing opaque: it is drawn right,
/// with what lies behind it.
fn bound_opaque_region(opaque: &mut Option<RegionAttributes>) {
    if opaque
        .as_ref()
        .is_some_and(|region| region.rects.len() > MAX_OPAQUE_RECTS)
    {
        *opaque = None;
    }
}

/// The highest surface of the tree of `surface`, itself or above it, whose state applied with that
/// of `surface`: the nearest that is no synchronised subsurface, which waits for no parent. And the
/// tree's root.
fn applied_top(surface: &WlSurface) -> (WlSurface, WlSurface) {
    // Nearly every commit's: a window's own surface, then a subsurface that waits for no parent.
    if get_parent(surface).is_none() {
        return (surface.clone(), surface.clone());
    }
    if !is_sync_subsurface(surface) {
        return (surface.clone(), tree_root(surface));
    }
    let mut chain = vec![surface.clone()];
    while let Some(parent) = chain.last().and_then(get_parent) {
        chain.push(parent);
    }
    // A surface under a synchronised one is synchronised: only the first ones up are.
    let top = chain.partition_point(is_sync_subsurface);
    let root = chain.len() - 1;
    (chain[top.min(root)].clone(), chain[root].clone())
}

/// The rest auditor's number of the client of `resource`: none once that client has left.
pub(crate) fn client_number(resource: &impl Resource) -> Option<u64> {
    number_of(&resource.client()?)
}

/// The rest auditor's number of `client`.
pub(crate) fn number_of(client: &Client) -> Option<u64> {
    client
        .get_data::<ClientState>()
        .map(|data| data.rest_number)
}

/// The root of the surface tree `surface` belongs to: itself, or the surface its subsurfaces
/// hang from.
pub(crate) fn tree_root(surface: &WlSurface) -> WlSurface {
    let mut root = surface.clone();
    while let Some(parent) = get_parent(&root) {
        root = parent;
    }
    root
}

impl BufferHandler for State {
    fn buffer_destroyed(&mut self, buffer: &WlBuffer) {
        self.capture_buffer_destroyed(&yuna_wayland::ObjectId::from_raw(buffer.id()));
        self.drawing
            .buffer_destroyed(buffer, get_dmabuf(buffer).is_ok());
    }
}

impl ShmHandler for State {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}

/// Whether `surface` has a buffer attached that no commit took yet.
pub(crate) fn has_pending_buffer(surface: &WlSurface) -> bool {
    with_states(surface, |states| {
        let mut attributes = states.cached_state.get::<SurfaceAttributes>();
        let pending = &attributes.pending().buffer;
        matches!(pending, Some(BufferAssignment::NewBuffer(_)))
    })
}

/// Narrow read-only view of [`State`] passed to [`crate::layer_shell::LayerShell`].
struct LayerShellCoreView<'a> {
    display_handle: &'a DisplayHandle,
    outputs: &'a [OutputState],
    output_objects: &'a crate::output_objects::OutputObjects,
    layout: &'a Layout,
    seat: SeatId,
}

/// Resolves a `yuna_wayland::ObjectId` to a live `WlSurface` whose Smithay `SurfaceUserData` is
/// still attached (returns `None` during or after `wl_surface` destruction).
pub(crate) fn live_wl_surface(
    display_handle: &DisplayHandle,
    id: &yuna_wayland::ObjectId,
) -> Option<WlSurface> {
    let raw = id.raw()?;
    let wl = WlSurface::from_id(display_handle, raw.clone()).ok()?;
    (wl.is_alive()
        && wl
            .data::<smithay::wayland::compositor::SurfaceUserData>()
            .is_some())
    .then_some(wl)
}

impl crate::layer_shell::LayerShellView for LayerShellCoreView<'_> {
    fn surface_has_other_role(&self, surface: &yuna_wayland::ObjectId) -> bool {
        let Some(wl) = live_wl_surface(self.display_handle, surface) else {
            return false;
        };
        get_role(&wl).is_some_and(|role| role != LAYER_SURFACE_ROLE)
    }

    fn surface_has_buffer(&self, surface: &yuna_wayland::ObjectId) -> bool {
        let Some(wl) = live_wl_surface(self.display_handle, surface) else {
            return false;
        };
        crate::shell::has_buffer(&wl)
    }

    fn surface_has_pending_buffer(&self, surface: &yuna_wayland::ObjectId) -> bool {
        let Some(wl) = live_wl_surface(self.display_handle, surface) else {
            return false;
        };
        has_pending_buffer(&wl)
    }

    fn output_of(&self, output: &yuna_wayland::ObjectId) -> Option<OutputId> {
        self.output_objects.output_of(output)
    }

    fn default_output(&self) -> Option<OutputId> {
        self.layout
            .active_output(self.seat)
            .or_else(|| self.outputs.first().map(|o| o.id))
    }

    fn a_window_is_focused(&self) -> bool {
        self.layout.focused(self.seat).is_some()
    }

    fn output_logical_size(&self, output: OutputId) -> Option<(i32, i32)> {
        let output = self.outputs.iter().find(|o| o.id == output)?;
        Some((output.rect.w.round() as i32, output.rect.h.round() as i32))
    }

    fn next_commit(&self, surface: &yuna_wayland::ObjectId) -> UpdateNumber {
        let Some(wl) = live_wl_surface(self.display_handle, surface) else {
            return UpdateNumber(1);
        };
        crate::waits::next_commit(&wl)
    }

    fn next_serial(&self) -> yuna_wayland::Serial {
        yuna_wayland::Serial(u32::from(SERIAL_COUNTER.next_serial()))
    }
}

impl State {
    pub(crate) fn wl_surface_of(&self, id: &yuna_wayland::ObjectId) -> Option<WlSurface> {
        live_wl_surface(&self.display_handle, id)
    }

    /// How many X11 pixels a logical unit of `surface` is, if it is Xwayland's and that is not 1.
    pub(crate) fn x11_scale_of(&self, surface: &yuna_wayland::ObjectId) -> Option<f64> {
        let client = self.wl_surface_of(surface)?.client()?;
        let scale = client.get_data::<ClientState>()?.compositor.client_scale();
        (scale != 1.0).then_some(scale)
    }

    /// Runs `f` with a narrow read-only view of `State` beside `&mut self.layer_shell`, then
    /// applies every returned [`crate::layer_shell::LayerShellChange`] immediately before
    /// returning.
    fn run_layer_shell(
        &mut self,
        f: impl FnOnce(
            &mut crate::layer_shell::LayerShell,
            &LayerShellCoreView<'_>,
        ) -> Vec<crate::layer_shell::LayerShellChange>,
    ) -> bool {
        let changes = {
            let view = LayerShellCoreView {
                display_handle: &self.display_handle,
                outputs: &self.outputs,
                output_objects: &self.output_objects,
                layout: &self.layout,
                seat: self.seat_id(),
            };
            f(&mut self.layer_shell, &view)
        };
        self.apply_layer_shell_changes(changes)
    }

    /// Applies changes returned by [`crate::layer_shell::LayerShell`] immediately. Returns
    /// `true` if a protocol error was posted.
    fn apply_layer_shell_changes(
        &mut self,
        changes: Vec<crate::layer_shell::LayerShellChange>,
    ) -> bool {
        use crate::layer_shell::LayerShellChange;
        let display = yuna_wayland::Display::from_wayland(self.display_handle.clone());
        let mut errored = false;
        for change in changes {
            match change {
                LayerShellChange::PostError(error) => {
                    display.post_error(&error);
                    errored = true;
                }
                LayerShellChange::AssignRole { surface } => {
                    if let Some(wl) = self.wl_surface_of(&surface) {
                        let _ = give_role(&wl, LAYER_SURFACE_ROLE);
                    }
                }
                LayerShellChange::SendEvent { object, event } => {
                    if matches!(event, SurfaceEvent::Configure { .. }) {
                        self.counters.configures += 1;
                    }
                    display.send_layer_surface_event(&object, event);
                }
                LayerShellChange::EnterOutput { surface, output } => {
                    if let Some(wl) = self.wl_surface_of(&surface) {
                        self.tree_enters(output, &wl);
                        self.tell_preferred_scale(&wl, output);
                    }
                }
                LayerShellChange::LeaveOutput { surface, output } => {
                    self.dismiss_popups_of(&surface, Some(output));
                    if let Some(wl) = self.wl_surface_of(&surface) {
                        self.tree_leaves(output, &wl);
                        // No frame will show what it last committed.
                        self.discard_feedback_of_tree(&wl);
                    }
                }
                LayerShellChange::TellScale { surface, output } => {
                    if let Some(wl) = self.wl_surface_of(&surface) {
                        self.tell_preferred_scale(&wl, output);
                    }
                }
                LayerShellChange::SetOutputInsets {
                    output,
                    top,
                    right,
                    bottom,
                    left,
                } => {
                    let insets = OutputInsets {
                        top,
                        right,
                        bottom,
                        left,
                    };
                    if let Err(error) = self.layout.set_output_insets(output, insets) {
                        tracing::warn!(
                            error = %refusal(error),
                            output = output.0,
                            "setting output insets refused"
                        );
                    } else {
                        self.mark_layout_changed(Change::Animated);
                    }
                }
                LayerShellChange::UpdateKeyboardFocus => {
                    // It may have gone under a fullscreen window, by `set_layer`.
                    self.dismiss_popups_under_fullscreen();
                    self.focus_keyboard();
                }
                LayerShellChange::ScheduleRefresh {
                    output,
                    content,
                    under_fullscreen,
                } => {
                    let covered = self
                        .output_index(output)
                        .is_some_and(|index| self.outputs[index].covered);
                    if self.is_locked() || under_fullscreen && covered {
                        // Nothing to draw, and a refresh would hold back the game's own: what
                        // uncovers it draws it. Its client is called back as a hidden window's.
                        self.arm_hidden_frames();
                    } else if content {
                        self.schedule_refresh_for_content(
                            output,
                            DrawCause::Commit(self.committing_client),
                        );
                    } else {
                        self.arm_refresh(output);
                    }
                }
                LayerShellChange::PopupGiven { popup, surface } => {
                    let popup = self.xdg_shell.give_popup_parent(&popup, surface);
                    if let Some(popup) = popup.and_then(|popup| self.wl_surface_of(&popup)) {
                        self.open_popup(&popup);
                    }
                }
            }
        }
        // A bar may have moved.
        self.popups_follow_layer_surfaces();
        errored
    }

    /// Pre-commit protocol checks for a layer surface (`waits.rs`). Returns `true` if a protocol
    /// error was posted.
    pub(crate) fn layer_shell_pre_commit(
        &mut self,
        surface: &WlSurface,
        buffer: crate::layer_shell::BufferChange,
    ) -> bool {
        let id = yuna_wayland::ObjectId::from_raw(surface.id());
        self.run_layer_shell(|module, view| module.pre_commit(view, &id, buffer))
    }

    /// A commit applied on layer surface `root`, `surfaces` those in its tree that applied.
    fn layer_shell_committed(&mut self, root: &WlSurface, surfaces: &[WlSurface]) {
        let id = yuna_wayland::ObjectId::from_raw(root.id());
        let commit = crate::waits::applied_commit(root);
        let has_buffer = crate::shell::has_buffer(root);
        let content = std::mem::take(&mut self.committed_content);
        // A surface enters its output once shown: the first time, as the module maps it.
        if has_buffer && let Some(output) = self.layer_shell.output_of(&id) {
            for surface in surfaces {
                let surface = yuna_wayland::ObjectId::from_raw(surface.id());
                self.surface_enters(output, &surface);
            }
        }
        self.run_layer_shell(|module, view| {
            module.surface_applied(view, &id, commit, has_buffer, content)
        });
        let covered = |output| {
            let index = self.output_index(output);
            index.is_some_and(|index| self.outputs[index].covered)
        };
        if self.is_locked() || self.layer_shell.is_hidden(&id, covered) {
            self.discard_feedback_of_tree(root);
        }
    }

    /// `surface`, which had the layer-surface role, was destroyed.
    fn layer_shell_surface_destroyed(&mut self, surface: &WlSurface) {
        let id = yuna_wayland::ObjectId::from_raw(surface.id());
        self.run_layer_shell(|module, view| module.surface_destroyed(view, &id));
    }

    /// Output `output` changed size or scale: re-arrange its layer surfaces.
    pub(crate) fn layer_shell_output_configured(&mut self, output: OutputId) {
        self.run_layer_shell(|module, view| module.output_configured(view, output));
    }

    /// Output `output` is being removed: close its layer surfaces.
    pub(crate) fn layer_shell_output_removed(&mut self, output: OutputId) {
        let changes = self.layer_shell.output_removed(output);
        self.apply_layer_shell_changes(changes);
    }

    /// Pointer button pressed on layer surface `root`.
    pub(crate) fn layer_shell_clicked(&mut self, root: &WlSurface) {
        let id = yuna_wayland::ObjectId::from_raw(root.id());
        let changes = self.layer_shell.surface_clicked(&id);
        self.apply_layer_shell_changes(changes);
    }

    /// Mapped layer surfaces on `output` in `layer`, bottom to top, resolved to live `WlSurface`s
    /// with their output-local `(x, y)` positions.
    pub(crate) fn mapped_layers_on(
        &self,
        output: OutputId,
        layer: WlrLayer,
    ) -> Vec<(WlSurface, (i32, i32))> {
        self.layer_shell
            .mapped_on(output, layer)
            .into_iter()
            .filter_map(|mapped| {
                self.wl_surface_of(mapped.surface)
                    .map(|wl| (wl, mapped.position))
            })
            .collect()
    }

    /// Every mapped layer surface on `output`, across all layers, resolved to live `WlSurface`s.
    pub(crate) fn mapped_layer_surfaces_on(&self, output: OutputId) -> Vec<WlSurface> {
        self.layer_shell
            .mapped_surfaces_on(output)
            .into_iter()
            .filter_map(|(id, _)| self.wl_surface_of(id))
            .collect()
    }

    /// Those that output `index` shows: under a fullscreen window that covers it, the `overlay`
    /// layer's alone; none while the session is locked.
    pub(crate) fn shown_layer_surfaces_on(&self, index: usize) -> Vec<WlSurface> {
        if self.layer_shell.is_empty() || self.is_locked() {
            return Vec::new();
        }
        let output = &self.outputs[index];
        self.layer_shell
            .mapped_surfaces_on(output.id)
            .into_iter()
            .filter(|(_, under_fullscreen)| !(output.covered && *under_fullscreen))
            .filter_map(|(id, _)| self.wl_surface_of(id))
            .collect()
    }

    /// The layer surfaces that a fullscreen window hides, all of them while the session is locked,
    /// with when each was last called back: they get their frame callbacks at the hidden windows'
    /// rate (`frames.rs`).
    pub(crate) fn covered_layer_surfaces(&self) -> Vec<(WlSurface, Option<Duration>)> {
        let is_locked = self.is_locked();
        self.outputs
            .iter()
            .filter(|output| is_locked || output.covered)
            .flat_map(|output| self.layer_shell.mapped_surfaces_on(output.id))
            .filter(|(_, under_fullscreen)| is_locked || *under_fullscreen)
            .filter_map(|(id, _)| {
                let last = self.layer_shell.last_called_back(id);
                self.wl_surface_of(id).map(|surface| (surface, last))
            })
            .collect()
    }

    /// The frame callbacks of layer surface `root` were sent at `now`.
    pub(crate) fn layer_shell_called_back(&mut self, root: &WlSurface, now: Duration) {
        let id = yuna_wayland::ObjectId::from_raw(root.id());
        self.layer_shell.called_back(&id, now);
    }

    /// The `WlSurface` of the layer surface that currently holds keyboard focus, if any.
    pub(crate) fn layer_shell_keyboard_focus(&self) -> Option<WlSurface> {
        let id = self.layer_shell.keyboard_focus()?;
        self.wl_surface_of(id)
    }
}

impl LayerShellDispatch for State {
    fn layer_shell_request(&mut self, object: &yuna_wayland::ObjectHandle, request: ShellRequest) {
        self.run_layer_shell(|module, view| module.handle_shell_request(view, object, request));
    }

    fn layer_surface_request(
        &mut self,
        object: &yuna_wayland::ObjectHandle,
        request: SurfaceRequest,
    ) {
        self.run_layer_shell(|module, view| module.handle_surface_request(view, object, request));
    }

    fn layer_surface_destroyed(&mut self, object: &yuna_wayland::ObjectId) {
        self.run_layer_shell(|module, view| module.object_destroyed(view, object));
    }
}

smithay::delegate_dispatch2!(State);
yuna_wayland::delegate_layer_shell!(State);

#[cfg(test)]
mod tests {
    use super::*;

    fn on_buffer(x: i32, y: i32, side: i32) -> Damage {
        Damage::Buffer(Rectangle::new((x, y).into(), (side, side).into()))
    }

    #[test]
    fn damage_is_joined_past_its_bound_and_loses_nothing() {
        let given = || (0..256).map(|n| on_buffer(n, 2 * n, 1));
        let mut damage: Vec<Damage> = given().collect();
        bound_damage(&mut damage);
        assert!(
            damage.iter().eq(&given().collect::<Vec<_>>()),
            "at the bound, as it was given"
        );

        let on_surface = || Damage::Surface(Rectangle::new((7, 8).into(), (9, 10).into()));
        damage.push(on_surface());
        bound_damage(&mut damage);
        let whole = Damage::Buffer(Rectangle::new((0, 0).into(), (256, 511).into()));
        assert_eq!(damage, [on_surface(), whole]);

        // Clients damage everything with sizes that end past the last number.
        let mut damage: Vec<Damage> = (0..100_000).map(|_| on_buffer(5, 5, i32::MAX)).collect();
        bound_damage(&mut damage);
        let to_the_end = i32::MAX - 5;
        assert_eq!(damage, [on_buffer(5, 5, to_the_end)]);
        assert!(damage.capacity() <= 2 * MAX_DAMAGE_RECTS);

        // One far below 0, wherever it comes, takes nothing from the others.
        for at in [0, 300] {
            let mut damage: Vec<Damage> = (0..300).map(|n| on_buffer(n, n, 1)).collect();
            damage.insert(at, on_buffer(i32::MIN, i32::MIN, 10));
            bound_damage(&mut damage);
            assert_eq!(damage, [on_buffer(0, 0, 300)]);
        }
    }
}
