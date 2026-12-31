//! Yuna's X11 window manager, one per Xwayland
//! ([ADR-0066](../../../docs/adr/0066-yunas-own-x11-window-manager-on-x11rb.md)): a future that Yuna's loop
//! moves in turns ([`X11Manager::advance`]), and that gives its turn back wherever it would wait on X11, so that the
//! loop never does.
//!
//! It connects through Xwayland's `-wm` socket once `-displayfd` has said Xwayland is ready, then
//! takes charge in an order that lets no X11 client read a setting before it exists
//! ([ADR-0067](../../../docs/adr/0067-one-xwayland-per-seat-on-demand-behind-a-cookie.md)):
//!
//! 1. XFixes' disconnection mode, *terminate*, for its own connection: Xwayland's `-terminate`
//!    fires only once every client left has asked it, the manager included.
//! 2. `RESOURCE_MANAGER` on the root, `Xft.dpi` at 96 × S, S being the scale Xwayland's client
//!    was given ([ADR-0068](../../../docs/adr/0068-x11-windows-drawn-by-yuna-through-an-area-filter.md)).
//! 3. XSETTINGS: `Xft/DPI` with it, and a window scale of 1, since X11 programs draw in X11
//!    pixels.
//! 4. The drags' proxy, unmapped (`xdnd.rs`), and XFixes' selection events on the manager's
//!    window, for `CLIPBOARD`, `PRIMARY` and `XdndSelection`: no X11 client's selection or drag
//!    goes unseen (`bridge.rs`). The floor, unmapped too, which divides X11's stacking:
//!    the windows Yuna stacks lie above it.
//! 5. Composite's manual redirection of the root's windows, and SubstructureRedirect on the root:
//!    Yuna draws and places X11 windows.
//! 6. `_NET_SUPPORTED`, `_NET_SUPPORTING_WM_CHECK`, and the root's empty `_NET_CLIENT_LIST`,
//!    `_NET_CLIENT_LIST_STACKING` and `_NET_ACTIVE_WINDOW`.
//! 7. `WM_S0`, last: Xwayland listens on its sockets only from then on, so the first client
//!    finds everything above in place.
//!
//! Then it serves. It follows each top-level window, a child of the root: it reads the
//! properties Yuna needs when the window appears and each time one changes, bounded
//! (`properties.rs`), and posts them with what the window does to Yuna's loop, [`ManagerEvent`]: its creation, its asking to be mapped or configured, its mapping,
//! unmapping and destruction, an override-redirect window's moves and place in X11's stacking,
//! which the manager follows from the root's events, the serial that pairs it with its Wayland
//! surface (`WL_SURFACE_SERIAL`, a client message Xwayland sends the manager; a client's copy is
//! ignored), its sync counter's changes, and the client messages it sends: `_NET_WM_STATE`,
//! `_NET_ACTIVE_WINDOW`, `WM_CHANGE_STATE`, a ping's answer. It reads the properties of
//! [`MAX_PROPERTIES_PER_CLIENT`] windows of one X11 client at most: a window made past them is
//! followed without them, and Yuna is never told of it. The manager maps it when it asks, as
//! Yuna maps a window past its client's limit in the layout, and it never shows; it is not
//! in `_NET_CLIENT_LIST`. Such a window, override-redirect or not, is kept below every window Yuna
//! stacks, where it takes no click from one Yuna shows. Yuna decides, and its [`Command`]s come back through
//! what Yuna owes the manager (`owed.rs`), bounded, which it takes in the turn that follows
//! and between X11's events: map, configure with or without a sync request, let
//! commits go, set the states, focus, close, ping, restack. A manager that stops taking them is ended
//! with its Xwayland (yuna-core's `xwayland/mod.rs`). What follows from a decision by ICCCM and EWMH alone,
//! the manager does itself: `WM_STATE` at the map and at a withdrawal, `_NET_FRAME_EXTENTS`,
//! `_NET_CLIENT_LIST`, set once per batch of events and commands, the synthetic
//! `ConfigureNotify` after a configure (ICCCM 4.1.5), the focus model (ICCCM 4.1.7), whether a
//! window is asked to close or its client is ended, and at a withdrawal the deletion of `_NET_WM_STATE`, and of `_XWAYLAND_ALLOW_COMMITS`
//! if a sync request held it. A window's minimising is Yuna's decision
//! ([ADR-0168](../../../docs/adr/0168-yuna-minimises-a-window-out-of-the-layout-silent-back-in-its-place.md)):
//! `WM_CHANGE_STATE` with `IconicState`, and `_NET_WM_STATE` adding `_NET_WM_STATE_HIDDEN`, are
//! posted as [`ManagerEvent::MinimiseRequest`]; removing or toggling `_NET_WM_STATE_HIDDEN` is
//! left, a window coming back by activation. Yuna then tells the
//! state, [`Command::State`]: `WM_STATE` `IconicState` while the window is minimised, and
//! `NormalState` again once it is back. `_NET_WM_MOVERESIZE` is taken and logged: Yuna has no
//! interactive move.
//!
//! It also carries the seat's clipboard and primary selection between X11 and Wayland, both ways
//! (`bridge.rs`): it posts what X11 clients copy and ask, and takes Yuna's word of what Wayland
//! clients copy, the pipes of their pastes, and the data of their selections. And it speaks XDND
//! for drags between them, both ways (`xdnd.rs`): it posts what X11 sources and targets say, and
//! answers them at once from what Yuna last told it.
//!
//! **Its time.** The transfers' and the drags' time limits run on Yuna's clock, real or manual, as it is at each of
//! its turns (`shared.rs`). It says its earliest limit ([`X11Manager::limit`]), which Yuna's clock holds as a
//! deadline: the manager has its turn then, at that time, within a test's advance too. The watchdog of what it has not
//! taken stays on real time: it judges an Xwayland that does not answer.
//!
//! **No reparenting.** The manager never puts a window inside a frame of its own: Yuna draws no
//! title bars ([ADR-0024](../../../docs/adr/0024-no-title-bars.md)), so a frame would only
//! cost a window and a round trip each. Its known consequence: Java's AWT, which waits for a
//! reparenting manager unless told otherwise, needs `_JAVA_AWT_WM_NONREPARENTING=1`
//! ([debt](../../../docs/debt.md#xwayland)).
//!
//! Its connection (`wire.rs`) carries the bytes that `uwui-x11` makes and reads.
//!
//! It ends when Yuna drops it, when Xwayland closes the connection, or on an error, a panic too: it then says why, last
//! ([`ManagerEvent::Stopped`]), and Yuna ends that Xwayland. A panic ends it alone, since it touches nothing of Yuna's
//! state (`contained`). Nothing an X11 client sends can make it panic: every value it reads is checked. A
//! debug build panics on demand, for the test of that path (`YUNA_PANIC_ON_X11_CLOSE`,
//! `commands.rs`).
//!
//! Its parts:
//!
//! - this file: what Yuna holds of it, its turns, its end, taking charge in the order above with the settings
//!   it writes, and what the parts share: the atoms, and the manager's state, `Manager`, with
//!   each window it follows, `Tracked`;
//! - `messages.rs`: what it posts, [`ManagerEvent`], and the commands it takes,
//!   [`Command`];
//! - `shared.rs`: its time, what it posted, and what wakes Yuna's loop for it;
//! - `owed.rs`: the commands Yuna sent that it has not taken yet, bounded, each with its time;
//! - `wire.rs`: the connection, over Xwayland's socket;
//! - `serve.rs`: its loop, where it sleeps, and the root's
//!   lists of windows it writes once a batch;
//! - `x11_events.rs`: X11's events;
//! - `commands.rs`: Yuna's commands;
//! - `reading.rs`: the properties it asks of a window, and its client's process;
//! - `properties.rs`: what those properties say, once read;
//! - `bridge.rs`: the clipboard and the primary selection, and every transfer's data;
//! - `latin1.rs`: text between X11's encoding and UTF-8;
//! - `xdnd.rs`: the drags.

