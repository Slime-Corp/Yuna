//! The compositor's state, and the protocol handlers that are not the shell's: surfaces, shared
//! memory, the seats' handler and the cursors their clients ask, outputs and presentation time.
//! The seats themselves are in `seats.rs`, their input in `input.rs`, `linux-dmabuf` in
//! `dmabuf.rs`, the preferred scale in `scale.rs`, captures in `capture.rs` and
//! `screencopy.rs`; viewporter needs no handler.

use crate::colour::ColourState;
use crate::command::refusal;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use rustc_hash::FxHashMap;
use smithay::backend::renderer::utils::on_commit_buffer_handler;
use smithay::desktop::PopupManager;
use smithay::desktop::utils::with_surfaces_surface_tree;
use smithay::input::pointer::CursorImageStatus;
use smithay::input::{Seat, SeatHandler, SeatState};
use smithay::output::Output as SmithayOutput;
use smithay::utils::{ClockSource, Monotonic, SERIAL_COUNTER};
use smithay::wayland::buffer::BufferHandler;
use smithay::wayland::compositor::{
    BufferAssignment, CompositorClientState, CompositorHandler, CompositorState, SurfaceAttributes,
    TraversalAction, add_pre_commit_hook, get_parent, get_role, give_role, is_sync_subsurface,
    with_states, with_surface_tree_downward,
};
use smithay::wayland::cursor_shape::CursorShapeManagerState;
use smithay::wayland::dmabuf::{DmabufState, get_dmabuf};
use smithay::wayland::fractional_scale::FractionalScaleManagerState;
use smithay::wayland::output::{OutputHandler, OutputManagerState};
use smithay::wayland::pointer_constraints::PointerConstraintsHandler;
use smithay::wayland::presentation::PresentationState;
use smithay::wayland::shell::xdg::decoration::XdgDecorationState;
use smithay::wayland::shell::xdg::dialog::XdgDialogState;
use smithay::wayland::shell::xdg::{XDG_POPUP_ROLE, XdgShellState};
use smithay::wayland::shm::{ShmHandler, ShmState};
use smithay::wayland::viewporter::ViewporterState;
use smithay::wayland::xdg_activation::XdgActivationState;
use wayland_protocols::xdg::shell::server::xdg_toplevel::WmCapabilities;
use wayland_server::backend::{ClientData, ClientId, DisconnectReason, GlobalId, ObjectId};
use wayland_server::protocol::wl_buffer::WlBuffer;
use wayland_server::protocol::wl_output::WlOutput;
use wayland_server::protocol::wl_surface::WlSurface;
use wayland_server::{Client, DisplayHandle, Resource};
use yuna_layout::{Layout, OutputInsets};
use yuna_motion::{Change, Motion, Settings};
use yuna_render::Renderer;
use yuna_surfaces::UpdateNumber;
use yuna_types::{OutputId, SeatId, Tiling, WindowId};
use yuna_wayland::layer_shell::{
    Layer as WlrLayer, LayerShellDispatch, SURFACE_ROLE as LAYER_SURFACE_ROLE, ShellRequest,
    SurfaceEvent, SurfaceRequest,
};

use crate::capture::{CaptureTicket, PendingCapture, WatchedFrame};
use crate::captures_out::CapturesOut;
use crate::clock::{Clock, ClockMode};
use crate::compositor::Counters;
use crate::output::{OutputMode, VirtualOutput};
use crate::render::Device;
use crate::rest::DrawCause;
use crate::screencopy::ScreencopyState;
use crate::seats::{SeatData, ServedSeat};
use crate::security_context::{SandboxNumber, Sandboxes};
use crate::selection::Selections;
use crate::shell::Toplevel;
use crate::{ClientArrival, ClientProcess, Error};

/// The owner's seat's id, in every Yuna; an agent's is above it.
pub const OWNER_SEAT: SeatId = SeatId(1);

