//! The `spawn` and `accessibility` tools, and the programs' life in the server's loop: their
//! output read again once its throttle ends, and their end when Yuna stops.
//!
//! A program started with `accessibility: true` joins its seat's two buses, which the seat's
//! first such program starts: the accessibility bus, on which Yuna is the AT-SPI registry and
//! `accessibility` reads the trees, and the session bus, on which Yuna says that accessibility is
//! on (`accessibility/`,
//! [ADR-0190](../../../docs/adr/0190-accessibility-a-session-bus-beside-each-seats-chromium-woken-nothing-awake-at-rest.md)).
//! A `spawn start` with accessibility waits for both, a bus that ended started again, and is
//! answered once the program has started, or with a bus's failure.
//!
//! What a call asks of its seat's init, a program's start or a signal, is answered once the init has
//! done it, or its limit passed (`programs/asked.rs`): [`InitCall`]. Like a `release` that waits for
//! a drag, it holds back the calls that come after it, which may count on it; the loop goes on. A start
//! first waits, the same way, for its seat's X display while that is made.
//!
//! The programs themselves, their environment, logs, pace and processes, are `programs/`'s;
//! this module is what the server does with them.

use std::os::fd::{AsFd, OwnedFd};
use std::path::PathBuf;
use std::time::Instant;

use rustix::process::Signal;
use serde_json::{Map, Value, json};
use yuna_loop::Rearm;
use yuna_types::SeatId;

use super::Server;
use super::accessibility::{BusFolders, BusState, Outcome};
use super::asker::Asker;
use super::programs::{
    self, END_GRACE, KILL_WAIT, LOOK_AGAIN, Programs, SeatBuses, Start, THROTTLE,
};
use super::tools::{self, AccessibilityCall, SpawnCall, ToolResult};
use yuna_core::rest::{Source, Wake};

/// A `spawn start` with accessibility, waiting for its seat's buses.
#[derive(Debug)]
pub(super) struct SpawnWait {
    pub(super) asker: Asker,
    /// The bytes reserved for its answer's line ([`tools::spawn_reservation`]).
    pub(super) reserved: usize,
    seat: SeatId,
    start: Start,
}

/// The call whose program's start, or signal, was asked of its seat's init.
#[derive(Debug)]
pub(super) struct InitCall {
    /// Whom to answer: none once cancelled, what it asked going on.
    pub(super) asker: Option<Asker>,
    /// The bytes reserved for its answer's line, if it waited for its seat's buses before.
    pub(super) reserved: Option<usize>,
    seat: SeatId,
    tells: Tells,
    /// Its program, not asked for yet, while its seat's X display is made.
    waiting: Option<Start>,
}

impl InitCall {
    /// Whether it starts a program that nobody was asked for yet, its seat's X display being made.
    pub(super) fn waits_for_display(&self) -> bool {
        self.waiting.is_some()
    }
}

/// What its answer tells, once it is done.
#[derive(Debug, Clone, Copy)]
enum Tells {
    /// The program started.
    Started,
    /// The program stopped, SIGKILL if `force`.
    Stopped { program: u64, force: bool },
    /// The program, with its pace.
    Paced(u64),
}

impl Server {
    /// `spawn`: the result now, or none when a start waits for its seat's buses, or the call for its
    /// seat's init.
    pub(super) fn spawn(
        &mut self,
        asker: &Asker,
        arguments: Map<String, Value>,
    ) -> Option<ToolResult> {
        let call = match tools::arguments(arguments) {
            Ok(call) => call,
            Err(reason) => return Some(ToolResult::failed(reason)),
        };
        if let SpawnCall::Start {
            seat,
            accessibility: true,
            ..
        } = &call
            && let Ok(seat) = self.agent_seat(*seat)
        {
            return self.start_accessible(asker, seat, call);
        }
        self.spawn_now(asker, call)
    }