mod bridge;
mod commands;
mod latin1;
mod messages;
mod owed;
mod properties;
mod reading;
mod serve;
mod shared;
mod wire;
mod x11_events;
mod xdnd;

use std::collections::HashMap;
use std::convert::Infallible;
use std::fmt;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use bridge::Bridge;
pub use bridge::{
    MAX_MIME_TYPE_BYTES, MAX_MIME_TYPES, MAX_X11_MIME_ATOMS, MAX_X11_MIME_ATOMS_PER_CLIENT,
    MAX_X11_TRANSFER_BYTES, MAX_X11_TRANSFERS, MAX_X11_TRANSFERS_PER_CLIENT, TOO_MANY_TRANSFERS,
    TransferEnd, WaylandReader, X11_TRANSFER_TIMEOUT, may_transfer,
};
#[cfg(debug_assertions)]
pub use commands::PANIC_ON_X11_CLOSE;
pub use messages::{
    Command, DragAction, ManagerEvent, NetState, Offered, StateAction, StateChange, Stop,
};
use owed::Owed;
#[cfg(debug_assertions)]
pub use owed::X11_OWED_BOUND;
pub use owed::{MAX_WINDOWS_COMMANDED, OverBound};
pub use properties::{FrameExtents, Properties, Protocols, SizeHints, WindowType, Wishes, X11Rect};
pub(crate) use shared::Shared;
use shared::Wakes;
use uwui_x11::connection::RequestNumber;
use uwui_x11::protocol::composite::{self, Redirect, RedirectSubwindows};
use uwui_x11::protocol::res;
use uwui_x11::protocol::sync::{self, Alarm, Counter};
use uwui_x11::protocol::xfixes::{
    self, ClientDisconnectFlags, SelectSelectionInput, SelectionEventMask, SetClientDisconnectMode,
};
use uwui_x11::protocol::xproto::{
    self, Atom, ChangeWindowAttributes, ChangeWindowAttributesValues, ClientMessage,
    ClientMessageData, CreateWindow, CreateWindowValues, EventMask, GetSelectionOwner, InternAtom,
    SetSelectionOwner, WindowClass, atom,
};
pub(crate) use wire::{CURRENT_TIME, ManagerConnection, NONE, values32};
use xdnd::Xdnd;