/// The agent's seat's id in a Yuna that no front numbers: `yuna --headless --agent-seat`'s, and
/// the first seat's of `yuna mcp`.
pub const AGENT_SEAT: SeatId = SeatId(2);

/// A hook run when a frame's drawing has ended, before Yuna reads the time it ended at.
pub(crate) type DrawHook = Box<dyn FnMut(&mut Clock)>;

/// A hook run just before the renderer imports a client's dmabuf, once Yuna's checks took it.
pub(crate) type DmabufImportHook = Box<dyn FnMut()>;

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
    pub reason: DisconnectReason,
}

/// Everything the compositor holds, beside its event loop and display.
pub(crate) struct State {
    pub display_handle: DisplayHandle,
    pub clock: Clock,
    pub layout: Layout,
    pub renderer: Box<Renderer>,
    /// The largest side an output may have: the longest the renderer draws.
    pub max_output_side: u32,
    pub outputs: Vec<VirtualOutput>,
    next_output_id: u64,
    /// The mode `Command::AddOutput` takes each value it leaves out from: `OutputMode::default()`,
    /// or `yuna mcp --output`'s, which MCP's `seat create` takes too (`command.rs`).
    pub default_output: OutputMode,
    /// The disabled globals of removed outputs, with when each was removed on Yuna's clock:
    /// destroyed later (`output.rs`).
    pub retired_globals: Vec<(Duration, GlobalId)>,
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
    pub hidden_frames: crate::frames::HiddenFrames,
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
    /// Whether a window closed, a surface or a dmabuf's buffer was destroyed, a commit changed a
    /// surface's buffer or a frame ended since the last round: the textures of what nothing shows
    /// any more wait to be freed, and dmabufs to go back to their clients.
    pub buffers_changed: bool,
    pub counters: Counters,
    pub draw_hook: Option<DrawHook>,
    pub dmabuf_import_hook: Option<DmabufImportHook>,
    /// Set by the event loop's sources during a dispatch, read after it.
    pub clients_readable: bool,
    pub timer_fired: bool,
    pub stop_requested: bool,
    pub woke: bool,
    /// The sockets that paused on an `accept` error in this round, and those whose pause ended
    /// (`Compositor::pause_and_resume_sockets`).
    pub paused_sockets: Vec<ListeningId>,
    pub resumed_sockets: Vec<ListeningId>,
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
    pub xdg_shell_state: XdgShellState,
    _xdg_decoration_state: XdgDecorationState,
    pub shm_state: ShmState,
    pub seat_state: SeatState<State>,
    /// The seat it serves, closed or not.
    pub served: ServedSeat,
    /// That seat and its input, until it closes (`seats.rs`).
    pub seat: Option<SeatData>,
    _output_manager_state: OutputManagerState,
    _presentation_state: PresentationState,
    _cursor_shape_state: CursorShapeManagerState,
    pub selections: Selections,
    pub dmabuf_state: DmabufState,
    /// What the `linux-dmabuf` global offers, and how the renderer reads what it takes.
    pub dmabuf_offer: crate::dmabuf::Offer,
    _viewporter_state: ViewporterState,
    _fractional_scale_state: FractionalScaleManagerState,
    /// Every window's popups, in trees kept on their toplevels' surfaces.
    pub popups: PopupManager,
    pub xdg_activation_state: XdgActivationState,
    _xdg_dialog_state: XdgDialogState,
    /// `ext-image-copy-capture-v1` and its sessions (`screencopy.rs`).
    pub screencopy: ScreencopyState,
    /// The clients' text fields (`text_input.rs`).
    pub text_fields: crate::text_input::TextFields,
    /// The virtual keyboard and pointer of agents' seats (`virtual_input.rs`).
    pub(crate) virtual_input: crate::virtual_input::VirtualInputState,
    /// The captures waiting for their memory, or their output's refresh (`capture.rs`).
    pub pending_captures: Vec<PendingCapture>,
    /// Those the GPU copies (`captures_out.rs`).
    pub captures_out: CapturesOut,
    /// What each manager of `wlr-screencopy` last copied (`wlr_screencopy.rs`).
    pub wlr_copies: crate::wlr_screencopy::WlrCopies,
    /// The agents' captures copied or failed, until the compositor's user takes them.
    pub captured: Vec<(CaptureTicket, Result<WatchedFrame, String>)>,
    /// Who watches what is drawn again (`changes.rs`).
    pub watches: crate::changes::Watches,
    /// The next agent's capture's ticket: tickets increase and are never reused.
    pub next_capture_ticket: u64,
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
    /// The id the next frame takes (`frame_record.rs`): ids increase and are never reused.
    pub next_frame_id: u64,
    /// The device whose input is being handled: a virtual device's while its event is, the seat's
    /// own otherwise (`frame_record.rs`).
    pub input_device: crate::frame_record::InputDevice,
    /// The MCP call being answered, while it sends input: its inputs name it.
    pub input_call: Option<u64>,
    /// What woke Yuna and what made it draw (`rest.rs`).
    pub rest: crate::rest::RestAudit,
    /// `color-management-v1`'s identities and feedback objects (`colour/`).
    pub colour: ColourState,
    /// What XWayland's sources noted in this round, for the compositor to act on after it
    /// (`xwayland/`).
    pub xwayland_notes: Vec<crate::xwayland::Note>,
    /// Every Xwayland's X11 windows, and the commands for their managers (`xwayland/windows.rs`).
    pub x11: crate::xwayland::X11Windows,
    /// The scene, whose lists the renderer draws; none while it is out, reading the state
    /// (`scene/mod.rs`).
    pub scene_feed: Option<crate::scene::SceneFeed>,
    /// The lists each refresh fills anew (`frames.rs`).
    pub frame_lists: crate::frames::FrameLists,
    /// The frames the GPU draws, beside those their outputs hold (`flights.rs`).
    pub frames_out: crate::flights::FramesOut,
    /// What was tried since the last frame drawn, of what failed (`recovery.rs`).
    pub recovery: crate::recovery::Recovery,
    /// The commits that wait for their buffer to be drawn.
    pub waits: crate::waits::Waits,
    /// `wlr-layer-shell-unstable-v1`, Yuna's first protocol module in its new shape (M2.21).
    pub layer_shell: crate::layer_shell::LayerShell,
}

