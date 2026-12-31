//! The `seat` tool: the agent's seat made live, listed and closed
//! ([ADR-0095](../../../docs/adr/0095-an-agents-seat-through-mcp-its-tools-input-keyboard-layouts-and-closing.md),
//! [ADR-0117](../../../docs/adr/0117-an-agents-seat-through-mcp-tools-input-keyboard-text-and-closing.md),
//! [ADR-0174](../../../docs/adr/0174-agents-programs-in-a-namespace-per-seat-its-init-yuna-init.md)).
//!
//! `seat close` releases what the seat holds, removes its socket, ends its clients, its outputs
//! and its place in the layout at once, then ends its processes: every process of the seat's
//! init, its programs' trees and what they left, gets SIGTERM and SIGCONT through the init, and
//! each of the seat's two `dbus-daemon`s, its accessibility bus's and its session bus's, through
//! its pidfd; once they have ended, or [`END_GRACE`] later, the init is killed, which in namespace mode
//! ends the whole namespace, and the daemons get SIGKILL. It is answered once they are gone, [`KILL_WAIT`]
//! after SIGKILL at most, with the processes it found, as Yuna sees them, ended or left running.
//! Nothing here waits: each stage is taken in the round that finds the last one done.
//!
//! Apart because a closing outlives its call: its stages run in later rounds, on timers of their
//! own, and Yuna's stop answers those still running (`mod.rs`). Its neighbours: `mod.rs` checks
//! the seat every other tool names; `outputs.rs` reads the mode of a new seat's output;
//! `waits.rs` fails the calls waiting on a seat that closes.

use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::time::Duration;

use rustix::process::{Pid, Signal};
use serde_json::{Map, Value, json};
use yuna_loop::{Rearm, SourceKey};
use yuna_process::{Process, has_exited};
use yuna_types::SeatId;

use super::Server;
use super::asker::Asker;
use super::programs::{END_GRACE, KILL_WAIT, LOOK_AGAIN};
use super::tools::{self, SeatCall, ToolResult};
use yuna_core::OutputMode;
use yuna_core::rest::{Source, Wake};
use yuna_socket::Socket;

/// How far the server's one seat is. Its compositor serves it from its start; its agent makes it
/// and closes it, once each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SeatStage {
    /// `seat create` has not come: it has no output, and no socket.
    NotMade,
    Live,
    /// Closed, or never whole, its `seat create` having failed.
    Closed,
}

/// A `seat close` waiting for the seat's processes to end.
#[derive(Debug)]
pub(super) struct SeatClosing {
    key: u64,
    /// The reply it owes, unless cancelled: then the seat still closes, unanswered.
    pub(super) reply: Option<ClosingReply>,
    seat: SeatId,
    /// The seat's processes found as it closed, its init's and its guardians apart, in the order
    /// they were found: what its result names.
    found: Vec<Process>,
    /// The seat's buses' daemons, outside its init: each one's pid, and a pidfd that names it.
    daemons: Vec<(Pid, OwnedFd)>,
    /// Whether the seat's init was asked to send SIGTERM: not yet when the machine had no memory
    /// for the request, which each look then makes again.
    terminated: bool,
    /// Whether SIGKILL was sent: the last stage.
    killed: bool,
    /// The timer of its stage, once armed.
    pub(super) timer: Option<SourceKey>,
    /// The timer that looks again for what is left under no program, or for the memory to send
    /// SIGTERM, once armed.
    look: Option<SourceKey>,
}

/// The reply a seat's closing owes.
#[derive(Debug)]
pub(super) struct ClosingReply {
    /// The request.
    pub(super) asker: Asker,
    /// The bytes reserved for its answer's line ([`tools::closing_reservation`]): never refused,
    /// it counts in what Yuna holds for its client while the closing waits.
    reserved: usize,
}

impl SeatClosing {
    /// The bytes reserved for its answer, while it owes one.
    pub(super) fn reserved(&self) -> Option<usize> {
        self.reply.as_ref().map(|reply| reply.reserved)
    }

    /// Whether every one of its daemons has ended, or it had none.
    fn daemons_ended(&self) -> bool {
        self.daemons
            .iter()
            .all(|(_, pidfd)| has_exited(pidfd.as_fd()).unwrap_or(true))
    }
}

/// Sends `signal` to the process `pidfd` names, never another that took its pid; after SIGTERM,
/// SIGCONT too, so that a stopped process acts on it at once.
fn send_through_pidfd(pidfd: &OwnedFd, signal: Signal) {
    if rustix::process::pidfd_send_signal(pidfd, signal).is_ok() && signal == Signal::TERM {
        let _ = rustix::process::pidfd_send_signal(pidfd, Signal::CONT);
    }
}

impl Server {
    /// The server's seat, while it is live.
    pub(super) fn live_seat(&self) -> Option<SeatId> {
        (self.seat_stage == SeatStage::Live).then_some(self.seat)
    }