/// An X11 window's id.
pub type Window = xproto::Window;

/// The most windows of one X11 client whose properties the manager reads and Yuna is told of:
/// ADR-0131's figure for one client's windows in the layout (`MAX_WINDOWS_PER_CLIENT`), which no
/// program that shows its windows passes. Past it, a window costs the manager its record without
/// text, and Yuna nothing, where one with its properties costs each up to three texts of
/// `MAX_KEPT_TEXT_BYTES` (`properties.rs`).
pub const MAX_PROPERTIES_PER_CLIENT: usize = 1_000;

/// The DPI of an X11 program at scale 1, as X11 and its toolkits count it.
const BASE_DPI: f64 = 96.0;

/// ICCCM's `WM_STATE` values (4.1.3.1).
const WITHDRAWN_STATE: u32 = 0;
const NORMAL_STATE: u32 = 1;
const ICONIC_STATE: u32 = 3;

/// What a manager does, from its connection's opening on: it ends only as it fails.
type Work = Pin<Box<dyn Future<Output = Result<Infallible, Failure>>>>;

/// A manager, on Yuna's side: it moves only in the turns that Yuna's loop gives it ([`X11Manager::advance`]), and
/// ends, its connection closed, when it drops.
pub struct X11Manager {
    /// Its work ([`run`]); none once it stopped.
    work: Option<Work>,
    shared: Rc<Shared>,
}

impl X11Manager {
    /// The manager of the Xwayland whose `-wm` socket `wm` is, for a scale of `scale`. It does nothing before its
    /// first turn.
    pub fn new(wm: UnixStream, scale: f64, now: Duration) -> io::Result<X11Manager> {
        let owed = Owed::bounded_at(owed::owed_bound());
        let shared = Rc::new(Shared::new(owed, now, Wakes::on(&wm)?));
        Ok(X11Manager {
            work: Some(Box::pin(run(wm, scale, Rc::clone(&shared)))),
            shared,
        })
    }

    /// What Yuna's loop watches to give it a turn: readable when something it waits for came.
    pub fn wakes(&self) -> io::Result<OwnedFd> {
        self.shared.wakes.as_fd().try_clone_to_owned()
    }

    /// Adds `command`, sent at `now` on Yuna's clock, to what Yuna owes it, which it takes in its next turns. Refused past its bound,
    /// `MAX_OWED_BYTES`: the manager is that far behind, stalled. One that stopped never
    /// takes it.
    pub fn send(&self, command: Command, now: Duration) -> Result<(), OverBound> {
        let mut owed = self.shared.owed.borrow_mut();
        owed.push(command, now, Instant::now())
    }

    /// When the oldest command that it has not taken was sent; none when it owes none.
    pub fn owes_since(&self) -> Option<Instant> {
        self.shared.owed.borrow().untaken_since()
    }

    /// The earliest time limit of its transfers and drags, for which it wants a turn, on its clock's scale.
    pub fn limit(&self) -> Option<Duration> {
        self.shared.limit.get()
    }

    /// Gives it a turn, at `now` on Yuna's clock: it goes on until it waits for something, or for one event or one
    /// command. Never waits. Returns what it posted, in order, [`ManagerEvent::Stopped`] last of all, and whether
    /// it wants another turn at once. A panic of its ends it alone:
    /// `contain` is told `true` before its work and `false` after, for a panic hook that stops Yuna at one of its state.
    pub fn advance(&mut self, now: Duration, contain: fn(bool)) -> (Vec<ManagerEvent>, bool) {
        let Some(work) = &mut self.work else {
            return (Vec::new(), false);
        };
        // Nothing came to wake one that only gave its turn back.
        let woken = if self.shared.goes_on.get() {
            Ok(())
        } else {
            self.shared.wakes.take()
        };
        self.shared.turn_at(now);
        let polled = match woken {
            Ok(()) => contained(contain, || {
                work.as_mut().poll(&mut Context::from_waker(Waker::noop()))
            }),
            Err(error) => Some(Poll::Ready(Err(error.into()))),
        };
        let stop = match polled {
            Some(Poll::Pending) => return (self.shared.take_events(), self.shared.goes_on.get()),
            Some(Poll::Ready(Err(failure))) if is_closed(&*failure) => Stop::Closed,
            Some(Poll::Ready(Err(failure))) => Stop::Failed(failure.to_string()),
            None => Stop::Panicked,
        };
        self.work = None;
        self.shared.limit.set(None);
        self.shared.post(ManagerEvent::Stopped(stop));
        (self.shared.take_events(), false)
    }
}