    /// A `spawn start` with accessibility on `seat`: started now when both its buses are ready;
    /// else it waits for them, those absent started first.
    fn start_accessible(
        &mut self,
        asker: &Asker,
        seat: SeatId,
        call: SpawnCall,
    ) -> Option<ToolResult> {
        let SpawnCall::Start {
            command,
            env,
            cwd,
            max_memory_mb,
            ..
        } = call
        else {
            return Some(ToolResult::failed("not a start"));
        };
        let Some((programs, _)) = &self.programs else {
            return Some(ToolResult::failed(
                "this Yuna starts no program: run `yuna mcp`",
            ));
        };
        let mut start = Start {
            command,
            env,
            cwd: cwd.map(PathBuf::from),
            accessibility: None,
            max_memory_mb,
        };
        let state = self.accessibility.bus_state(seat);
        if let BusState::Ready {
            accessibility,
            session,
        } = state
        {
            start.accessibility = Some(SeatBuses {
                accessibility,
                session,
            });
            return self.start_program(asker, seat, start);
        }
        if let BusState::Ending(reason) = state {
            return Some(ToolResult::failed(format!(
                "one of seat {}'s buses is being ended ({reason}): start the program again in a \
                 moment, and a new bus starts for it",
                seat.0
            )));
        }
        // Refused before a bus starts for it.
        let reserved = match self.reserve_waiting(tools::spawn_reservation(asker.id())) {
            Ok(reserved) => reserved,
            Err(refused) => return Some(refused),
        };
        if state == BusState::Absent {
            let folders = BusFolders {
                accessibility: programs.accessibility_folder(seat),
                session: programs.session_folder(seat),
            };
            let environment = programs::daemon_environment(std::env::vars_os(), seat);
            let handle = self.compositor.sources();
            let log = |path: &std::path::Path| programs.bounded_log(&handle, seat, path);
            if let Err(reason) = self
                .accessibility
                .start_buses(seat, folders, environment, log)
            {
                return Some(ToolResult::failed(reason));
            }
        }
        self.spawn_waits.push(SpawnWait {
            asker: asker.clone(),
            reserved,
            seat,
            start,
        });
        None
    }

    /// Starts `start` on `seat` for `asker`: a refusal now, or none, answered once it runs.
    fn start_program(&mut self, asker: &Asker, seat: SeatId, start: Start) -> Option<ToolResult> {
        let mut call = InitCall {
            asker: Some(asker.clone()),
            reserved: None,
            seat,
            tells: Tells::Started,
            waiting: None,
        };
        if self.compositor.x11_display_is_coming() {
            call.waiting = Some(start);
            self.init_call = Some(call);
            return None;
        }
        let asked = self.ask_start(seat, start);
        self.wait_for_init(call, asked)
    }

    /// Asks for `start` on `seat`: refused with why.
    fn ask_start(&mut self, seat: SeatId, start: Start) -> Result<(), String> {
        // A start may forget the oldest program that ended.
        self.resolve_arrivals();
        let Some((programs, _)) = &mut self.programs else {
            return Err("this Yuna starts no program: run `yuna mcp`".to_owned());
        };
        let Some(socket) = &self.wayland_socket else {
            return Err("the seat has no Wayland socket".to_owned());
        };
        let x11 = self.compositor.x11_display();
        programs.start(
            &self.compositor.sources(),
            seat,
            socket,
            x11.as_ref(),
            start,
        )
    }

    /// Keeps `call`, whose request was `asked`, until its seat's init has done it; its refusal now, if
    /// it was refused.
    fn wait_for_init(&mut self, call: InitCall, asked: Result<(), String>) -> Option<ToolResult> {
        if let Err(reason) = asked {
            return Some(ToolResult::failed(reason));
        }
        debug_assert!(self.init_call.is_none(), "one thing is asked at a time");
        self.init_call = Some(call);
        // It may have failed at once.
        self.finish_init_call();
        None
    }

    /// Asks for the program that waited for its seat's X display, once that came or will not. Then answers
    /// the call that waited for its seat's init, once that is done, and starts the next program whose
    /// buses became ready meanwhile.
    pub(super) fn finish_init_call(&mut self) {
        if !self.compositor.x11_display_is_coming()
            && let Some(mut call) = self.init_call.take_if(|call| call.waits_for_display())
            && let Some(start) = call.waiting.take()
        {
            self.start_waited(call, start);
            self.start_next_ready();
        }
        while let Some((programs, _)) = &mut self.programs
            && let Some(done) = programs.take_done()
        {
            if let Some(call) = self.init_call.take() {
                let result = match done {
                    Ok(()) => told(programs, &call),
                    Err(reason) => ToolResult::failed(reason),
                };
                self.answer_init_call(call, result);
            }
            self.start_next_ready();
        }
    }