    /// `seat`: the result now, or none when a closing waits for the seat's processes.
    pub(super) fn seat(
        &mut self,
        asker: &Asker,
        arguments: Map<String, Value>,
    ) -> Option<ToolResult> {
        let call = match tools::arguments(arguments) {
            Ok(call) => call,
            Err(reason) => return Some(ToolResult::failed(reason)),
        };
        Some(match call {
            SeatCall::Create {
                width,
                height,
                rate,
                scale,
                vrr_min,
                hdr,
                floating,
                touch,
            } => match self.mode_of(width, height, rate, scale, vrr_min, hdr) {
                Ok(mode) => match self.check_output_size(&mode) {
                    Ok(()) => self.create_seat(mode, floating, touch),
                    Err(failed) => failed,
                },
                Err(failed) => failed,
            },
            SeatCall::List {} => {
                let seats: Vec<Value> = self
                    .live_seat()
                    .into_iter()
                    .map(|seat| self.seat_json(seat))
                    .collect();
                ToolResult::done(json!({ "seats": seats }))
            }
            SeatCall::Close { seat } => match self.agent_seat(seat) {
                Ok(seat) => return self.close_seat(asker, seat),
                Err(failed) => failed,
            },
        })
    }

    /// Makes the seat, whose windows open floating if `floating`, with a touchscreen if `touch`: its output and, with programs,
    /// its socket. Refused once it was made. The seat is closed when a step fails, nothing left
    /// of it.
    fn create_seat(&mut self, mode: OutputMode, floating: bool, touch: bool) -> ToolResult {
        let seat = self.seat;
        if self.seat_stage != SeatStage::NotMade {
            return ToolResult::failed(format!(
                "this Yuna serves one seat, {}, made once: another seat is another Yuna's",
                seat.0
            ));
        }
        let made = self
            .compositor
            .add_output(mode)
            .and_then(|_| {
                // Before its socket: no window opens before the seat knows how, and no program before it
                // knows what the seat has.
                self.compositor.set_seat_has_touch(touch)?;
                self.compositor
                    .set_seat_opens_floating(floating)
                    .map_err(|refused| yuna_core::Error::Refused(refused.to_string()))
            })
            .and_then(|()| match &self.programs {
                Some((programs, _)) => {
                    let path = programs.socket_path(seat);
                    self.compositor.listen_for_seat(path.clone())?;
                    let scripts =
                        Socket::listen_at(&self.compositor, seat, programs.yuna_socket_path(seat))?;
                    Ok(Some((path, scripts)))
                }
                None => Ok(None),
            });
        match made {
            Ok(sockets) => {
                self.seat_stage = SeatStage::Live;
                if let Some((wayland, scripts)) = sockets {
                    self.wayland_socket = Some(wayland);
                    self.serve_scripts_on(scripts);
                }
                ToolResult::done(self.seat_json(seat))
            }
            Err(error) => {
                self.seat_stage = SeatStage::Closed;
                if let Err(undo) = self.compositor.close_seat() {
                    tracing::error!(%undo, seat = seat.0, "a seat half made is left");
                }
                ToolResult::failed(error.to_string())
            }
        }
    }

    /// A seat, as the tools give it: its handle, the pid of its Yuna, which measures read, its
    /// outputs, its Wayland socket, its IPC socket, which scripts ask, its windows' and running programs' counts, and how its programs are
    /// contained once its first program has started its init, null before
    /// ([ADR-0174](../../../docs/adr/0174-agents-programs-in-a-namespace-per-seat-its-init-yuna-init.md)).
    fn seat_json(&self, seat: SeatId) -> Value {
        let outputs: Vec<Value> = self
            .compositor
            .output_descriptions()
            .iter()
            .filter(|output| output.seat == seat)
            .map(tools::output_json)
            .collect();
        let windows = self
            .compositor
            .windows()
            .iter()
            .filter(|window| window.seat == seat)
            .count();
        let (running, containment) = match &self.programs {
            Some((programs, _)) => (
                programs
                    .list(seat)
                    .iter()
                    .filter(|program| program.end.is_none())
                    .count(),
                programs.seat_containment(seat),
            ),
            None => (0, None),
        };
        json!({
            "seat": seat.0,
            "pid": std::process::id(),
            "outputs": outputs,
            "socket": self.wayland_socket,
            "yuna_socket": self.scripts.as_ref().map(Socket::path),
            "windows": windows,
            "programs_running": running,
            "containment": containment.map(tools::containment_name),
        })
    }