/// Runs `work`, whose panic ends it alone: `None` then, the panic hook having logged it. The caller drops all that `work`
/// could have left half changed: it touches nothing of Yuna's state. `contain` is [`X11Manager::advance`]'s.
fn contained<T>(contain: fn(bool), work: impl FnOnce() -> T) -> Option<T> {
    contain(true);
    let done = catch_unwind(AssertUnwindSafe(work));
    contain(false);
    done.ok()
}

impl fmt::Debug for X11Manager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("X11Manager")
            .field("stopped", &self.work.is_none())
            .field("shared", &self.shared)
            .finish_non_exhaustive()
    }
}

/// Why the manager stopped: an X11 error, an I/O error, or what it found wrong.
pub(crate) type Failure = Box<dyn std::error::Error + Send + Sync>;

/// The atoms the manager names, each by its own name, all asked at once.
macro_rules! atoms {
    ($($name:ident,)*) => {
        /// The atoms the manager names.
        #[derive(Debug, Clone, Copy)]
        #[allow(non_snake_case, reason = "each is named as X11 names it")]
        pub(crate) struct Atoms {
            $(pub(crate) $name: Atom,)*
        }

        impl Atoms {
            #[allow(non_snake_case, reason = "each is named as X11 names it")]
            async fn of(connection: &ManagerConnection) -> Result<Atoms, Failure> {
                $(let $name = connection.ask(&InternAtom {
                    only_if_exists: false,
                    name: stringify!($name).as_bytes(),
                })?;)*
                Ok(Atoms {
                    $($name: connection
                        .answer($name, |reply| reply.atom)
                        .await?
                        .ok_or("X11 refused an atom")?,)*
                })
            }
        }
    };
}

atoms! {
    WM_S0,
    MANAGER,
    UTF8_STRING,
    COMPOUND_TEXT,
    WL_SURFACE_SERIAL,
    WM_PROTOCOLS,
    WM_DELETE_WINDOW,
    WM_TAKE_FOCUS,
    WM_STATE,
    WM_CHANGE_STATE,
    _NET_SUPPORTED,
    _NET_SUPPORTING_WM_CHECK,
    _NET_WM_NAME,
    _NET_WM_PID,
    _NET_WM_PING,
    _NET_WM_SYNC_REQUEST,
    _NET_WM_SYNC_REQUEST_COUNTER,
    _NET_STARTUP_ID,
    _NET_WM_STATE,
    _NET_WM_STATE_FULLSCREEN,
    _NET_WM_STATE_MAXIMIZED_HORZ,
    _NET_WM_STATE_MAXIMIZED_VERT,
    _NET_WM_STATE_HIDDEN,
    _NET_ACTIVE_WINDOW,
    _NET_WM_MOVERESIZE,
    _NET_CLIENT_LIST,
    _NET_CLIENT_LIST_STACKING,
    _NET_FRAME_EXTENTS,
    _NET_WM_WINDOW_TYPE,
    _NET_WM_WINDOW_TYPE_NORMAL,
    _NET_WM_WINDOW_TYPE_DIALOG,
    _NET_WM_WINDOW_TYPE_UTILITY,
    _NET_WM_WINDOW_TYPE_TOOLBAR,
    _NET_WM_WINDOW_TYPE_SPLASH,
    _NET_WM_WINDOW_TYPE_MENU,
    _NET_WM_WINDOW_TYPE_DROPDOWN_MENU,
    _NET_WM_WINDOW_TYPE_POPUP_MENU,
    _NET_WM_WINDOW_TYPE_TOOLTIP,
    _NET_WM_WINDOW_TYPE_NOTIFICATION,
    _NET_WM_WINDOW_TYPE_COMBO,
    _NET_WM_WINDOW_TYPE_DND,
    _NET_WM_WINDOW_TYPE_DOCK,
    _NET_WM_WINDOW_TYPE_DESKTOP,
    _MOTIF_WM_HINTS,
    _GTK_FRAME_EXTENTS,
    _XWAYLAND_RANDR_EMU_MONITOR_RECTS,
    _XWAYLAND_ALLOW_COMMITS,
    _XSETTINGS_S0,
    _XSETTINGS_SETTINGS,
    CLIPBOARD,
    TARGETS,
    TIMESTAMP,
    INCR,
    TEXT,
    DELETE,
    NULL,
    _YUNA_SELECTION,
    XdndAware,
    XdndProxy,
    XdndSelection,
    XdndTypeList,
    XdndActionList,
    XdndActionDescription,
    XdndEnter,
    XdndPosition,
    XdndStatus,
    XdndLeave,
    XdndDrop,
    XdndFinished,
    XdndActionCopy,
    XdndActionMove,
    XdndActionLink,
    XdndActionAsk,
    XdndActionPrivate,
}

