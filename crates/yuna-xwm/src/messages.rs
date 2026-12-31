//! What passes between a manager and Yuna's side of it: the events it posts,
//! [`ManagerEvent`], and the commands Yuna sends back, [`Command`], with the values they
//! carry. They are plain data, apart from the code on either side, so that one file shows all
//! the manager tells Yuna and all it takes.
//!
//! In the manager, `x11_events.rs` posts what X11 windows do and
//! `commands.rs` carries the commands out, the selections' and the drags' through
//! `bridge.rs` and `xdnd.rs`; on Yuna's side, `yuna-core`'s `xwayland/mod.rs` gives it
//! its turns and takes its start and end, and `windows.rs`, `answers.rs`,
//! `selections.rs` and `drags.rs`, beside it, take the other events and send the
//! commands.

use std::os::fd::OwnedFd;

use uwui_x11::protocol::xproto::Window;
use yuna_types::{ClientId, Selection};

use crate::bridge::WaylandReader;
use crate::properties::{Properties, X11Rect};

/// What the manager posts to Yuna. Nothing is posted of a window made past its
/// client's [`MAX_PROPERTIES_PER_CLIENT`](crate::MAX_PROPERTIES_PER_CLIENT): Yuna never knows it.
#[derive(Debug)]
pub enum ManagerEvent {
    /// It took charge: `WM_S0` is its, and X11 clients are let in.
    Ready,
    /// A top-level window appeared: created on the root, or reparented to it.
    Created {
        /// The window.
        window: Window,
        /// The X11 client that made it: the bits of its id that name its client.
        client: u32,
        /// Whether it is override-redirect: placed by its client, never managed.
        override_redirect: bool,
        /// Its rectangle, as its client made it.
        geometry: X11Rect,
        /// Its process, as X11's own record of its client's connection gives it (XRes): never
        /// Xwayland's, which is Yuna's own through the socket pair.
        pid: Option<i32>,
        /// All that Yuna reads of it.
        properties: Box<Properties>,
    },
    /// A property Yuna reads changed: all of them, as they are now.
    Properties {
        /// The window.
        window: Window,
        /// All that Yuna reads of it.
        properties: Box<Properties>,
    },
    /// It asks to be mapped: Yuna maps it, or not, with [`Command::Map`].
    MapRequest(Window),
    /// It is mapped; override-redirect or not, as it is at that moment.
    Mapped {
        /// The window.
        window: Window,
        /// Whether it is override-redirect.
        override_redirect: bool,
    },
    /// An override-redirect window moved or changed size: its rectangle now.
    Configured {
        /// The window.
        window: Window,
        /// Its rectangle now.
        rect: X11Rect,
    },
    /// A mapped override-redirect window's place in X11's stacking: just above `above`, the
    /// mapped override-redirect window below it, or below every other one with none. Posted when
    /// it is mapped and each time its client restacks it.
    Restacked {
        /// The window.
        window: Window,
        /// The window just below it; none, it is the lowest.
        above: Option<Window>,
    },
    /// It is unmapped: withdrawn by its client, or about to be destroyed.
    Unmapped(Window),
    /// It is gone, destroyed, or reparented away from the root.
    Destroyed(Window),
    /// It asks to be moved or resized to `asked`, its current place on the axes it does not
    /// name: answered with a [`Command::Configure`].
    ConfigureRequest {
        /// The window.
        window: Window,
        /// The rectangle asked.
        asked: X11Rect,
    },
    /// Xwayland gave its Wayland surface this serial (xwayland-shell-v1).
    SurfaceSerial {
        /// The window.
        window: Window,
        /// Its surface's serial.
        serial: u64,
    },
    /// Its client asks to change its states (`_NET_WM_STATE`).
    StateRequest {
        /// The window.
        window: Window,
        /// What it asks.
        change: StateChange,
    },
    /// Its client asks to be minimised: `WM_CHANGE_STATE` with `IconicState` (ICCCM 4.1.4), or
    /// `_NET_WM_STATE` adding `_NET_WM_STATE_HIDDEN` (EWMH). Yuna decides
    /// ([ADR-0168](../../../docs/adr/0168-yuna-minimises-a-window-out-of-the-layout-silent-back-in-its-place.md)).
    /// Removing or toggling `_NET_WM_STATE_HIDDEN` is never posted: a window comes back by
    /// activation, not by asking.
    MinimiseRequest(Window),
    /// Its client asks for it to be activated (`_NET_ACTIVE_WINDOW`).
    ActivateRequest(Window),
    /// Its sync counter reached `value` (`_NET_WM_SYNC_REQUEST`): it drew the size the sync
    /// request of that value came with, or a later one. Each change of the counter is posted.
    SyncCounter {
        /// The window.
        window: Window,
        /// The counter's value.
        value: u64,
    },
    /// Its client answered a ping (`_NET_WM_PING`).
    PingAnswered(Window),
    /// An X11 client took `selection`, the `owner`-th owner the manager saw. Its targets read,
    /// it offers these MIME types: none when Wayland can read nothing of it. `wayland_serial` is
    /// the serial of the last Wayland selection the manager was told of then.
    SelectionTaken {
        /// The selection.
        selection: Selection,
        /// The owner's number.
        owner: u64,
        /// What it offers.
        mime_types: Vec<String>,
        /// The last Wayland selection the manager was told of.
        wayland_serial: u64,
    },
    /// No one owns `selection` any more: its X11 owner set none, or its window or its client
    /// went.
    SelectionDropped(Selection),
    /// An X11 client reads the seat's Wayland `selection` as `mime_type`: Yuna answers transfer
    /// `transfer` with [`Command::WaylandData`].
    ReadWayland {
        /// The selection.
        selection: Selection,
        /// The MIME type read.
        mime_type: String,
        /// The transfer's number.
        transfer: u64,
        /// The X11 client that reads: the bits of its window's id that name it.
        client: u32,
    },
    /// A transfer of [`Command::SendToWayland`] or [`Command::SendX11Drag`] ended, whatever its
    /// outcome, refused at once included: one fewer runs for the client of its reader
    /// ([`WaylandReader::client`]).
    TransferToWaylandEnded(Option<ClientId>),
    /// An X11 client took `XdndSelection`, the `drag`-th taking the manager saw: an X11 drag, if
    /// Yuna starts it. `client` is the bits of the owner's id that name its client.
    X11DragOffered {
        /// The drag's number.
        drag: u64,
        /// The X11 client whose drag it is.
        client: u32,
    },
    /// X11 drag `drag`'s source sent `XdndEnter` to the proxy, then its first `XdndPosition`: it
    /// offers these MIME types, and proposes `action`.
    X11DragEntered {
        /// The drag's number.
        drag: u64,
        /// What it offers.
        mime_types: Vec<String>,
        /// The action its source proposes.
        action: DragAction,
    },
    /// X11 drag `drag`'s source sent `XdndLeave` to the proxy.
    X11DragLeft(u64),
    /// X11 drag `drag`'s source sent `XdndDrop` to the proxy: Yuna answers with
    /// [`Command::FinishX11Drag`].
    X11DragDropped(u64),
    /// The action X11 drag `drag`'s positions propose changed.
    X11DragAction {
        /// The drag's number.
        drag: u64,
        /// The action its source proposes now.
        action: DragAction,
    },
    /// X11 drag `drag` ended on X11's side: its source gave `XdndSelection` up or left, another
    /// took it, or its drop was not finished in time.
    X11DragEnded(u64),
    /// The proxy was mapped for X11 drag `drag`.
    DragProxyMapped(u64),
    /// The proxy was unmapped while X11 drag `drag` is in the hand.
    DragProxyUnmapped(u64),
    /// The X11 target of Wayland drag `drag` changed its answer: whether it accepts, its action.
    WaylandDragStatus {
        /// The drag's number.
        drag: u64,
        /// Whether its target accepts.
        accepted: bool,
        /// The action its target would perform.
        action: DragAction,
    },
    /// The X11 target of Wayland drag `drag` reads it as `mime_type`: Yuna answers transfer
    /// `transfer` with [`Command::WaylandData`].
    ReadWaylandDrag {
        /// The drag's number.
        drag: u64,
        /// The MIME type read.
        mime_type: String,
        /// The transfer's number.
        transfer: u64,
    },
    /// Wayland drag `drag` ended on X11's side: performed with this action, as its target's
    /// `XdndFinished` said; or not, refused, never answered, its target or its `XdndSelection`
    /// gone.
    WaylandDragEnded {
        /// The drag's number.
        drag: u64,
        /// The action performed; none when the drop was not, or never came.
        performed: Option<DragAction>,
    },
    /// It stopped, for this reason: its last event.
    Stopped(Stop),
}