impl State {
    /// The state of a compositor that serves `served`, its outputs and windows numbered from
    /// `first_id`, drawn on `device`, and whose layout's changes move as `animations` says. Refused
    /// for an agent's seat with the owner's id or below, and for a `first_id` of 0.
    pub(crate) fn new(
        display_handle: DisplayHandle,
        clock_mode: ClockMode,
        device: &Device,
        (served, first_id): (ServedSeat, u64),
        (tiling, animations): (Tiling, Settings),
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
        let renderer = Box::new(crate::render::vulkan::open(device)?);
        let max_output_side = renderer.longest_side();
        let captures_out = CapturesOut::new(&renderer);
        let options = yuna_layout::Options {
            default_tiling: tiling,
            ..yuna_layout::Options::default()
        };
        let mut layout = Layout::new(options).map_err(|e| Error::Layout(refusal(e).to_string()))?;
        layout
            .add_seat(seat)
            .map_err(|e| Error::Layout(refusal(e).to_string()))?;
        let mut seat_state = SeatState::new();
        let data = match served {
            ServedSeat::Owner => SeatData::owner(&mut seat_state, dh)?,
            ServedSeat::Agent(id) => SeatData::agent(id, &mut seat_state, dh)?,
        };
        let mut dmabuf_state = DmabufState::new();
        let dmabuf_offer = crate::dmabuf::create_global(dh, &mut dmabuf_state, &renderer);
        let clock = Clock::new(clock_mode);
        let mut rest = crate::rest::RestAudit::new(clock.now());
        rest.add_seat(seat);
        let mut state = State {
            display_handle: display_handle.clone(),
            rest,
            clock,
            layout,
            renderer,
            max_output_side,
            outputs: Vec::new(),
            next_output_id: first_id,
            default_output: OutputMode::default(),
            retired_globals: Vec::new(),
            toplevels: HashMap::new(),
            windows: FxHashMap::default(),
            window_ids: BTreeSet::new(),
            hidden_frames: crate::frames::HiddenFrames::default(),
            window_counts: HashMap::new(),
            next_window_id: first_id,
            layout_dirty: false,
            events: crate::events::EventMarks::default(),
            layout_change: Change::Animated,
            motion: Motion::new(animations),
            buffers_changed: false,
            counters: Counters::default(),
            draw_hook: None,
            dmabuf_import_hook: None,
            clients_readable: false,
            timer_fired: false,
            stop_requested: false,
            woke: false,
            paused_sockets: Vec::new(),
            resumed_sockets: Vec::new(),
            sandboxes: {
                crate::security_context::manager_global(dh);
                Sandboxes::default()
            },
            departed_clients: DepartedClients::default(),
            client_arrivals: None,
            pidfd_refusal_warned: false,
            // Version 6, so that surfaces are told their preferred buffer scale (`scale.rs`).
            compositor_state: CompositorState::new_v6::<State>(dh),
            // What Yuna does for every toplevel, which clients show controls for: not minimising,
            // until the shell shows the minimised windows (ADR-0173).
            xdg_shell_state: XdgShellState::new_with_capabilities::<State>(
                dh,
                [WmCapabilities::Fullscreen, WmCapabilities::Maximize],
            ),
            _xdg_decoration_state: XdgDecorationState::new::<State>(dh),
            shm_state: ShmState::new::<State>(dh, Vec::new()),
            seat_state,
            served,
            seat: Some(data),
            _output_manager_state: OutputManagerState::new_with_xdg_output::<State>(dh),
            _presentation_state: PresentationState::new::<State>(dh, Monotonic::ID as u32),
            _cursor_shape_state: CursorShapeManagerState::new::<State>(dh),
            selections: Selections::new(dh),
            dmabuf_state,
            dmabuf_offer,
            _viewporter_state: ViewporterState::new::<State>(dh),
            _fractional_scale_state: FractionalScaleManagerState::new::<State>(dh),
            popups: PopupManager::default(),
            xdg_activation_state: XdgActivationState::new::<State>(dh),
            _xdg_dialog_state: XdgDialogState::new::<State>(dh),
            screencopy: {
                crate::wlr_screencopy::manager_global(dh);
                ScreencopyState::new(dh)
            },
            text_fields: {
                crate::text_input::manager_global(dh);
                crate::text_input::TextFields::default()
            },
            virtual_input: crate::virtual_input::VirtualInputState::new(dh, served),
            pending_captures: Vec::new(),
            captures_out,
            wlr_copies: crate::wlr_screencopy::WlrCopies::default(),
            captured: Vec::new(),
            watches: crate::changes::Watches::default(),
            next_capture_ticket: 1,
            applied: Vec::new(),
            applied_in_tree: Vec::new(),
            applied_unread: HashSet::new(),
            committed_content: false,
            committing_client: None,
            next_frame_id: 1,
            input_device: crate::frame_record::InputDevice::Seat,
            input_call: None,
            colour: {
                crate::colour::protocol::manager_global(dh);
                ColourState::new()
            },
            xwayland_notes: Vec::new(),
            x11: {
                // Seen by the seat's Xwayland alone (`xwayland/shell.rs`).
                crate::xwayland::shell_global(dh);
                crate::xwayland::X11Windows::default()
            },
            scene_feed: None,
            frame_lists: crate::frames::FrameLists::default(),
            frames_out: crate::flights::FramesOut::new(),
            recovery: crate::recovery::Recovery::new(device.clone()),
            waits: crate::waits::Waits::new().map_err(|e| Error::EventLoop(e.to_string()))?,
            layer_shell: {
                yuna_wayland::create_layer_shell_global::<State>(
                    dh,
                    crate::security_context::is_trusted,
                );
                crate::layer_shell::LayerShell::default()
            },
        };
        if served != ServedSeat::Owner {
            state.act_as_input_method(seat);
        }
        Ok(state)
    }