/// Whether `failure` is Xwayland closing the connection.
fn is_closed(failure: &(dyn std::error::Error + 'static)) -> bool {
    failure.downcast_ref::<io::Error>().is_some_and(|error| {
        matches!(
            error.kind(),
            io::ErrorKind::UnexpectedEof
                | io::ErrorKind::ConnectionReset
                | io::ErrorKind::BrokenPipe
        )
    })
}

/// The manager's work: connects, takes charge, says so, then serves until Xwayland closes the connection or
/// something fails.
async fn run(wm: UnixStream, scale: f64, shared: Rc<Shared>) -> Result<Infallible, Failure> {
    let connection = ManagerConnection::open(wm, Rc::clone(&shared)).await?;
    let charge = take_charge(&connection, scale).await?;
    shared.post(ManagerEvent::Ready);
    let mut manager = Manager::new(&connection, charge, &shared);
    #[cfg(debug_assertions)]
    {
        manager.panic_on_close = commands::panic_on_close_asked();
    }
    manager.serve().await
}

/// What taking charge made: the atoms, the manager's own window, the drags' proxy and the floor.
struct Charge {
    atoms: Atoms,
    own: Window,
    proxy: Window,
    floor: Window,
}

/// Takes charge of Xwayland's root, in the order the module's documentation gives, and checks
/// that `WM_S0` is the manager's.
async fn take_charge(connection: &ManagerConnection, scale: f64) -> Result<Charge, Failure> {
    let atoms = Atoms::of(connection).await?;
    let root = connection.root;

    // 6 is the version of `SetClientDisconnectMode`; XFixes refuses a request above the version
    // its client asked, which the connection did as it opened.
    let xfixes = connection.version(&xfixes::EXTENSION);
    if xfixes.is_none_or(|(major, _)| major < 6) {
        return Err(
            format!("Xwayland's XFixes is version {xfixes:?}: `-terminate` needs 6").into(),
        );
    }
    connection
        .send_checked(&SetClientDisconnectMode {
            disconnect_mode: ClientDisconnectFlags::TERMINATE,
        })
        .await?;

    connection.set8(
        root,
        atom::RESOURCE_MANAGER,
        atom::STRING,
        resources(scale).as_bytes(),
    )?;

    // One window owns the manager's selections and is its check window; it is never mapped.
    let window = create_window(connection, root, 1, CreateWindowValues::default()).await?;
    connection.set8(
        window,
        atoms._XSETTINGS_SETTINGS,
        atoms._XSETTINGS_SETTINGS,
        &xsettings(0, &settings(scale)),
    )?;
    take_selection(connection, root, window, atoms._XSETTINGS_S0, &atoms)?;

    let proxy = xdnd::create_proxy(connection, root, &atoms).await?;
    let floor = create_window(connection, root, 1, CreateWindowValues::default()).await?;
    let owners = SelectionEventMask::SET_SELECTION_OWNER
        | SelectionEventMask::SELECTION_WINDOW_DESTROY
        | SelectionEventMask::SELECTION_CLIENT_CLOSE;
    for selection in [atoms.CLIPBOARD, atom::PRIMARY, atoms.XdndSelection] {
        connection.send(&SelectSelectionInput {
            window,
            selection,
            event_mask: owners,
        })?;
    }

    if !connection.has(&composite::EXTENSION) {
        return Err("Xwayland has no Composite".into());
    }
    connection
        .send_checked(&RedirectSubwindows {
            window: root,
            update: Redirect::MANUAL,
        })
        .await?;
    connection
        .send_checked(&ChangeWindowAttributes {
            window: root,
            value_list: ChangeWindowAttributesValues {
                event_mask: Some(EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY),
                ..Default::default()
            },
        })
        .await?;

    connection.set32(root, atoms._NET_SUPPORTED, atom::ATOM, &supported(&atoms))?;
    for on in [root, window] {
        connection.set32(on, atoms._NET_SUPPORTING_WM_CHECK, atom::WINDOW, &[window])?;
    }
    connection.set8(window, atoms._NET_WM_NAME, atoms.UTF8_STRING, b"Yuna")?;
    for list in [atoms._NET_CLIENT_LIST, atoms._NET_CLIENT_LIST_STACKING] {
        connection.set32(root, list, atom::WINDOW, &[])?;
    }
    connection.set32(root, atoms._NET_ACTIVE_WINDOW, atom::WINDOW, &[NONE])?;

    take_selection(connection, root, window, atoms.WM_S0, &atoms)?;
    // A reply after every request above: each was handled, and the selection is the manager's.
    let owner = connection.ask(&GetSelectionOwner {
        selection: atoms.WM_S0,
    })?;
    let owner = connection.answer(owner, |reply| reply.owner).await?;
    if owner != Some(window) {
        return Err(format!("WM_S0 belongs to window {owner:?}, not the manager's").into());
    }
    Ok(Charge {
        atoms,
        own: window,
        proxy,
        floor,
    })
}

/// Makes a window of the manager's own in `parent`, a square of `side`, which takes input and shows nothing;
/// not mapped.
pub(crate) async fn create_window(
    connection: &ManagerConnection,
    parent: Window,
    side: u16,
    value_list: CreateWindowValues,
) -> Result<Window, Failure> {
    let wid = connection.new_id().await?;
    connection.send(&CreateWindow {
        depth: 0,
        wid,
        parent,
        x: 0,
        y: 0,
        width: side,
        height: side,
        border_width: 0,
        class: WindowClass::INPUT_ONLY,
        visual: atom::NONE,
        value_list,
    })?;
    Ok(wid)
}

/// What the manager supports, for `_NET_SUPPORTED`: the hints it reads or sets and the messages
/// it takes.
fn supported(atoms: &Atoms) -> Vec<Atom> {
    vec![
        atoms._NET_SUPPORTING_WM_CHECK,
        atoms._NET_WM_NAME,
        atoms._NET_WM_PID,
        atoms._NET_WM_PING,
        atoms._NET_WM_SYNC_REQUEST,
        atoms._NET_WM_SYNC_REQUEST_COUNTER,
        atoms._NET_WM_STATE,
        atoms._NET_WM_STATE_FULLSCREEN,
        atoms._NET_WM_STATE_MAXIMIZED_HORZ,
        atoms._NET_WM_STATE_MAXIMIZED_VERT,
        atoms._NET_WM_STATE_HIDDEN,
        atoms._NET_ACTIVE_WINDOW,
        atoms._NET_CLIENT_LIST,
        atoms._NET_CLIENT_LIST_STACKING,
        atoms._NET_FRAME_EXTENTS,
        atoms._NET_WM_WINDOW_TYPE,
        atoms._NET_WM_WINDOW_TYPE_NORMAL,
        atoms._NET_WM_WINDOW_TYPE_DIALOG,
        atoms._NET_WM_WINDOW_TYPE_DOCK,
        atoms._NET_WM_WINDOW_TYPE_DESKTOP,
        atoms._GTK_FRAME_EXTENTS,
    ]
}

/// Makes `window` the owner of `selection` and tells the root's listeners, as ICCCM asks of a
/// manager (its section 2.8).
fn take_selection(
    connection: &ManagerConnection,
    root: Window,
    window: Window,
    selection: Atom,
    atoms: &Atoms,
) -> Result<(), Failure> {
    connection.send(&SetSelectionOwner {
        owner: window,
        selection,
        time: CURRENT_TIME,
    })?;
    let announcement = ClientMessage {
        format: 32,
        window: root,
        type_: atoms.MANAGER,
        data: ClientMessageData::from_data32([CURRENT_TIME, selection, window, 0, 0]),
    };
    connection.send_event(root, EventMask::STRUCTURE_NOTIFY, announcement.packet()?)
}

/// What the manager knows of a top-level window.
#[derive(Debug)]
struct Tracked {
    properties: Properties,
    /// Where it is, as its last `ConfigureNotify` said.
    geometry: X11Rect,
    override_redirect: bool,
    /// Whether it is mapped, as the last map or unmap notification said.
    mapped: bool,
    /// Whether the manager mapped it after it asked, as Yuna said or, past its client's limit, on
    /// its own: a managed window; in `_NET_CLIENT_LIST` unless past the limit.
    managed: bool,
    /// Whether a malformed property of it, or a title read as Latin-1 from `COMPOUND_TEXT`, was
    /// logged: once per window.
    logged: bool,
    /// The alarm that reports its sync counter's changes, made at its first sync request, and
    /// the counter it watches.
    alarm: Option<(Alarm, Counter)>,
    /// Whether its `_XWAYLAND_ALLOW_COMMITS` is 0: a sync request waits.
    commits_held: bool,
    /// Whether its `WM_STATE` is `IconicState`, as Yuna's last [`Command::State`] said: Yuna
    /// minimised it. Written only when it changes.
    iconic: bool,
    /// Whether it was made past its client's [`MAX_PROPERTIES_PER_CLIENT`]: its properties not
    /// read, nothing of it posted to Yuna, mapped by the manager when it asks, out of
    /// `_NET_CLIENT_LIST`, and kept below the [floor](Manager::floor), whatever its client asks.
    past_limit: bool,
}

/// The manager serving: its connection, what it follows, and where it posts.
struct Manager<'a> {
    connection: &'a ManagerConnection,
    atoms: Atoms,
    root: Window,
    /// The manager's own window, which owns its selections; never followed.
    own: Window,
    /// A window of the manager's own, never mapped, that marks a place in X11's stacking: every window
    /// Yuna stacks lies above it, and below it those that Yuna never shows, or has not placed yet.
    /// Never followed.
    floor: Window,
    /// The bits of a resource id that name the resource within its client: the rest name the
    /// client.
    resource_mask: u32,
    /// Whether Xwayland has XRes, which gives each client's process.
    xres: bool,
    /// Whether Xwayland has XSync, through which a window's sync counter is watched.
    sync: bool,
    /// The window each sync alarm watches.
    alarms: HashMap<Alarm, Window>,
    windows: HashMap<Window, Tracked>,
    /// How many windows each X11 client has whose properties are read, by the bits of a
    /// window's id that name its client: [`MAX_PROPERTIES_PER_CLIENT`] at most.
    with_properties: HashMap<u32, usize>,
    /// The managed windows mapped, in the order they were: `_NET_CLIENT_LIST`.
    clients: Vec<Window>,
    /// The same windows, bottom to top as Yuna stacked them: `_NET_CLIENT_LIST_STACKING`.
    stacking: Vec<Window>,
    /// The order Yuna last asked its windows to be stacked in, bottom to top, less those gone since.
    restacked: Vec<Window>,
    /// How many of `restacked`, from its bottom, X11 stacks so: the others are to be stacked, those that a
    /// window gone before X11 stacked it left out of place among them (`commands.rs`'s `restack`).
    in_place: usize,
    /// The last request that stacked `restacked`.
    restacked_by: Option<RequestNumber>,
    /// X11's stacking of the root's children, bottom to top, as its events say: the manager's
    /// own window, the drags' proxy, the floor and every window it follows.
    order: Vec<Window>,
    /// Whether `clients` or `stacking` changed since the root's lists were last set.
    lists_changed: bool,
    /// Its time, what Yuna owes it and what it posts.
    shared: &'a Shared,
    /// The seat's selections on X11's side.
    bridge: Bridge<'a>,
    /// The seat's drags on X11's side.
    xdnd: Xdnd<'a>,
    /// Whether it panics when Yuna asks it to close a window, for the test of a manager's panic
    /// ([`PANIC_ON_X11_CLOSE`]): a debug build's alone.
    #[cfg(debug_assertions)]
    panic_on_close: bool,
}