impl ManagerEvent {
    /// The window it is of, for an event of one window: what names the X11 client behind a
    /// wake (`yuna-core`'s `rest.rs`).
    pub fn window(&self) -> Option<Window> {
        match self {
            ManagerEvent::Created { window, .. }
            | ManagerEvent::Properties { window, .. }
            | ManagerEvent::MapRequest(window)
            | ManagerEvent::Mapped { window, .. }
            | ManagerEvent::Configured { window, .. }
            | ManagerEvent::Restacked { window, .. }
            | ManagerEvent::Unmapped(window)
            | ManagerEvent::Destroyed(window)
            | ManagerEvent::ConfigureRequest { window, .. }
            | ManagerEvent::SurfaceSerial { window, .. }
            | ManagerEvent::StateRequest { window, .. }
            | ManagerEvent::MinimiseRequest(window)
            | ManagerEvent::ActivateRequest(window)
            | ManagerEvent::SyncCounter { window, .. }
            | ManagerEvent::PingAnswered(window) => Some(*window),
            // Named in full, so that a new event of a window is not missed.
            ManagerEvent::Ready
            | ManagerEvent::SelectionTaken { .. }
            | ManagerEvent::SelectionDropped(_)
            | ManagerEvent::ReadWayland { .. }
            | ManagerEvent::TransferToWaylandEnded(_)
            | ManagerEvent::X11DragOffered { .. }
            | ManagerEvent::X11DragEntered { .. }
            | ManagerEvent::X11DragLeft(_)
            | ManagerEvent::X11DragDropped(_)
            | ManagerEvent::X11DragAction { .. }
            | ManagerEvent::X11DragEnded(_)
            | ManagerEvent::DragProxyMapped(_)
            | ManagerEvent::DragProxyUnmapped(_)
            | ManagerEvent::WaylandDragStatus { .. }
            | ManagerEvent::ReadWaylandDrag { .. }
            | ManagerEvent::WaylandDragEnded { .. }
            | ManagerEvent::Stopped(_) => None,
        }
    }
}

