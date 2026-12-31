//! Yuna's compositor, whole, behind one interface: [`Compositor`]. The program, the command socket
//! (`yuna-socket`), the agents' server (`yuna-mcp`), WLCS and the tests call its methods alone, and it
//! calls none of them ([the core's rules](../../../docs/rules/core.md)). It runs headless today
//! ([ADR-0002](../../../docs/adr/0002-the-headless-mode-first.md),
//! [ADR-0123](../../../docs/adr/0123-the-headless-backend-virtual-outputs-llvmpipe-and-dmabufs.md)).
//!
//! A [`Compositor`] holds Smithay's protocol state, the layout model ([`yuna_layout`]), the
//! motion that turns the layout's jumps into frames ([`yuna_motion`]), virtual outputs drawn
//! offscreen by one Vulkan renderer, and a [clock](yuna_clock::Clock) that owns the frame loop's deadlines. Frames
//! follow damage: a commit of a shown surface, or a change of the layout, arms its output's next
//! refresh, drawn ahead of its boundary; while a motion runs, each frame arms the next; at rest
//! nothing is armed
//! ([ADR-0118](../../../docs/adr/0118-frames-presentation-times-and-the-clock.md)).
//!
//! **Threads.** Everything the compositor holds runs on one thread, the *state thread*: the thread
//! that made it, which runs its event loop, and with it the server around it: MCP's in `yuna mcp`, the
//! command socket's in `yuna --headless`. It never waits on a client, a program's pipe or an X server:
//! each source only notes what came, and the loop reads it when it is ready. The X11
//! window manager of each running Xwayland (`xwayland/manager/`) moves there too, in turns, and gives its turn
//! back wherever it would wait on X11. Beside it run, in `yuna mcp`, the
//! threads that encode captures (`yuna-capture`, `yuna-mcp/src/captures.rs`). `yuna mcp`'s front
//! (`yuna-mcp/src/front/`) holds no compositor: it runs on its process's first thread, and sweeps old
//! folders on another (`yuna-sweep`). A panic of the state thread is fatal; one of an X11 manager or of
//! another thread ends that work alone (`yuna/src/fatal.rs`). Every thread starts through one spawner, and
//! the table of tasks in `tasks.rs` gives each its owner, its inbox, its stop and its failure.
//!
//! **Failures and limits.** What a caller asks and cannot have is an [`Error`], which changes nothing.
//! A client's fault ends that client alone. What clients, programs and callers may hold is bounded by
//! the `MAX_*` constants below, each saying what happens past it.
//!
//! Each module has one job; `docs/ARCHITECTURE.md` lists them (*Modules*) and gives the flows
//! across them.

mod activation;
mod canary;
mod clock;
pub mod colour;
mod command;
mod compositor;
mod congestion;
mod dialog;
mod dmabuf;
mod drawing;
mod events;
mod explicit_sync;
mod frame_record;
mod input;
mod keymap_file;
mod layer_shell;
mod locking;
mod locks;
mod output;
mod output_objects;
mod popups;
mod presentation;
pub mod rest;
mod scale;
mod screencopy;
mod seat_events;
mod seat_protocol;
mod seats;
mod security_context;
mod selection;
mod session_lock;
mod shell;
mod showing;
mod sources;
mod state;
pub mod tasks;
mod text_input;
mod viewporter;
mod virtual_input;
mod waits;
mod wlr_screencopy;
mod xwayland;

use std::ffi::OsString;
use std::fmt;

use tracing::Level;