    fn answer_init_call(&mut self, call: InitCall, result: ToolResult) {
        match (call.asker, call.reserved) {
            (Some(asker), Some(reserved)) => self.answer_waited(asker, reserved, result),
            (Some(asker), None) => self.queue_tool_reply(asker, result),
            (None, _) => {}
        }
    }

    /// Starts the programs whose buses are ready, in their order, until one waits for its init.
    fn start_next_ready(&mut self) {
        while self.init_call.is_none()
            && let Some(wait) = self.starts.pop_front()
        {
            let call = InitCall {
                asker: Some(wait.asker),
                reserved: Some(wait.reserved),
                seat: wait.seat,
                tells: Tells::Started,
                waiting: None,
            };
            self.start_waited(call, wait.start);
        }
    }

    /// Asks for `start`, whose `call` waited: kept until its seat's X display came, then until its init
    /// has done it, or answered with why it was refused.
    fn start_waited(&mut self, mut call: InitCall, start: Start) {
        if self.compositor.x11_display_is_coming() {
            call.waiting = Some(start);
            self.init_call = Some(call);
            return;
        }
        match self.ask_start(call.seat, start) {
            Ok(()) => self.init_call = Some(call),
            Err(reason) => self.answer_init_call(call, ToolResult::failed(reason)),
        }
    }

    /// Gives up the starts and the signals not done, as Yuna stops: the one asked is answered so.
    pub(super) fn abandon_init_calls(&mut self) {
        self.starts.clear();
        if let Some(call) = self.init_call.take_if(|call| call.waits_for_display()) {
            self.answer_init_call(call, ToolResult::failed("Yuna stops"));
        }
        if let Some((programs, _)) = &mut self.programs {
            programs.abandon_asked(&self.compositor.sources());
        }
        self.finish_init_call();
    }

    /// Answers what the seats' buses and the accessibility calls did this round: the programs
    /// waiting for buses that became ready are started, once both of their seat's are, one after the
    /// other; those of a bus that ended fail.
    pub(super) fn take_accessibility(&mut self, outcome: Outcome) {
        for answer in outcome.answers {
            self.answer_waited(answer.asker, answer.reserved, answer.result);
        }
        if let Some(aimed) = outcome.aimed {
            self.act_on_element(aimed);
        }
        for seat in outcome.ready {
            let BusState::Ready {
                accessibility,
                session,
            } = self.accessibility.bus_state(seat)
            else {
                continue;
            };
            let buses = SeatBuses {
                accessibility,
                session,
            };
            let mut index = 0;
            while index < self.spawn_waits.len() {
                if self.spawn_waits[index].seat != seat {
                    index += 1;
                    continue;
                }
                let mut wait = self.spawn_waits.remove(index);
                wait.start.accessibility = Some(buses.clone());
                self.starts.push_back(wait);
            }
        }
        self.start_next_ready();
        // One may have failed at once.
        self.finish_init_call();
        for (seat, reason) in outcome.ended {
            self.fail_spawn_waits(seat, &reason);
        }
    }

    /// Answers the programs waiting for `seat`'s buses with `reason`, failed.
    pub(super) fn fail_spawn_waits(&mut self, seat: SeatId, reason: &str) {
        let mut index = 0;
        while index < self.spawn_waits.len() {
            if self.spawn_waits[index].seat != seat {
                index += 1;
                continue;
            }
            let wait = self.spawn_waits.remove(index);
            let result = ToolResult::failed(reason);
            self.answer_waited(wait.asker, wait.reserved, result);
        }
    }

