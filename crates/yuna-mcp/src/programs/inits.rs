//! Each agent seat's init, `yuna-init`, which runs the seat's programs
//! ([ADR-0174](../../../../docs/adr/0174-agents-programs-in-a-namespace-per-seat-its-init-yuna-init.md),
//! [ADR-0175](../../../../docs/adr/0175-yuna-process-and-its-second-executable-yuna-init.md)):
//! made at the seat's first `spawn`, never at `seat create`, watched in Yuna's loop, and ended
//! when its seat closes or Yuna stops.
//!
//! Its [`Seat`] starts the init in new user, PID and mount namespaces, or, where the kernel
//! refuses them, in tree mode, and runs each program under a guardian of its own: a program's
//! processes are exactly its guardian's tree, a double fork with `setsid` included, and the init
//! dies with Yuna however Yuna ends, its whole tree with it. A seat is started, and used, from
//! the state thread alone, as its parent-death signal follows the thread that started it.
//!
//! Yuna never waits for an init. Its report socket and its first process's pidfd are watched in the
//! loop, each wake named by its seat ([`Source::SeatInit`](yuna_core::rest::Source::SeatInit)): the
//! sources only note the seat, and its answers and its reports are read at the round's end
//! (`Programs::read_init`). Once the socket has
//! closed, its source goes: watched level-triggered at its end of file, it would wake Yuna at
//! each round until the first process, which may outlive the namespace's pid 1 for a moment, or
//! longer when it is stopped, has exited, which its pidfd's source tells. An init that ended
//! unexpectedly is forgotten, its programs told ended with what is known; the seat's next
//! `spawn` starts another.
//!
//! Its neighbours: `asked.rs` starts it and asks it for what the calls ask; `mod.rs` keeps the programs and reads the inits' reports into them; `pace.rs`
//! signals a program's tree; `../seats.rs` ends a closing seat's init.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::rc::Rc;
use std::time::Duration;

use rustix::process::Signal;
use yuna_loop::{Ready, Rearm, SourceKey};
use yuna_process::{Containment, Seat};
use yuna_types::SeatId;

use super::asked::{Late, watch};
use super::memory::SeatGroup;
use yuna_core::Sources;
use yuna_core::rest::{Source, Wake};

/// The variable that, in a debug build, starts every seat's init in tree mode, as a kernel that
/// refuses the namespaces does: what the tests of that path use. It is read when the server
/// starts. A release build has neither the variable nor the switch.
#[cfg(debug_assertions)]
pub const SEATS_IN_TREE_MODE: &str = "YUNA_SEATS_IN_TREE_MODE";

/// The seats whose init's sources woke Yuna since the last look: what the round's end reads.
pub(super) type Woken = Rc<RefCell<Vec<SeatId>>>;

/// How long after an init could take no signal Yuna sends it again: it lacks memory for a moment, or it
/// is stopped, for as long as it likes.
const SIGNAL_AGAIN: Duration = Duration::from_secs(1);

/// How the seats' programs are asked to be contained: in namespaces, unless a debug build's
/// [`SEATS_IN_TREE_MODE`] asks for tree mode.
pub(super) fn wanted_containment() -> Containment {
    #[cfg(debug_assertions)]
    if std::env::var_os(SEATS_IN_TREE_MODE).is_some_and(|value| value == "1") {
        return Containment::Tree;
    }
    Containment::Namespace
}

/// A seat's init, and the programs it runs.
#[derive(Debug)]
pub(super) struct SeatInit {
    pub(super) seat: Seat,
    /// The id `spawn` gave each program the init runs whose tree has not ended, by the init's own
    /// id for it.
    pub(super) programs: HashMap<u64, u64>,
    /// The signals that it could not take for a moment, each with its own id of the program, sent again
    /// every [`SIGNAL_AGAIN`]: no call waits for them.
    to_signal: Vec<(u64, Signal)>,
    /// The timer that sends them again, one at most.
    again: Option<SourceKey>,
    /// What wakes the loop for it: its seat, noted there.
    id: SeatId,
    woken: Woken,
    /// The requests given up, each until its answer comes.
    pub(super) late: HashMap<u64, Late>,
    /// Whether its end was asked.
    pub(super) ending: bool,
    /// The control group its programs' memory is held in, when it has one.
    pub(super) group: SeatGroup,
    /// Its report socket's source, until the socket has closed.
    reports: Option<SourceKey>,
    /// Its first process's pidfd's source.
    ended: SourceKey,
}