    /// The id the next output added gets: ids increase and are never reused. An output takes it
    /// ([`State::take_output_id`]) once the layout holds it, so that one refused spends none.
    pub(crate) fn next_output_id(&self) -> OutputId {
        OutputId(self.next_output_id)
    }

    /// Takes [`State::next_output_id`]: an output was made with it.
    pub(crate) fn take_output_id(&mut self) {
        self.next_output_id += 1;
    }

    pub(crate) fn output_index(&self, id: OutputId) -> Option<usize> {
        self.outputs.iter().position(|o| o.id == id)
    }

    /// Frees the renderer's textures of the surfaces and dmabufs that went since the last round,
    /// without drawing. A frame frees them too, but nothing draws for a hidden window that closes,
    /// and its textures would stay in memory at rest. Also lets go of each dmabuf a
    /// commit of this round gives back to its client, before the client is told: a frame of another
    /// output, or a capture, could else wait for what it draws there (ADR-0210).
    pub(crate) fn release_textures(&mut self) {
        if !std::mem::take(&mut self.buffers_changed) {
            return;
        }
        if let Some(feed) = &mut self.scene_feed {
            feed.release_textures(&mut self.renderer);
        }
        self.renderer.collect();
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
        tracing::debug!(?reason, xwayland = self.xwayland.is_some(), "a client left");
        let unfinished = self.unfinished_images.load(Ordering::Relaxed);
        if unfinished > 0 {
            tracing::info!(
                pid = self.process.pid,
                images = unfinished,
                "a client left whose images were shown while it still drew in them"
            );
        }
        let departed = Departed {
            client,
            number: self.rest_number,
            process: self.process.clone(),
            reason,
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
                if let Some(seat) = &mut self.seat {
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
        self.buffers_changed = true;
        self.waits_surface_destroyed(surface);
        if let Some(parent) = get_parent(surface) {
            self.subsurface_gone(surface, &parent);
        }
        // The boundary: each module of Yuna's own drops its record of the surface.
        self.colour.surface_destroyed(&surface.id());
        if let Some(feed) = &mut self.scene_feed {
            feed.surface_destroyed(surface);
        }
        // A client may destroy a toplevel's surface before the toplevel: its window closes then.
        if self.toplevels.contains_key(&surface.id()) {
            self.toplevel_gone(surface);
        } else if get_role(surface) == Some(XDG_POPUP_ROLE) {
            self.popup_gone(surface);
        }
        if get_role(surface) == Some(crate::xwayland::SURFACE_ROLE) {
            self.x11.shell_surfaces.destroyed(&surface.id());
            self.x11_surface_destroyed(surface);
        }
        if get_role(surface) == Some(LAYER_SURFACE_ROLE) {
            self.layer_shell_surface_destroyed(surface);
        }
    }
}

impl State {
    /// The subsurface `surface` leaves the tree of `parent`, at once: no commit of its parent's need
    /// follow, so its window is drawn again without it here.
    fn subsurface_gone(&mut self, surface: &WlSurface, parent: &WlSurface) {
        let root = tree_root(parent);
        let toplevel = crate::popups::popup_toplevel(&root).unwrap_or_else(|| root.clone());
        let shown_on = self
            .toplevels
            .get(&toplevel.id())
            .and_then(|toplevel| toplevel.shown_on)
            .or_else(|| {
                self.layer_shell
                    .output_of(&yuna_wayland::ObjectId::from_raw(root.id()))
            });
        if let Some(output) = shown_on {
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
                }
                let mut attributes = states.cached_state.get::<SurfaceAttributes>();
                let assigned = &attributes.current().buffer;
                content |= assigned.is_some();
                if matches!(assigned, Some(BufferAssignment::Removed))
                    && let Some(feed) = &mut self.scene_feed
                {
                    feed.surface_emptied(surface);
                }
            },
            |_, _, _| true,
        );
        // It takes the buffers of the whole tree under a surface that waits for no parent, and does
        // nothing for another.
        on_commit_buffer_handler::<State>(&top);
        self.committing_client = committer;
        self.committed_content = content;
        self.buffers_changed |= content;
        if let Some(number) = committer {
            // A popup's commit is its window's, as its window's trees hold it.
            let toplevel = crate::popups::popup_toplevel(&root).unwrap_or_else(|| root.clone());
            let window = self.toplevels.get(&toplevel.id()).and_then(|t| t.window);
            let now = self.clock.now();
            if let Some(seat) = &mut self.seat {
                let surface = committed.id().protocol_id();
                seat.record.commit(now, number, surface, window, content);
            }
        }
        for surface in &surfaces {
            self.tell_surface_preferred_scale(&root, surface);
            // The boundary (`waits.rs`): Smithay has applied the surface's state, so each module
            // of Yuna's own applies its state of the same commit. The X11 shell's notice of a first
            // serial pairs the surface with its X11 window here, so that its window takes this very
            // commit.
            let commit = || crate::waits::applied_commit(surface);
            self.colour.surface_applied(&surface.id(), commit);
            if get_role(surface) == Some(crate::xwayland::SURFACE_ROLE)
                && let Some(applied) = self.x11.shell_surfaces.applied(surface, commit())
            {
                self.x11_surface_serial(applied.server, surface.clone(), applied.serial);
            }
        }
        if self.toplevels.contains_key(&root.id()) {
            self.toplevel_committed(&root, &surfaces);
        } else if get_role(&root) == Some(XDG_POPUP_ROLE) {
            self.popup_committed(&root, &surfaces);
        } else if get_role(&root) == Some(crate::xwayland::SURFACE_ROLE) {
            // An override-redirect window's: a menu or a tooltip.
            self.x11_menu_committed(&root);
        } else if get_role(&root) == Some(LAYER_SURFACE_ROLE) {
            self.layer_shell_committed(&root, &surfaces);
        }
        surfaces.clear();
        self.applied_in_tree = surfaces;
        self.committing_client = None;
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

/// The rest auditor's number of the client of `surface`: none once that client has left.
pub(crate) fn client_number(surface: &WlSurface) -> Option<u64> {
    let client = surface.client()?;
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
        self.capture_buffer_destroyed(buffer);
        // A dmabuf was imported when its buffer was created (`dmabuf.rs`): its texture goes with
        // it, even if nothing draws again.
        if get_dmabuf(buffer).is_ok() {
            self.buffers_changed = true;
        }
        if let Some(feed) = &mut self.scene_feed {
            feed.buffer_destroyed(buffer);
        }
    }
}

impl ShmHandler for State {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}

impl SeatHandler for State {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<State> {
        &mut self.seat_state
    }

