//! A program's whole tree paced: frozen (SIGSTOP) until thawed (SIGCONT), or slowed, run a share
//! of each [`PACE_PERIOD`] by a timer on real time
//! ([ADR-0093](../../../../docs/adr/0093-a-call-that-waits-for-the-seats-events.md),
//! [ADR-0174](../../../../docs/adr/0174-agents-programs-in-a-namespace-per-seat-its-init-yuna-init.md));
//! and its pace ended, before it is stopped or forgotten, and before its seat's processes or
//! Yuna's are ended.
//!
//! Each signal reaches every process of the program's tree through its guardian, a process that
//! left its group or its session included. `freeze` and `thaw` are done once the guardian has
//! answered (`asked.rs`), SIGSTOP once every process is stopped; a request the machine has no memory
//! for is refused, and the program keeps its pace. A slowed program's stops and continues never wait:
//! its timer only notes each one, the round's end sends it without asking for an answer
//! ([`yuna_process::Seat::send_program_signal`]), so that each wakes Yuna once, by the timer,
//! and the state thread never waits on a guardian at each period.
//!
//! Its neighbours: `mod.rs` holds the programs, and ends a program's pace before it stops one;
//! `../spawn.rs` answers `spawn freeze`, `thaw` and `slow`.

use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::time::Duration;

use rustix::process::Signal;
use yuna_loop::Rearm;
use yuna_types::SeatId;

use super::asked::Then;
use super::{Program, Programs};
use yuna_core::Sources;
use yuna_core::rest::{Source, Wake};

/// How long a slowed program's period is: it runs its share of each, and is stopped the rest.
pub const PACE_PERIOD: Duration = Duration::from_millis(100);

/// How much of the time a program's tree may run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    /// As it likes.
    Free,
    /// Stopped (SIGSTOP), until thawed.
    Frozen,
    /// Running this many hundredths of each [`PACE_PERIOD`], from 1 to 99, stopped the rest.
    Slow(u8),
}

impl Pace {
    /// The share of the time it may run, in hundredths: 100 free, 0 frozen.
    pub fn run_percent(self) -> u8 {
        match self {
            Pace::Free => 100,
            Pace::Frozen => 0,
            Pace::Slow(percent) => percent,
        }
    }
}

/// A slowed program's stop or continue, which its timer made due: sent at the round's end.
#[derive(Debug, Clone, Copy)]
pub(super) struct PaceStep {
    seat: SeatId,
    program: u64,
    signal: Signal,
}

/// The steps the slowed programs' timers made due since the round's end last sent them.
pub(super) type PaceSteps = Rc<RefCell<Vec<PaceStep>>>;

impl Programs {
    /// Stops program `id` of `seat`, its whole tree, until it is thawed: SIGSTOP, done once
    /// every process is stopped. Refused and told as [`Programs::stop`] is; it fails when some process
    /// could not be stopped within 2 s: the others are stopped all the same, so the program is frozen
    /// as far as it could be, and its pace says so until `thaw` continues them.
    pub fn freeze(&mut self, handle: &Sources, seat: SeatId, id: u64) -> Result<(), String> {
        self.ask_signal(handle, seat, id, Signal::STOP, Then::Frozen)
    }

    /// Lets program `id` of `seat` run as it likes again: its pace ends, and its whole tree gets
    /// SIGCONT. Refused and told as [`Programs::stop`] is, its pace unchanged when it fails.
    pub fn thaw(&mut self, handle: &Sources, seat: SeatId, id: u64) -> Result<(), String> {
        self.ask_signal(handle, seat, id, Signal::CONT, Then::Free)
    }

    /// Slows program `id` of `seat`: its whole tree runs `run_percent` hundredths of each
    /// [`PACE_PERIOD`], continued then stopped by a timer on real time, whatever the
    /// compositor's clock, until it is thawed, frozen, stopped, or its tree has ended. Refused
    /// for a share outside 1 to 99, and told as [`Programs::stop`] is.
    pub fn slow(
        &mut self,
        handle: &Sources,
        seat: SeatId,
        id: u64,
        run_percent: u8,
    ) -> Result<(), String> {
        if !(1..=99).contains(&run_percent) {
            return Err("run_percent is from 1 to 99: freeze or thaw for 0 or 100".to_owned());
        }
        self.ask_signal(handle, seat, id, Signal::CONT, Then::Slow(run_percent))
    }