impl SeatInit {
    /// `started`, `seat`'s init, its reports watched by `reports` already: its end is watched in
    /// `handle`'s loop too, which notes `seat` in `woken`. On an error, `reports` is taken out.
    pub(super) fn watched(
        handle: &Sources,
        seat: SeatId,
        started: Seat,
        reports: SourceKey,
        woken: &Woken,
    ) -> io::Result<SeatInit> {
        let ended = watch(handle, seat, woken, started.init_pidfd(), Ready::ToRead)
            .inspect_err(|_| handle.remove(reports))?;
        match started.refusal() {
            Some(refusal) => tracing::info!(
                seat = seat.0,
                containment = ?started.containment(),
                %refusal,
                "a seat's init started, its namespaces refused"
            ),
            None => tracing::info!(
                seat = seat.0,
                containment = ?started.containment(),
                "a seat's init started"
            ),
        }
        Ok(SeatInit {
            seat: started,
            programs: HashMap::new(),
            to_signal: Vec::new(),
            again: None,
            id: seat,
            woken: woken.clone(),
            late: HashMap::new(),
            ending: false,
            group: SeatGroup::default(),
            reports: Some(reports),
            ended,
        })
    }

    /// Sends `signal` to the tree of `program`, its own id of it, for which no call waits: again
    /// [`SIGNAL_AGAIN`] later when it cannot take it now.
    pub(super) fn signal_or_retry(&mut self, handle: &Sources, program: u64, signal: Signal) {
        self.to_signal.push((program, signal));
        self.send_signals_again(handle);
    }

    /// Lets go of the SIGCONT still to send to `program`, its own id of it: a freeze asked since
    /// rules. A SIGKILL stays.
    pub(super) fn keep_frozen(&mut self, program: u64) {
        self.to_signal
            .retain(|&(kept, signal)| kept != program || signal != Signal::CONT);
    }

    /// Sends the signals that it could not take before, and has the loop woken for those it still
    /// cannot. None is kept for one that has ended.
    pub(super) fn send_signals_again(&mut self, handle: &Sources) {
        if self.to_signal.is_empty() {
            return;
        }
        if let Some(timer) = self.again.take() {
            handle.remove(timer);
        }
        let seat = &mut self.seat;
        self.to_signal.retain(|&(program, signal)| {
            let sent = seat.send_program_signal(program, signal);
            matches!(sent, Err(error) if matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::OutOfMemory
            ))
        });
        if self.to_signal.is_empty() {
            return;
        }
        let (woken, id) = (self.woken.clone(), self.id);
        let wake = Wake::of_seat(Source::SeatInit, id);
        let armed = handle.timer(wake, SIGNAL_AGAIN, move || {
            woken.borrow_mut().push(id);
            Rearm::Never
        });
        match armed {
            Ok(timer) => self.again = Some(timer),
            Err(error) => {
                tracing::warn!(%error, seat = id.0, "a signal waits for what wakes Yuna next");
            }
        }
    }

    /// Takes its report socket's source out of `handle`'s loop, once no report can come: the
    /// socket has closed, or the seat was ended. Its first process's pidfd's stays, to tell its
    /// end.
    pub(super) fn stop_reading(&mut self, handle: &Sources) {
        if let Some(reports) = self.reports.take() {
            handle.remove(reports);
        }
    }

    /// Takes its sources out of `handle`'s loop, the init having ended.
    pub(super) fn forget(mut self, handle: &Sources) {
        self.forget_sources(handle);
    }

    /// Takes both its sources out of `handle`'s loop.
    fn forget_sources(&mut self, handle: &Sources) {
        self.stop_reading(handle);
        handle.remove(self.ended);
        if let Some(timer) = self.again.take() {
            handle.remove(timer);
        }
    }
}