    /// Closes `seat`: what the compositor holds of it at once, then its processes, SIGTERM
    /// first, through its init. Answered now when none is left, else once they end
    /// (`answer_closings_done`).
    fn close_seat(&mut self, asker: &Asker, seat: SeatId) -> Option<ToolResult> {
        let daemons = self.accessibility.daemons(seat);
        if let Err(error) = self.compositor.close_seat() {
            return Some(ToolResult::failed(error.to_string()));
        }
        self.seat_stage = SeatStage::Closed;
        self.fail_waits_of(seat);
        // Its scripts are told, then their connections close with the seat.
        self.scripts = None;
        self.script_calls.clear();
        let handle = self.compositor.sources();
        let mut found = Vec::new();
        if let Some((programs, _)) = &mut self.programs {
            programs.unpace_seat(&handle, seat);
            found = programs.seat_processes(seat);
        }
        tracing::info!(
            seat = seat.0,
            processes = found.len() + daemons.len(),
            "ending a seat's processes"
        );
        let terminated = match &mut self.programs {
            Some((programs, _)) => programs.terminate_seat(&handle, seat),
            None => true,
        };
        for (_, pidfd) in &daemons {
            send_through_pidfd(pidfd, Signal::TERM);
        }
        // Never refused: the seat is gone already, and its processes are being ended.
        let mut closing = SeatClosing {
            key: self.next_wait,
            reply: Some(ClosingReply {
                asker: asker.clone(),
                reserved: tools::closing_reservation(asker.id()),
            }),
            seat,
            found,
            daemons,
            terminated,
            killed: false,
            timer: None,
            look: None,
        };
        if self.closing_done(&closing) {
            return Some(self.closing_answer(closing));
        }
        let key = closing.key;
        match self.arm_closing_stage(key, seat, END_GRACE) {
            Ok(timer) => closing.timer = Some(timer),
            Err(error) => {
                // Without a timer, nothing would send SIGKILL: the seat ends now.
                tracing::warn!(%error, "a seat's processes are killed at once");
                for (_, pidfd) in &closing.daemons {
                    send_through_pidfd(pidfd, Signal::KILL);
                }
                return Some(self.closing_answer(closing));
            }
        }
        self.next_wait += 1;
        self.closings.push(closing);
        // Now: no event may come to end another round.
        self.carry_on_closing(self.closings.len() - 1);
        None
    }

    /// Arms the timer that ends `seat`'s closing's stage `after` from now.
    fn arm_closing_stage(
        &self,
        key: u64,
        seat: SeatId,
        after: Duration,
    ) -> Result<SourceKey, io::Error> {
        let events = self.events.clone();
        self.compositor.sources().timer(
            Wake::of_seat(Source::SeatClosing, seat),
            after,
            move || {
                events.borrow_mut().closings_due.push(key);
                Rearm::Never
            },
        )
    }

    /// A closing's stage is up: after SIGTERM, what is left is killed; after SIGKILL, the closing is
    /// answered with what is left.
    pub(super) fn closing_stage_up(&mut self, key: u64) {
        let Some(index) = self.closings.iter().position(|closing| closing.key == key) else {
            return;
        };
        // The timer that came has dropped itself.
        self.closings[index].timer = None;
        if self.closings[index].killed {
            let closing = self.closings.remove(index);
            self.answer_closing(closing);
        } else {
            self.kill_closing(index);
        }
    }

    /// The last stage of closing `index`: the seat's init is killed, every process of the seat with it,
    /// those started meanwhile included, and the daemons get SIGKILL. Their ends are told, or its new
    /// timer comes.
    fn kill_closing(&mut self, index: usize) {
        let handle = self.compositor.sources();
        let closing = &mut self.closings[index];
        if let Some((programs, _)) = &mut self.programs {
            // Those started since the closing began are named too.
            for process in programs.seat_processes(closing.seat) {
                let named =
                    |known: &Process| known.pid == process.pid && known.started == process.started;
                if !closing.found.iter().any(named) {
                    closing.found.push(process);
                }
            }
            programs.end_seat(&handle, closing.seat);
        }
        for (_, pidfd) in &closing.daemons {
            send_through_pidfd(pidfd, Signal::KILL);
        }
        closing.killed = true;
        for timer in [closing.timer.take(), closing.look.take()]
            .into_iter()
            .flatten()
        {
            handle.remove(timer);
        }
        let (key, seat) = (closing.key, closing.seat);
        match self.arm_closing_stage(key, seat, KILL_WAIT) {
            Ok(timer) => self.closings[index].timer = Some(timer),
            // Without a timer, it might never be answered.
            Err(_) => {
                let closing = self.closings.remove(index);
                self.answer_closing(closing);
            }
        }
    }

    /// Whether every process `closing` waits for has ended: its daemons, and its seat's init, with
    /// which every process of the seat has.
    fn closing_done(&self, closing: &SeatClosing) -> bool {
        closing.daemons_ended()
            && !self
                .programs
                .as_ref()
                .is_some_and(|(programs, _)| programs.has_init(closing.seat))
    }