    /// `accessibility`: a failure now, or none while it walks or waits.
    pub(super) fn accessibility_call(
        &mut self,
        asker: &Asker,
        arguments: Map<String, Value>,
    ) -> Option<ToolResult> {
        let call: AccessibilityCall = match tools::arguments(arguments) {
            Ok(call) => call,
            Err(reason) => return Some(ToolResult::failed(reason)),
        };
        if let Err(failed) = self.agent_seat(call.seat) {
            return Some(failed);
        }
        if self.programs.is_none() {
            return Some(ToolResult::failed(
                "this Yuna starts no program: run `yuna mcp`",
            ));
        }
        let reserved = match self.reserve_waiting(tools::listing_reservation(asker.id())) {
            Ok(reserved) => reserved,
            Err(refused) => return Some(refused),
        };
        self.accessibility
            .call(asker, reserved, call, &self.compositor)
    }

    /// `spawn`'s list and log, answered now; its start without accessibility, stop, freeze, thaw and
    /// slow, refused now or answered once their seat's init has done them.
    fn spawn_now(&mut self, asker: &Asker, call: SpawnCall) -> Option<ToolResult> {
        let seat = match &call {
            SpawnCall::Start { seat, .. }
            | SpawnCall::List { seat }
            | SpawnCall::Stop { seat, .. }
            | SpawnCall::Log { seat, .. }
            | SpawnCall::Freeze { seat, .. }
            | SpawnCall::Thaw { seat, .. }
            | SpawnCall::Slow { seat, .. } => *seat,
        };
        let seat = self.agent_seat(seat);
        let Some((programs, _)) = &mut self.programs else {
            return Some(ToolResult::failed(
                "this Yuna starts no program: run `yuna mcp`",
            ));
        };
        let seat = match seat {
            Ok(seat) => seat,
            Err(failed) => return Some(failed),
        };
        let handle = self.compositor.sources();
        let (tells, asked) = match call {
            SpawnCall::Start {
                command,
                env,
                cwd,
                max_memory_mb,
                ..
            } => {
                let start = Start {
                    command,
                    env,
                    cwd: cwd.map(PathBuf::from),
                    accessibility: None,
                    max_memory_mb,
                };
                return self.start_program(asker, seat, start);
            }
            SpawnCall::List { .. } => {
                let list: Vec<Value> = programs
                    .list(seat)
                    .into_iter()
                    .map(tools::program_json)
                    .collect();
                return Some(ToolResult::done(json!({ "programs": list })));
            }
            SpawnCall::Stop { program, force, .. } => (
                Tells::Stopped { program, force },
                programs.stop(&handle, seat, program, force),
            ),
            SpawnCall::Log {
                program,
                from,
                max_bytes,
                ..
            } => {
                let max_bytes = max_bytes.unwrap_or(tools::DEFAULT_LOG_READ);
                if !(1..=tools::MAX_LOG_READ).contains(&max_bytes) {
                    return Some(ToolResult::failed(format!(
                        "max_bytes is from 1 to {}",
                        tools::MAX_LOG_READ
                    )));
                }
                let read = programs
                    .program(seat, program)
                    .ok_or_else(|| format!("no program {program} on seat {}", seat.0))
                    .and_then(|found| found.read_log(from, max_bytes, tools::log_text_budget()));
                return Some(match read {
                    Ok(read) => ToolResult::done(tools::log_json(&read)),
                    Err(reason) => ToolResult::failed(reason),
                });
            }
            SpawnCall::Freeze { program, .. } => (
                Tells::Paced(program),
                programs.freeze(&handle, seat, program),
            ),
            SpawnCall::Thaw { program, .. } => {
                (Tells::Paced(program), programs.thaw(&handle, seat, program))
            }
            SpawnCall::Slow {
                program,
                run_percent,
                ..
            } => (
                Tells::Paced(program),
                programs.slow(&handle, seat, program, run_percent),
            ),
        };
        let call = InitCall {
            asker: Some(asker.clone()),
            reserved: None,
            seat,
            tells,
            waiting: None,
        };
        self.wait_for_init(call, asked)
    }

