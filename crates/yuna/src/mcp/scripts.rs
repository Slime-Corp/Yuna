//! The scripts of an agent's seat: programs that call the seat's tools through its IPC socket
//! (`crate::ipc`), by the request `call`, with the names, the arguments and the results MCP gives.
//!
//! The socket reaches its own seat alone, so a call may leave `seat` out. The seat itself is not a
//! script's to make or to close: it lives as long as what made it, MCP's agent or `yuna --headless
//! --agent-seat`. A script's call shares the seat with the agent's: its order, its bounds
//! (`mod.rs`), the pointer and the keyboard.

use std::ffi::OsStr;
use std::os::fd::OwnedFd;
use std::path::Path;

use serde_json::json;

use super::asker::Asker;
use super::tools::ToolResult;
use super::{Server, UnknownTool};
use crate::Error;
use crate::compositor::Compositor;
use crate::ipc::{CallAsked, CallRefusal, Socket, call_refused_reply};

impl Server {
    /// A server without MCP's client, for `yuna --headless --agent-seat`: `compositor` serves an
    /// agent's seat, live already, on the Wayland socket of name `wayland_socket` in
    /// `runtime_dir`; scripts ask it on `yuna-N` beside `wayland-N`. `children` is
    /// [`Server::new`]'s.
    pub fn for_scripts(
        compositor: Compositor,
        children: OwnedFd,
        runtime_dir: &Path,
        wayland_socket: &OsStr,
    ) -> Result<Server, Error> {
        let mut server = Server::with_client(compositor, None, Some(children))?;
        let scripts =
            Socket::listen_beside(&server.compositor, server.seat, runtime_dir, wayland_socket)?;
        server.wayland_socket = Some(runtime_dir.join(wayland_socket));
        server.serve_scripts_on(scripts);
        Ok(server)
    }

    /// The path of the seat's IPC socket, while it listens.
    pub fn yuna_socket(&self) -> Option<&Path> {
        self.scripts.as_ref().map(Socket::path)
    }

    /// Serves scripts on `socket`, the seat's.
    pub(super) fn serve_scripts_on(&mut self, mut socket: Socket) {
        socket.run_calls();
        self.scripts = Some(socket);
    }

    /// Serves what the scripts sent, then runs their calls in the order they came, unless a
    /// `release` waits, which their input would overtake. A script that left has its call dropped.
    pub(super) fn serve_scripts(&mut self) {
        let Some(scripts) = &mut self.scripts else {
            return;
        };
        let round = scripts.serve(&mut self.compositor);
        // First, as one that left may have asked a call in this same round.
        self.script_calls.extend(round.calls);
        for connection in round.left {
            self.script_calls
                .retain(|waiting| waiting.connection != connection);
            self.cancel(&Asker::Script(connection));
        }
        while self.held_release.is_none()
            && let Some(asked) = self.script_calls.pop_front()
        {
            self.call_for_script(asked);
        }
    }

    /// Whether a call or a line read already waits for the next round alone, with nothing to wake
    /// the loop for it.
    pub(super) fn has_calls_due(&self) -> bool {
        let lines = self
            .client
            .as_ref()
            .is_some_and(|client| client.has_lines());
        (lines && self.may_answer())
            || (!self.script_calls.is_empty() && self.held_release.is_none())
            || self.scripts.as_ref().is_some_and(Socket::has_due)
    }

    fn call_for_script(&mut self, asked: CallAsked) {
        let CallAsked { connection, call } = asked;
        let mut arguments = call.arguments;
        if call.tool == "seat" {
            let action = arguments.get("action").and_then(|action| action.as_str());
            if let Some(action @ ("create" | "close")) = action {
                let reason = format!(
                    "a script cannot {action} a seat: this one lives as long as the MCP session \
                     or the yuna --headless that made it"
                );
                self.answer_script(connection, ToolResult::failed(reason));
                return;
            }
        } else {
            arguments
                .entry("seat")
                .or_insert_with(|| json!(self.seat.0));
        }
        let asker = Asker::Script(connection);
        match self.call_tool(&asker, &call.tool, arguments) {
            Ok(Some(result)) => self.answer_script(connection, result),
            // It waits, and is answered later.
            Ok(None) => {}
            Err(UnknownTool) => {
                let refused = call_refused_reply(&CallRefusal::UnknownTool(call.tool));
                self.send_to_script(connection, &refused.to_string());
            }
        }
    }

    /// Answers the call of the script on `connection` with `result`, if it is still there.
    pub(super) fn answer_script(&mut self, connection: u64, result: ToolResult) {
        self.send_to_script(connection, &result.into_script_line());
    }

    /// Answers the call of the script on `connection` with `line`, if it is still there.
    pub(super) fn send_to_script(&mut self, connection: u64, line: &str) {
        if let Some(scripts) = &mut self.scripts {
            scripts.answer(connection, line);
        }
    }

    /// Sends the scripts that subscribe what is due, the round's events logged.
    pub(super) fn feed_subscribers(&mut self) {
        if let Some(scripts) = &mut self.scripts
            && scripts.has_subscribers()
        {
            scripts.feed_subscribers(&mut self.compositor, &self.event_log);
        }
    }
}