    /// Does what closing `index`, not done, can do now: kills the init once nothing else of the seat
    /// runs, its programs' trees, as the init told, and the processes left under no program, read in
    /// `/proc` only once the others have ended, since this runs at each round's end while the seat
    /// closes.
    fn carry_on_closing(&mut self, index: usize) {
        let closing = &self.closings[index];
        if closing.killed {
            return;
        }
        let runs = !closing.daemons_ended()
            || self
                .programs
                .as_ref()
                .is_some_and(|(programs, _)| programs.seat_runs(closing.seat));
        if runs {
            self.look_again_for_what_is_left(index);
        } else {
            self.kill_closing(index);
        }
    }

    /// Has Yuna wake every [`LOOK_AGAIN`] while closing `index` waits only for processes under no
    /// program: nothing tells of their end. One is a guardian that said its tree ended and has
    /// not quite ended itself; unseen, its end would leave the closing to its stage's limit. So
    /// too while SIGTERM is still to send, which each round's end tries again once this timer runs.
    fn look_again_for_what_is_left(&mut self, index: usize) {
        let handle = self.compositor.sources();
        let closing = &mut self.closings[index];
        if closing.look.is_some()
            && !closing.terminated
            && let Some((programs, _)) = &mut self.programs
        {
            closing.terminated = programs.terminate_seat(&handle, closing.seat);
        }
        let closing = &self.closings[index];
        let to_terminate = !closing.terminated;
        let told = !closing.daemons_ended()
            || self
                .programs
                .as_ref()
                .is_some_and(|(programs, _)| programs.trees_running_in(closing.seat) > 0);
        if closing.look.is_some() || (told && !to_terminate) {
            return;
        }
        let armed = self.compositor.sources().timer(
            Wake::of_seat(Source::SeatClosing, closing.seat),
            LOOK_AGAIN,
            || Rearm::After(LOOK_AGAIN),
        );
        match armed {
            Ok(look) => self.closings[index].look = Some(look),
            // Its stage's timer still ends it.
            Err(error) => tracing::warn!(%error, "a closing waits for its stage's limit"),
        }
    }

    /// Answers each closing whose processes have all ended, and carries on the others.
    pub(super) fn answer_closings_done(&mut self) {
        let keys: Vec<u64> = self.closings.iter().map(|closing| closing.key).collect();
        for key in keys {
            let Some(index) = self.closings.iter().position(|closing| closing.key == key) else {
                continue;
            };
            if !self.closing_done(&self.closings[index]) {
                self.carry_on_closing(index);
                continue;
            }
            let closing = self.closings.remove(index);
            if let Some(timer) = closing.timer {
                self.compositor.sources().remove(timer);
            }
            self.answer_closing(closing);
        }
    }

    /// Answers `closing`, unless it was cancelled: its seat's init, if it has not ended by then, is
    /// ended by force.
    pub(super) fn answer_closing(&mut self, mut closing: SeatClosing) {
        let reply = closing.reply.take();
        let result = self.closing_answer(closing);
        if let Some(reply) = reply {
            self.answer_waited(reply.asker, reply.reserved, result);
        }
    }

    /// Ends `closing`'s seat's init by force, if it has not ended, and gives the closed seat's result.
    fn closing_answer(&mut self, closing: SeatClosing) -> ToolResult {
        if let Some(look) = closing.look {
            self.compositor.sources().remove(look);
        }
        if let Some((programs, _)) = &mut self.programs {
            programs.force_seat_end(&self.compositor.sources(), closing.seat);
        }
        self.seat_closed(closing.seat, &closing.found, &closing.daemons)
    }

    /// A closed seat's result: the pids of the processes `found` and of its `daemons`, as Yuna
    /// sees them, ended or left running, [`MAX_CLOSING_PIDS`](tools::MAX_CLOSING_PIDS) of each
    /// at most, with their counts; its programs are forgotten, their logs deleted, and its home
    /// removed.
    fn seat_closed(
        &mut self,
        seat: SeatId,
        found: &[Process],
        daemons: &[(Pid, OwnedFd)],
    ) -> ToolResult {
        self.resolve_arrivals();
        if let Some((programs, _)) = &mut self.programs {
            programs.forget_seat(seat);
        }
        let mut ended = Vec::new();
        let mut left = Vec::new();
        for process in found {
            if process.still_runs() {
                left.push(process.pid);
            } else {
                ended.push(process.pid);
            }
        }
        for (pid, pidfd) in daemons {
            let pid = pid.as_raw_nonzero().get();
            if has_exited(pidfd.as_fd()).unwrap_or(true) {
                ended.push(pid);
            } else {
                left.push(pid);
            }
        }
        tracing::info!(seat = seat.0, left = left.len(), "seat closed");
        ToolResult::done(tools::seat_closed_json(seat, &ended, &left))
    }
}