    /// Lets the programs' output be read again when their throttle has ended, and arms the next
    /// throttle while some output waits for one: one timer for all, and none otherwise.
    pub(super) fn throttle_programs(&mut self, ended: bool) {
        let Some((programs, _)) = &self.programs else {
            return;
        };
        let handle = self.compositor.sources();
        if ended {
            self.throttle_armed = false;
            programs.resume_throttled(&handle);
        }
        if self.throttle_armed || !programs.has_throttled() {
            return;
        }
        let events = self.events.clone();
        let armed = handle.timer(Wake::of(Source::ProgramsThrottle), THROTTLE, move || {
            events.borrow_mut().throttle_ended = true;
            Rearm::Never
        });
        match armed {
            Ok(_) => self.throttle_armed = true,
            // Without a timer, the output is read again at once rather than never.
            Err(_) => programs.resume_throttled(&handle),
        }
    }

    /// Ends every process under Yuna: SIGTERM and SIGCONT, then SIGKILL to those left after
    /// [`END_GRACE`], each wait cut short once none is left. Each seat's programs get them through
    /// their init, SIGKILL by the init's end, which in namespace mode ends the whole namespace;
    /// Xwayland, the buses' daemons and what they started, outside the seats, get them through
    /// pidfds checked against `/proc`. No program is paced any more, so that none is stopped again
    /// before it acts on SIGTERM. Meanwhile the compositor still serves its clients, so that a
    /// program answering SIGTERM with a last roundtrip gets its answer. Each program's end wakes
    /// it; for those left under no program, whose end nothing tells, it looks again every
    /// [`LOOK_AGAIN`], as a seat's closing does.
    pub(super) fn end_programs(&mut self, programs: &mut Programs, children: &OwnedFd) {
        let handle = self.compositor.sources();
        programs.unpace_all(&handle);
        tracing::info!("ending every program");
        let mut to_terminate = programs.seats_with_init();
        to_terminate.retain(|&seat| !programs.terminate_seat(&handle, seat));
        'stages: for (signal, wait) in [(Signal::TERM, END_GRACE), (Signal::KILL, KILL_WAIT)] {
            if signal == Signal::KILL {
                to_terminate.clear();
                for seat in programs.seats_with_init() {
                    programs.end_seat(&handle, seat);
                }
            }
            let outside = programs::signal_all(signal, &programs.init_roots());
            if outside == 0 && !programs.any_seat_runs() {
                break;
            }
            let until = Instant::now() + wait;
            loop {
                // A process may fork between the walk and its own SIGKILL: each look kills again.
                if signal == Signal::KILL {
                    programs::signal_all(Signal::KILL, &programs.init_roots());
                }
                let compositor = &mut self.compositor;
                programs.reap(|pid, status| compositor.child_reaped(pid, status));
                programs.service(&handle);
                if !programs.any_seat_runs() && !programs::any_alive(&programs.init_roots()) {
                    break 'stages;
                }
                let left = until.saturating_duration_since(Instant::now());
                let wait = if programs.trees_running() == 0 || !to_terminate.is_empty() {
                    left.min(LOOK_AGAIN)
                } else {
                    left
                };
                if left.is_zero() || self.compositor.dispatch(Some(wait)).is_err() {
                    break;
                }
                to_terminate.retain(|&seat| !programs.terminate_seat(&handle, seat));
                if std::mem::take(&mut *self.events.borrow_mut()).children_ended {
                    yuna_process::drain(children.as_fd());
                }
            }
        }
        // Every seat that had a program ends, its init with it: those whose programs all ended
        // at SIGTERM keep nothing but their init and guardians by then.
        for seat in programs.seats_with_init() {
            programs.end_seat_and_wait(&handle, seat);
        }
        tracing::info!("done ending every program");
    }
}

/// The result of `call`, done: what it did to one of `programs`.
fn told(programs: &Programs, call: &InitCall) -> ToolResult {
    let described = match call.tells {
        Tells::Started => programs.last_started(),
        Tells::Stopped { program, force } => {
            return ToolResult::done(json!({
                "stopped": program,
                "signal": if force { "SIGKILL" } else { "SIGTERM" },
            }));
        }
        Tells::Paced(program) => programs.program(call.seat, program),
    };
    ToolResult::done(json!({ "program": described.map(tools::program_json) }))
}
