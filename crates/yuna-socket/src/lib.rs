//! Yuna's IPC socket: what programs ask a running Yuna, the reads of its outputs, workspaces and
//! windows and `yuna-ipc`'s commands, on a socket the user's alone, one per seat
//! ([ADR-0170](../../../docs/adr/0170-a-command-interface-for-programs-an-ipc-socket-and-yuna-msg.md),
//! [ADR-0180](../../../docs/adr/0180-the-ipcs-wire-json-lines-its-shapes-written-once-in-yuna-shared-with-mcp.md)
//! to [ADR-0184](../../../docs/adr/0184-the-ipcs-socket-one-per-seat-the-users-alone-its-bounds-mcps.md)).
//! `yuna msg` is its client, in the program (`yuna/src/main.rs`, `yuna/src/msg.rs`).
//!
//! - `shapes.rs`: the requests, replies and a subscription's messages, JSON lines, written once;
//!   MCP's results use them for windows, outputs, workspaces and events. Their contract is
//!   `tests/contracts/socket.json`.
//! - `configuration.rs`: what the `configuration` read answers, which Yuna's program tells.
//! - `lines.rs`: the framing MCP and the socket share: lines of [`MAX_LINE`] at most, and the
//!   replies' queue.
//! - `log.rs`: a seat's log of events, the one MCP's `events` and the socket's subscribers read
//!   ([ADR-0153](../../../docs/adr/0153-one-event-stream-marks-at-the-change-mcps-log-per-seat-the-bound.md),
//!   [ADR-0182](../../../docs/adr/0182-the-ipcs-events-the-seats-log-read-by-a-cursor-the-state-first.md)).
//! - `socket.rs`: a seat's socket and its connections, served between the loop's rounds through
//!   the `Compositor`'s interface, its subscribers among them. `yuna --headless` listens on
//!   `yuna-N`, beside its seat's `wayland-N`; a seat of `yuna mcp`'s on the path `seat create`
//!   gives.
//! - `server.rs`: what holds that socket, with its subscribers' log, on the owner's seat. On an
//!   agent's, the seat's server does (`yuna_mcp`), and runs its tools for the socket's `call`.

mod configuration;
pub mod lines;
mod log;
mod server;
mod shapes;
mod socket;

pub use configuration::{Configuration, ConfigurationMessage, ConfigurationSource};
pub use lines::MAX_LINE;
pub use log::{EventLog, Kind, LoggedEvent, MAX_EVENTS, Reading, outputs_described_for};
pub use server::Server;
pub use shapes::{
    Asked, CallRefusal, ErrorReason, KINDS, MAX_WINDOWS_PER_PAGE, PROTOCOL, Read, ToolCall,
    Unreadable, WindowsAsk, call_refused_reply, command_kind, error_reply, ok_reply, read_request,
    refusal_json, refused_reply,
};
pub use shapes::{
    output_answer_json, output_json, output_settings, outputs_json, protocol_error_json,
    window_json, workspaces_json,
};
#[cfg(debug_assertions)]
pub use socket::PROTOCOL_VARIABLE;
pub use socket::{CallAsked, Socket};
pub use socket::{MAX_CONNECTIONS, accepts_peer, socket_name_beside};