    /// The cursor the client under the seat's pointer asked for, through `wl_pointer.set_cursor`
    /// or `cursor-shape`. Smithay passes on only a request whose serial is the pointer's last
    /// `enter` to that client, or, while a button or a drag holds the pointer, any of the client
    /// that holds it.
    fn cursor_image(&mut self, _seat: &Seat<State>, image: CursorImageStatus) {
        if let Some(data) = &mut self.seat {
            data.cursor = image;
        }
    }
}

/// Needed by `cursor-shape`, which also sets a tablet tool's cursor; Yuna has no tablet.
impl smithay::input::tablet::TabletSeatHandler for State {
    type ToolFocus = WlSurface;
}

/// Needed by Smithay's pointer on a `WlSurface`; no pointer constraint is offered yet.
impl PointerConstraintsHandler for State {}

impl OutputHandler for State {}

/// Narrow read-only view of [`State`] passed to [`crate::layer_shell::LayerShell`].
struct LayerShellCoreView<'a> {
    display_handle: &'a DisplayHandle,
    outputs: &'a [VirtualOutput],
    layout: &'a Layout,
    seat: SeatId,
}

/// Resolves a `yuna_wayland::ObjectId` to a live `WlSurface` whose Smithay `SurfaceUserData` is
/// still attached (returns `None` during or after `wl_surface` destruction).
fn live_wl_surface(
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
        with_states(&wl, |states| {
            matches!(
                states
                    .cached_state
                    .get::<SurfaceAttributes>()
                    .pending()
                    .buffer,
                Some(BufferAssignment::NewBuffer(_))
            )
        })
    }

    fn output_of(&self, output: &yuna_wayland::ObjectId) -> Option<OutputId> {
        let raw = output.raw()?;
        let wl = WlOutput::from_id(self.display_handle, raw.clone()).ok()?;
        let smithay_output = SmithayOutput::from_resource(&wl)?;
        self.outputs
            .iter()
            .find(|o| o.output == smithay_output)
            .map(|o| o.id)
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
    fn wl_surface_of(&self, id: &yuna_wayland::ObjectId) -> Option<WlSurface> {
        live_wl_surface(&self.display_handle, id)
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
                layout: &self.layout,
                seat: self.served.id(),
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
                    if let (Some(wl), Some(index)) =
                        (self.wl_surface_of(&surface), self.output_index(output))
                    {
                        let smithay_output = &self.outputs[index].output;
                        with_surfaces_surface_tree(&wl, |s, _| smithay_output.enter(s));
                        self.tell_preferred_scale(&wl, output);
                    }
                }
                LayerShellChange::LeaveOutput { surface, output } => {
                    if let (Some(wl), Some(index)) =
                        (self.wl_surface_of(&surface), self.output_index(output))
                    {
                        let smithay_output = &self.outputs[index].output;
                        with_surfaces_surface_tree(&wl, |s, _| smithay_output.leave(s));
                        // No frame will show what it last committed.
                        crate::frames::discard_presentation_feedback(&wl);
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
                    if under_fullscreen && covered {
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
                LayerShellChange::DismissPopup { popup: _ } => {
                    // Unparented `xdg_popup` objects (the only ones `get_popup` accepts) are
                    // already dismissed once in `State::popup_created` (`popups.rs`); real layer
                    // popups come in M2.13.
                }
            }
        }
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
        if has_buffer
            && let Some(output) = self.layer_shell.output_of(&id)
            && let Some(index) = self.output_index(output)
        {
            for surface in surfaces {
                self.outputs[index].output.enter(surface);
            }
        }
        self.run_layer_shell(|module, view| {
            module.surface_applied(view, &id, commit, has_buffer, content)
        });
        let covered = |output| {
            let index = self.output_index(output);
            index.is_some_and(|index| self.outputs[index].covered)
        };
        if self.layer_shell.is_hidden(&id, covered) {
            crate::frames::discard_presentation_feedback(root);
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
    /// layer's alone.
    pub(crate) fn shown_layer_surfaces_on(&self, index: usize) -> Vec<WlSurface> {
        if self.layer_shell.is_empty() {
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

    /// The layer surfaces that a fullscreen window hides, with when each was last called back: they
    /// get their frame callbacks at the hidden windows' rate (`frames.rs`).
    pub(crate) fn covered_layer_surfaces(&self) -> Vec<(WlSurface, Option<Duration>)> {
        self.outputs
            .iter()
            .filter(|output| output.covered)
            .flat_map(|output| self.layer_shell.mapped_surfaces_on(output.id))
            .filter(|(_, under_fullscreen)| *under_fullscreen)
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