/// A change of states a client asks, as Yuna takes it: each state it names, added, removed or
/// toggled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateChange {
    /// What is done to the states named.
    pub action: StateAction,
    /// Whether `_NET_WM_STATE_FULLSCREEN` is named.
    pub fullscreen: bool,
    /// `_NET_WM_STATE_MAXIMIZED_HORZ`: full width in Yuna's layout.
    pub maximized: bool,
}

/// What a `_NET_WM_STATE` message does to the states it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateAction {
    /// They are removed.
    Remove,
    /// They are added.
    Add,
    /// Each is turned over.
    Toggle,
}

/// Why the manager stopped.
#[derive(Debug)]
pub enum Stop {
    /// Xwayland closed the connection: it is ending.
    Closed,
    /// Something failed; its reason.
    Failed(String),
    /// It panicked.
    Panicked,
}

/// The states a window is told: `_NET_WM_STATE`, and `WM_STATE` for `minimised`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NetState {
    /// Fullscreen.
    pub fullscreen: bool,
    /// Full width in the layout: maximised, on both axes, as X11 says it.
    pub maximized: bool,
    /// Hidden: on no output, X11's way of saying `suspended`.
    pub hidden: bool,
    /// Minimised: `WM_STATE` is `IconicState` (ICCCM 4.1.3.1), and `_NET_WM_STATE` holds
    /// `_NET_WM_STATE_HIDDEN` whatever `hidden` says. Not minimised, `WM_STATE` is
    /// `NormalState`.
    pub minimised: bool,
}

/// What a program of Wayland's side offers X11, by a selection or a drag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offered {
    /// The client that offers it, whose share the types it makes known to X11 come from
    /// ([`MAX_X11_MIME_ATOMS_PER_CLIENT`](crate::MAX_X11_MIME_ATOMS_PER_CLIENT)); none for an agent.
    pub client: Option<ClientId>,
    /// Its MIME types: [`MAX_MIME_TYPES`](crate::MAX_MIME_TYPES) at most, each of
    /// [`MAX_MIME_TYPE_BYTES`](crate::MAX_MIME_TYPE_BYTES) at most.
    pub mime_types: Vec<String>,
}