    /// Paces program `id` of `seat`, whose tree runs and has no pace: its timer stops it first.
    pub(super) fn pace(
        &mut self,
        handle: &Sources,
        seat: SeatId,
        id: u64,
        run_percent: u8,
    ) -> Result<(), String> {
        let running_for = PACE_PERIOD * u32::from(run_percent) / 100;
        let stopped_for = PACE_PERIOD - running_for;
        let steps = self.pace_steps.clone();
        let program = self.program_mut(seat, id)?;
        let pace_wakes = program.pace_wakes.clone();
        let mut running = true;
        let timer = handle
            .timer(
                Wake::of_seat(Source::ProgramPace, seat),
                running_for,
                move || {
                    pace_wakes.set(pace_wakes.get() + 1);
                    running.toggle();
                    let signal = if running { Signal::CONT } else { Signal::STOP };
                    steps.borrow_mut().push(PaceStep {
                        seat,
                        program: id,
                        signal,
                    });
                    Rearm::After(if running { running_for } else { stopped_for })
                },
            )
            .map_err(|error| format!("program {id} cannot be paced: {error}"))?;
        program.pace_timer = Some(timer);
        program.pace.set(Pace::Slow(run_percent));
        Ok(())
    }

    /// Sends each stop and continue the slowed programs' timers made due, to its program's whole
    /// tree, without waiting for an answer: a step for a program no longer slowed, forgotten, being signalled, or
    /// whose tree has ended, is passed over. One its init cannot take for a moment is dropped, the
    /// next coming within a period; an init that has ended is read, and forgotten.
    pub(super) fn send_pace_steps(&mut self, handle: &Sources) {
        self.send_signals_again();
        let steps = std::mem::take(&mut *self.pace_steps.borrow_mut());
        for step in steps {
            let Some(program) = self.program(step.seat, step.program) else {
                continue;
            };
            if !matches!(program.pace.get(), Pace::Slow(_)) || !program.tree_runs {
                continue;
            }
            // Asked to go on, to end or to freeze: its pace has the last word no more.
            if self.is_signalling(step.program) {
                continue;
            }
            let in_init = program.in_init;
            let Some(init) = self.inits.get_mut(&step.seat) else {
                continue;
            };
            if let Err(error) = init.seat.send_program_signal(in_init, step.signal) {
                tracing::debug!(%error, program = step.program, "a slowed program's step was not sent");
                self.read_init(handle, step.seat);
            }
        }
    }

    /// Sends again the signals that an init could not take for a moment: no call names their programs
    /// any more, and no step follows.
    fn send_signals_again(&mut self) {
        for init in self.inits.values_mut() {
            let seat = &mut init.seat;
            init.to_signal.retain(|&(program, signal)| {
                let sent = seat.send_program_signal(program, signal);
                matches!(sent, Err(error) if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::OutOfMemory
                ))
            });
        }
    }

    /// Ends the pace of every program, without signalling them: Yuna is about to end them all,
    /// and no timer must stop one again between its SIGTERM and its SIGCONT.
    pub fn unpace_all(&mut self, handle: &Sources) {
        for program in &mut self.list {
            unpace(handle, program);
        }
    }

    /// Ends the pace of `seat`'s programs, without signalling them, as [`Programs::unpace_all`].
    pub fn unpace_seat(&mut self, handle: &Sources, seat: SeatId) {
        for program in self.list.iter_mut().filter(|program| program.seat == seat) {
            unpace(handle, program);
        }
    }
}

/// Ends `program`'s pace, without signalling it: its timer goes while it runs, and a step it
/// noted this round is passed over, the program no longer slowed.
pub(super) fn unpace(handle: &Sources, program: &mut Program) {
    if let Some(timer) = program.pace_timer.take() {
        handle.remove(timer);
    }
    program.pace.set(Pace::Free);
}