impl<'a> Manager<'a> {
    fn new(connection: &'a ManagerConnection, charge: Charge, shared: &'a Shared) -> Manager<'a> {
        let Charge {
            atoms,
            own,
            proxy,
            floor,
        } = charge;
        let root = connection.root;
        let xres = connection.has(&res::EXTENSION);
        if !xres {
            tracing::debug!("Xwayland has no XRes: X11 windows' processes come from _NET_WM_PID");
        }
        let sync = connection.has(&sync::EXTENSION);
        if !sync {
            tracing::info!("Xwayland has no XSync: X11 windows are resized without sync requests");
        }
        Manager {
            connection,
            atoms,
            root,
            own,
            floor,
            resource_mask: connection.resource_mask,
            xres,
            sync,
            alarms: HashMap::new(),
            windows: HashMap::new(),
            with_properties: HashMap::new(),
            clients: Vec::new(),
            stacking: Vec::new(),
            restacked: Vec::new(),
            in_place: 0,
            restacked_by: None,
            // All made before any client's window, in this order.
            order: vec![own, proxy, floor],
            lists_changed: false,
            shared,
            bridge: Bridge::new(connection, shared, atoms, root, own),
            xdnd: Xdnd::new(connection, shared, atoms, own, proxy),
            #[cfg(debug_assertions)]
            panic_on_close: false,
        }
    }

    /// Posts `event` to Yuna's loop.
    fn post(&self, event: ManagerEvent) {
        self.shared.post(event);
    }

    /// Whether Yuna is told of `window`: a window the manager follows, and not past its client's
    /// [`MAX_PROPERTIES_PER_CLIENT`].
    fn told(&self, window: Window) -> bool {
        self.windows
            .get(&window)
            .is_some_and(|tracked| !tracked.past_limit)
    }
}