/// What Yuna's loop asks of the manager.
#[derive(Debug)]
pub enum Command {
    /// Maps a window that asked to be, its `WM_STATE` Normal.
    Map(Window),
    /// Moves and sizes a window, and tells it so with a synthetic `ConfigureNotify`. With
    /// `sync`, a `_NET_WM_SYNC_REQUEST` of that value goes first, and Xwayland holds the window's
    /// commits (`_XWAYLAND_ALLOW_COMMITS` 0) until [`Command::AllowCommits`].
    Configure {
        /// The window.
        window: Window,
        /// Its new rectangle.
        rect: X11Rect,
        /// The sync request's value, with one.
        sync: Option<u64>,
    },
    /// Lets Xwayland commit a window's surface again, after a sync request.
    AllowCommits(Window),
    /// Pings a window (`_NET_WM_PING`); its answer comes as [`ManagerEvent::PingAnswered`].
    Ping(Window),
    /// Sets the states a window is told, and its `WM_STATE` when it changes.
    State {
        /// The window.
        window: Window,
        /// Its states.
        state: NetState,
    },
    /// Gives the X input focus to a window, as its model asks (ICCCM 4.1.7), and names it in
    /// `_NET_ACTIVE_WINDOW`; or to none.
    Focus(Option<Window>),
    /// Asks a window to close, through `WM_DELETE_WINDOW` when it takes it, else ends its client.
    Close(Window),
    /// Stacks these windows in this order, bottom to top: Xwayland finds the window under the
    /// pointer through X11's stacking, so the windows Yuna shows lie above those it hides. The
    /// windows Yuna is not told of, past their client's limit, that the manager mapped stay below
    /// them all.
    Restack(Vec<Window>),
    /// The seat's Wayland `selection`, its `serial`-th, is a Wayland client's offering these MIME
    /// types, for which the manager takes the X11 selection; or none, and the manager releases
    /// it if it holds it.
    OwnSelection {
        /// The selection.
        selection: Selection,
        /// The Wayland selection's number.
        serial: u64,
        /// What it offers; none, there is none. In a box, as [`Command::SendToWayland`]'s reader.
        offered: Option<Box<Offered>>,
    },
    /// Wayland's side emptied `selection`, offered by X11 owner `owner`: that owner loses it in
    /// X11 too, if it still has it.
    DisownSelection {
        /// The selection.
        selection: Selection,
        /// The X11 owner's number.
        owner: u64,
    },
    /// A Wayland client reads `selection`, offered by X11 owner `owner`, as `mime_type`, for
    /// `reader`. Its end is posted, [`ManagerEvent::TransferToWaylandEnded`].
    SendToWayland {
        /// The selection.
        selection: Selection,
        /// The X11 owner's number.
        owner: u64,
        /// The MIME type read.
        mime_type: String,
        /// In a box: the commands owed are bounded in bytes
        /// (`owed.rs`), and none grows for the few that carry one.
        reader: Box<WaylandReader>,
    },
    /// The read end of the pipe the Wayland source writes into for transfer `transfer` of
    /// [`ManagerEvent::ReadWayland`] or [`ManagerEvent::ReadWaylandDrag`]; none when the source
    /// cannot be read.
    WaylandData {
        /// The transfer's number.
        transfer: u64,
        /// The pipe's read end.
        source: Option<OwnedFd>,
    },
    /// Shows the proxy for X11 drag `drag`, over a Wayland window or over nothing, or hides it.
    ShowDragProxy {
        /// The drag's number.
        drag: u64,
        /// Shown, or hidden.
        shown: bool,
    },
    /// The Wayland target's answer to X11 drag `drag`, which its source's `XdndStatus` carries.
    AnswerX11Drag {
        /// The drag's number.
        drag: u64,
        /// Whether the Wayland target accepts.
        accepted: bool,
        /// The action it would perform.
        action: DragAction,
    },
    /// A Wayland target reads X11 drag `drag` as `mime_type`, for `reader`. Its end is posted,
    /// [`ManagerEvent::TransferToWaylandEnded`].
    SendX11Drag {
        /// The drag's number.
        drag: u64,
        /// The MIME type read.
        mime_type: String,
        /// In a box, as [`Command::SendToWayland`]'s.
        reader: Box<WaylandReader>,
    },
    /// Ends X11 drag `drag` with `XdndFinished`: accepted and the action performed, or refused.
    FinishX11Drag {
        /// The drag's number.
        drag: u64,
        /// Whether the drop was accepted.
        accepted: bool,
        /// The action performed.
        action: DragAction,
    },
    /// Ends X11 drag `drag`, which Yuna gave up: its source is told no more, but that its drop is
    /// refused, whether it dropped already or does later.
    ForgetX11Drag(u64),
    /// Wayland drag `drag` reached an X11 window for the first time: what it offers, and the action
    /// it proposes.
    StartWaylandDrag {
        /// The drag's number.
        drag: u64,
        /// What it offers.
        offered: Box<Offered>,
        /// The action its source proposes.
        action: DragAction,
    },
    /// Wayland drag `drag` is over this X11 window at this point in root pixels, or over none.
    WaylandDragOver {
        /// The drag's number.
        drag: u64,
        /// The window and the point; none, it is over no X11 window.
        over: Option<(Window, (i16, i16))>,
    },
    /// Wayland drag `drag` was released over its X11 target: dropped if the target accepted, else
    /// left, and the outcome posted, [`ManagerEvent::WaylandDragEnded`].
    DropWaylandDrag(u64),
    /// Wayland drag `drag` ends on X11's side, with nothing posted: left if not dropped, its
    /// `XdndSelection` released.
    CancelWaylandDrag(u64),
}

/// What a drop does with the data, as Wayland and XDND both name it; none for a target that
/// accepts nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DragAction {
    /// The target accepts nothing.
    #[default]
    None,
    /// The target takes a copy.
    Copy,
    /// The target takes the data, which its source then deletes.
    Move,
    /// The target asks the user which.
    Ask,
}