pub use activation::{MAX_KEPT_TOKENS_OF_CLIENTS_GONE, TOKEN_LIFETIME};
#[doc(hidden)]
pub use clock::Deadline;
pub use command::{
    MAX_OUTPUT_PIXELS, MAX_OUTPUT_SIDE, MAX_WORKSPACE_NAME, agent_output_fits, new_output_mode,
};
pub use compositor::{
    CLIENT_BUFFER_BYTES, ClientArrival, ClientProcess, Compositor, Config, Counters, Identity,
    OutputDescription, PageAsk, SOCKET_PAUSE, WindowDescription, WindowFrame, WindowPage,
};
#[doc(hidden)]
pub use compositor::{ClientKey, Waker};
#[doc(hidden)]
pub use drawing::capture::axis_taps;
pub use drawing::capture::{
    CaptureMapping, CaptureSize, CaptureTarget, CaptureTicket, CapturedFrame, LogicalRegion,
    WatchedFrame,
};
pub use drawing::changes::{MAX_REGIONS, Watch};
pub use drawing::flights::HeldFrames;
pub use drawing::frames::HIDDEN_FRAME_INTERVAL;
#[doc(hidden)]
pub use drawing::recovery::Reopened;
pub use drawing::render::Device;
pub use explicit_sync::TimelineDevice;
pub use frame_record::{
    CommitRecord, FrameOutcome, FramePage, FrameRecord, InputDevice, InputKind, InputRecord,
    KEPT_COMMITS, KEPT_FRAMES, KEPT_INPUTS, PageLimits,
};
pub use input::{
    BUTTON_BACK, BUTTON_FORWARD, BUTTON_LEFT, BUTTON_MIDDLE, BUTTON_RIGHT, MAX_HELD_BUTTONS,
    MAX_HELD_KEYS, MAX_SCROLL_STEPS, MAX_TYPED, PointerDescription,
};
pub use layer_shell::{MAX_LAYER_SURFACES, MAX_LAYER_SURFACES_PER_CLIENT};
pub use locking::LOCKED;
pub use output::{InvalidOutput, MAX_OUTPUTS, OutputMode, RETIRED_GLOBAL_LIFETIME};
pub use popups::{MAX_POPUP_DEPTH, MAX_POPUPS_PER_WINDOW};
pub use screencopy::{MAX_CAPTURE_SESSIONS, MAX_CAPTURE_SESSIONS_PER_CLIENT};
pub use seats::{MAX_CLIENTS_PER_SEAT, ServedSeat};
pub use security_context::MAX_SANDBOXES_PER_SEAT;
pub use selection::{
    AGENT_MIME_TYPES, CLIPBOARD_TIMEOUT, MAX_CLIPBOARD_WRITES, MAX_CLIPBOARD_WRITES_PER_CLIENT,
    SelectionRead,
};
pub use shell::{MAX_WINDOWS, MAX_WINDOWS_PER_CLIENT};
pub use sources::Sources;
pub use state::{AGENT_SEAT, OWNER_SEAT};
pub use text_input::MAX_TEXT_BYTES;
pub use virtual_input::MAX_VIRTUAL_DEVICES_PER_CLIENT;
pub use xwayland::{
    DISPLAY_BOUND, DrawnX11Menu, FAILURE_MEMORY, FIRST_PAUSE, HeldPress, IDLE_SECONDS,
    LONGEST_PAUSE, MANAGER_GRACE, MANAGER_SLICE, MAX_DISPLAYS, MAX_MENUS_PER_CLIENT,
    MAX_MENUS_PER_XWAYLAND, MAX_PROPERTIES_PER_CLIENT, MAX_X11_MIME_ATOMS, MAX_X11_TRANSFER_BYTES,
    MAX_X11_TRANSFERS, START_TIMEOUT, Selection, TransferEnd, X11_PING_TIMEOUT, X11_SYNC_TIMEOUT,
    X11_TRANSFER_TIMEOUT, X11Display, XwaylandConfig, remove_displays_after_panic,
};
pub use xwayland::{MANAGER_STALL, STALL_RECHECK};
#[cfg(debug_assertions)]
pub use xwayland::{PANIC_ON_X11_CLOSE, X11_OWED_BOUND};
pub use yuna_input::{AGENT_KEYBOARD_LAYOUT, KeyboardLayout, MAX_LAYOUT_NAME};
#[doc(hidden)]
pub use yuna_render::Fault;