/// X11's DPI at scale `scale`, rounded.
fn dpi(scale: f64) -> i32 {
    (BASE_DPI * scale).round() as i32
}

/// The root's `RESOURCE_MANAGER` at scale `scale`: `Xft.dpi`, which Xlib and Xft programs read
/// for their fonts and Qt for its scale.
fn resources(scale: f64) -> String {
    format!("Xft.dpi:\t{}\n", dpi(scale))
}

/// The XSETTINGS at scale `scale`: `Xft/DPI` in 1024ths of a DPI, as `RESOURCE_MANAGER` gives
/// it; a window scale of 1, since an X11 program draws in X11 pixels, which S already makes the
/// right size; and the DPI at scale 1, which GTK divides by its window scale when one is forced.
fn settings(scale: f64) -> [(&'static str, i32); 3] {
    [
        ("Xft/DPI", (BASE_DPI * scale * 1024.0).round() as i32),
        ("Gdk/WindowScalingFactor", 1),
        ("Gdk/UnscaledDPI", (BASE_DPI * 1024.0) as i32),
    ]
}

/// The XSETTINGS property holding integer `settings`, in the encoding of the XSETTINGS
/// specification, 0.5: little-endian, its byte order first; then the serial and the count; then
/// each setting's type (0, an integer), its name padded to four bytes, the serial it last changed
/// at, 0, and its value.
fn xsettings(serial: u32, settings: &[(&str, i32)]) -> Vec<u8> {
    const LITTLE_ENDIAN: u8 = 0;
    const INTEGER: u8 = 0;
    let mut blob = vec![LITTLE_ENDIAN, 0, 0, 0];
    blob.extend_from_slice(&serial.to_le_bytes());
    // A few settings, named by Yuna: far below either bound.
    let count = u32::try_from(settings.len()).unwrap_or(u32::MAX);
    blob.extend_from_slice(&count.to_le_bytes());
    for (name, value) in settings {
        blob.extend_from_slice(&[INTEGER, 0]);
        let length = u16::try_from(name.len()).unwrap_or(u16::MAX);
        blob.extend_from_slice(&length.to_le_bytes());
        blob.extend_from_slice(name.as_bytes());
        blob.resize(blob.len().next_multiple_of(4), 0);
        blob.extend_from_slice(&0_u32.to_le_bytes());
        blob.extend_from_slice(&value.to_le_bytes());
    }
    blob
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contained_panic_ends_its_work_alone() {
        assert_eq!(contained(|_| {}, || 1), Some(1));
        assert_eq!(
            contained(|_| {}, || -> u8 { panic!("a test's manager panics") }),
            None
        );
    }

    #[test]
    fn the_xsettings_blob_is_little_endian_with_each_name_padded() {
        let blob = xsettings(7, &[("Xft/DPI", 147_456), ("Gdk/WindowScalingFactor", 1)]);
        let mut expected = vec![0, 0, 0, 0, 7, 0, 0, 0, 2, 0, 0, 0];
        // "Xft/DPI": 7 bytes, padded with one.
        expected.extend_from_slice(&[0, 0, 7, 0]);
        expected.extend_from_slice(b"Xft/DPI\0");
        expected.extend_from_slice(&[0, 0, 0, 0]);
        expected.extend_from_slice(&147_456_i32.to_le_bytes());
        // "Gdk/WindowScalingFactor": 23 bytes, padded with one.
        expected.extend_from_slice(&[0, 0, 23, 0]);
        expected.extend_from_slice(b"Gdk/WindowScalingFactor\0");
        expected.extend_from_slice(&[0, 0, 0, 0]);
        expected.extend_from_slice(&[1, 0, 0, 0]);
        assert_eq!(blob, expected);
    }

    #[test]
    fn a_name_of_four_bytes_takes_no_padding() {
        let blob = xsettings(0, &[("Net/", -1)]);
        assert_eq!(&blob[12..16], &[0, 0, 4, 0]);
        assert_eq!(&blob[16..20], b"Net/");
        assert_eq!(&blob[20..24], &[0, 0, 0, 0]);
        assert_eq!(&blob[24..], &[0xFF, 0xFF, 0xFF, 0xFF]);
    }

    #[test]
    fn the_dpi_follows_the_scale() {
        assert_eq!(resources(1.5), "Xft.dpi:\t144\n");
        assert_eq!(resources(1.0), "Xft.dpi:\t96\n");
        // 96 × 1.75 = 168; 96 × 1.1 = 105.6, rounded.
        assert_eq!(resources(1.75), "Xft.dpi:\t168\n");
        assert_eq!(resources(1.1), "Xft.dpi:\t106\n");
        assert_eq!(
            settings(1.5),
            [
                ("Xft/DPI", 147_456),
                ("Gdk/WindowScalingFactor", 1),
                ("Gdk/UnscaledDPI", 98_304)
            ]
        );
        // 96 × 1.1 × 1024 = 108,134.4.
        assert_eq!(settings(1.1)[0], ("Xft/DPI", 108_134));
    }
}