/// Why the compositor could not start, or refused a request.
#[derive(Debug)]
pub enum Error {
    /// An output's mode was refused; the reason says why.
    InvalidOutput(InvalidOutput),
    /// The renderer could not start, allocate or draw.
    Renderer(String),
    /// The layout model refused its setup.
    Layout(String),
    /// The keyboard's keymap could not be compiled.
    Keyboard(String),
    /// The Wayland socket could not be created, most often because `XDG_RUNTIME_DIR` is unset.
    Socket(String),
    /// The IPC socket could not be created beside the Wayland socket (`yuna-socket/src/socket.rs`).
    IpcSocket(String),
    /// The event loop or the display failed.
    EventLoop(String),
    /// Only the manual clock can be advanced.
    NotManual,
    /// A request named something that does not exist, or asked something impossible.
    Refused(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidOutput(reason) => write!(f, "invalid output: {reason}"),
            Error::Renderer(reason) => write!(f, "renderer: {reason}"),
            Error::Layout(reason) => write!(f, "layout: {reason}"),
            Error::Keyboard(reason) => write!(f, "keyboard: {reason}"),
            Error::Socket(reason) => write!(f, "Wayland socket: {reason}"),
            Error::IpcSocket(reason) => write!(f, "IPC socket: {reason}"),
            Error::EventLoop(reason) => write!(f, "event loop: {reason}"),
            Error::NotManual => f.write_str("only the manual clock can be advanced"),
            Error::Refused(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for Error {}

impl From<yuna_input::LayoutRefusal> for Error {
    fn from(refusal: yuna_input::LayoutRefusal) -> Error {
        Error::Refused(refusal.0)
    }
}

/// Logs to standard error at the level `YUNA_LOG` names, `default` without it: the one reader of
/// that variable, which the `yuna` program calls with `info`, and WLCS's integration module
/// (`crates/yuna-wlcs`) with `warn`. A value that names no level is reported and `default` taken:
/// a setting never stops Yuna (ADR-0008). Once a logger is set, a call changes nothing.
#[doc(hidden)]
pub fn start_logging(default: Level) {
    let (level, unknown) = log_level(std::env::var_os("YUNA_LOG"), default);
    let _ = tracing_subscriber::fmt()
        .with_max_level(level)
        .with_writer(std::io::stderr)
        .try_init();
    if let Some(value) = unknown {
        tracing::warn!(
            ?value,
            "YUNA_LOG names no level (error, warn, info, debug, trace); logging at {}",
            default.as_str().to_ascii_lowercase()
        );
    }
}

/// The level `value`, `YUNA_LOG`'s, names, in any case: `default` when it is unset, and
/// `default` with the value given back when it names none.
fn log_level(value: Option<OsString>, default: Level) -> (Level, Option<OsString>) {
    let Some(value) = value else {
        return (default, None);
    };
    match value.to_str().map(str::to_ascii_lowercase).as_deref() {
        Some("error") => (Level::ERROR, None),
        Some("warn") => (Level::WARN, None),
        Some("info") => (Level::INFO, None),
        Some("debug") => (Level::DEBUG, None),
        Some("trace") => (Level::TRACE, None),
        _ => (default, Some(value)),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStringExt;

    use super::*;

    #[test]
    fn yuna_log_names_a_level_in_any_case_or_the_default_is_taken() {
        assert_eq!(log_level(None, Level::INFO), (Level::INFO, None));
        assert_eq!(log_level(None, Level::WARN), (Level::WARN, None));
        assert_eq!(
            log_level(Some("Debug".into()), Level::INFO),
            (Level::DEBUG, None)
        );
        assert_eq!(
            log_level(Some("error".into()), Level::WARN),
            (Level::ERROR, None)
        );
        let unknown = OsString::from("verbose");
        assert_eq!(
            log_level(Some(unknown.clone()), Level::WARN),
            (Level::WARN, Some(unknown))
        );
        let not_utf8 = OsString::from_vec(vec![0xff, b'i']);
        assert_eq!(
            log_level(Some(not_utf8.clone()), Level::INFO),
            (Level::INFO, Some(not_utf8))
        );
    }
}
