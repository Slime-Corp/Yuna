//! The programs an agent starts through `spawn`, in `yuna mcp`
//! ([ADR-0033](../../../../docs/adr/0033-the-mcp-server.md),
//! [ADR-0078](../../../../docs/adr/0078-agents-seats-in-one-yuna-frozen-until-stage-2s-core.md)).
//!
//! Each program gets an environment of its own (`environment.rs`) and its seat's throwaway home
//! (`homes.rs`). Its standard input is `/dev/null`; its output and errors go, through a pipe
//! Yuna reads, to a log the agent reads through `spawn log` (`log.rs`). A seat's two buses, its
//! accessibility bus and its session bus (`../accessibility/bus.rs`), each run `dbus-daemon` with
//! an environment of Yuna's kept variables alone: their own folders, `seat-<id>.a11y` and
//! `seat-<id>.session`, are in the programs' folder (`folder.rs`).
//! When a seat closes, its home goes with its programs' logs and runtime folders.
//!
//! Each program runs under its seat's init, a guardian of its own above it, in the seat's
//! namespace where the kernel allows it (`inits.rs`,
//! [ADR-0174](../../../../docs/adr/0174-agents-programs-in-a-namespace-per-seat-its-init-yuna-init.md)):
//! its processes are exactly its guardian's tree, a double fork with `setsid` included, which
//! `stop` signals and `freeze`, `thaw` and `slow` stop and continue (`pace.rs`). The init tells
//! Yuna when a program ends, and when its whole tree has: a program counts among the
//! [`MAX_RUNNING`] until then. A client's program is the one whose tree its process was in when
//! it connected ([`Programs::program_of`]). The init dies with Yuna however Yuna ends, and its
//! whole seat with it. When a seat closes, its init ends every process of the seat (`../seats.rs`).
//!
//! This module holds [`Programs`] and each [`Program`]. Their other parts are modules of their
//! own, each read alone:
//!
//! - `inits.rs`: each seat's init, made at its first program, watched in the loop;
//! - `asked.rs`: what a call asked of a seat's init, until it is done;
//! - `memory.rs`: the bound on a program's memory, and what holds it;
//! - `pace.rs`: a program frozen, thawed or slowed, and its pace ended;
//! - `environment.rs`: the variables a program and a seat's `dbus-daemon` get;
//! - `homes.rs`: the seats' throwaway homes, and their folder in `TMPDIR`;
//! - `log.rs`: a program's log, and the source that reads its output into it;
//! - `folder.rs`: the programs' folder and the homes', their locks, and the sweep of the folders
//!   no living Yuna holds;
//! - `processes.rs`: the processes under Yuna outside its seats, found through `/proc`,
//!   signalled, reaped and ended, and every process under it on the fatal path;
//! - `tests.rs`: their tests.

mod asked;
mod environment;
mod folder;
mod homes;
mod inits;
mod log;
mod memory;
mod pace;
mod processes;
#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use rustix::pipe::{PipeFlags, pipe_with};
use rustix::process::{Pid, Signal, WaitStatus};
use yuna_loop::SourceKey;

use yuna_ipc::ProtocolError;
use yuna_process::{Containment, Member, Process, Report, Started, has_exited};
use yuna_types::SeatId;

use asked::{Asked, LimitsPassed, Then, as_pairs, new_log, output_pipe};
use environment::{add_accessibility_variables, program_environment};
use folder::{FolderLocks, PROGRAMS_FOLDER, remove_folder};
use homes::{Homes, add_home_variables, needs_home};
use inits::{SeatInit, Woken};
use log::{LogSize, ProgramLog, Throttled, watch_output};
use memory::Hold;
use pace::{PaceSteps, unpace};
use processes::reap_children;
use yuna_core::Sources;
use yuna_core::X11Display;
use yuna_core::rest::{Source, Wake};
use yuna_core::{ClientProcess, Identity};

pub use environment::{
    ACCESSIBILITY_VARIABLES, BUS_VARIABLE, NO_ACCESSIBILITY_VARIABLES, SEAT_VARIABLE, SeatBuses,
    daemon_environment,
};
pub use folder::LOCK_FILE;
pub use homes::HOMES_LINK;
#[cfg(debug_assertions)]
pub use inits::SEATS_IN_TREE_MODE;
pub use log::{LOG_HEAD, LOG_TAIL, LOGS_SHARE, LogRead, THROTTLE};
pub use memory::{DEFAULT_BOUND_MB, HeldBy, MIN_BOUND_MB, ProgramMemory};
pub use pace::{PACE_PERIOD, Pace};
pub use processes::{END_GRACE, KILL_WAIT, LOOK_AGAIN, any_alive, end_after_panic, signal_all};
/// How a program ended: [`End::Unknown`] when its guardian, or its seat's init, was killed
/// before it could say.
pub use yuna_process::End;

/// How many programs may run at once.
pub const MAX_RUNNING: usize = 64;

/// How many programs are remembered, those that ended included; past it, the oldest that ended
/// is forgotten, and its log deleted.
pub const MAX_KEPT: usize = 128;

/// How many characters of an argument, a variable's name or its value Yuna's own refusals of a
/// start show: its first 64, so that a refusal stays a sentence whatever the request, and fits
/// what a `spawn` that waits for its seat's bus reserved for its answer
/// (`tools::spawn_reservation`). A program's guardian that cannot start it names the program
/// whole, its sentence cut to 1,024 bytes (`yuna-process`'s `REASON_MAX`), which fits that
/// reservation too.
const SHOWN_CHARACTERS: usize = 64;

/// `text` as a refusal shows it: its first [`SHOWN_CHARACTERS`], escaped, `…` after them when
/// it has more.
fn shown(text: &str) -> String {
    match text.char_indices().nth(SHOWN_CHARACTERS) {
        Some((end, _)) => format!("{:?}…", &text[..end]),
        None => format!("{text:?}"),
    }
}

/// A program started by `spawn`.
#[derive(Debug)]
pub struct Program {
    /// Its id, from 1, never reused.
    pub id: u64,
    /// The seat it was started on.
    pub seat: SeatId,
    /// Its process's pid as Yuna and the agent's own shell see it, never its seat's namespace's;
    /// none for a program that had ended, and been reaped, before Yuna read it.
    pub pid: Option<Pid>,
    pub command: Vec<String>,
    /// Whether it was started with accessibility, on its seat's bus.
    pub accessible: bool,
    /// How its seat's init contains it: in namespaces, or as a tree where the kernel refused
    /// them.
    pub containment: Containment,
    /// The bound on its memory, and what holds it.
    pub memory: ProgramMemory,
    /// How its own process ended; none while it runs.
    pub end: Option<End>,
    /// Its log file: its standard output and errors, in the order they came, its first bytes,
    /// then a ring of its newest once it wrote more ([`ProgramLog`]).
    pub log: PathBuf,
    /// The last protocol error one of its Wayland clients was ended for.
    pub protocol_error: Option<ProtocolError>,
    /// When it started, and when its own process was reaped: a client connected between was
    /// its, when its process was the program's or under it ([`Programs::program_of`]).
    started: Instant,
    reaped: Option<Instant>,
    /// Its id in its seat's init, which a signal to its tree names.
    in_init: u64,
    /// Whether a process of its tree runs: its own, or one it left under its guardian.
    tree_runs: bool,
    log_state: Rc<RefCell<ProgramLog>>,
    pace: Rc<Cell<Pace>>,
    /// The timer that stops and continues it while it is slowed.
    pace_timer: Option<SourceKey>,
    /// Times its pace's timer woke Yuna.
    pace_wakes: Rc<Cell<u64>>,
}

/// What woke Yuna for one program: what the `rest` tool names it by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProgramWakes {
    pub seat: SeatId,
    pub program: u64,
    /// Rounds in which it wrote to its output, or closed it.
    pub output: u64,
    /// Times its pace stopped or continued it.
    pub pace: u64,
}

impl Program {
    /// A program just started, of `command`, its log at `log`, each number its description
    /// gives at its widest but those of its log, which a log of the test's counts: for the tests
    /// of what a `spawn` that waits reserves (`tools/reservations.rs`).
    #[cfg(test)]
    pub(crate) fn widest_for_test(command: Vec<String>, log: PathBuf) -> Program {
        let log_file = fs::File::open("/dev/null").expect("/dev/null opens");
        Program {
            id: u64::MAX,
            seat: SeatId(u64::MAX),
            pid: Pid::from_raw(i32::MAX),
            command,
            accessible: false,
            containment: Containment::Namespace,
            memory: ProgramMemory {
                bound_mb: Some(u32::MAX),
                held_by: Some(HeldBy::Process),
                bound_reached: None,
                shared_before: 0,
            },
            end: None,
            log,
            protocol_error: None,
            started: Instant::now(),
            reaped: None,
            in_init: 0,
            tree_runs: false,
            log_state: Rc::new(RefCell::new(ProgramLog::new(log_file, LogSize::Whole))),
            pace: Rc::new(Cell::new(Pace::Free)),
            pace_timer: None,
            pace_wakes: Rc::default(),
        }
    }

    /// What woke Yuna for it.
    pub fn wakes(&self) -> ProgramWakes {
        ProgramWakes {
            seat: self.seat,
            program: self.id,
            output: self.log_state.borrow().wakes,
            pace: self.pace_wakes.get(),
        }
    }

    /// Bytes of output its log holds.
    pub fn log_kept(&self) -> u64 {
        self.log_state.borrow().kept()
    }

    /// Whether a process of its tree still runs, as its seat's init last told: the program, or
    /// one it left under its guardian, whatever its group or session.
    pub fn tree_runs(&self) -> bool {
        self.tree_runs
    }

    /// Bytes of output its log dropped: past its first [`LOG_HEAD`] and before its newest
    /// [`LOG_TAIL`].
    pub fn log_dropped(&self) -> u64 {
        self.log_state.borrow().dropped()
    }

    /// How it is paced now: free once its whole tree has ended, whatever it was asked.
    pub fn pace(&self) -> Pace {
        match self.pace.get() {
            Pace::Free => Pace::Free,
            paced if self.tree_runs => paced,
            _ => Pace::Free,
        }
    }

    /// Up to `max_bytes` of its log from byte `from` of its output, or its newest without, its
    /// text cut where it would cost more than `text_budget` in a reply's line: at its end from
    /// `from`, at its start for the newest (`ProgramLog::read`).
    pub fn read_log(
        &self,
        from: Option<u64>,
        max_bytes: u64,
        text_budget: usize,
    ) -> Result<LogRead, String> {
        self.log_state.borrow().read(from, max_bytes, text_budget)
    }
}

/// What `spawn` asks to start.
#[derive(Debug)]
pub struct Start {
    /// The program and its arguments; the program is looked for in the program's `PATH`.
    pub command: Vec<String>,
    /// Variables added to its environment, or replacing what it would have.
    pub env: BTreeMap<String, String>,
    /// Its working folder; Yuna's own without one.
    pub cwd: Option<PathBuf>,
    /// The addresses of its seat's two buses, when it is started with accessibility.
    pub accessibility: Option<SeatBuses>,
    /// The bound on its memory, in MiB: 0 for none, [`DEFAULT_BOUND_MB`] at most without one.
    pub max_memory_mb: Option<u32>,
}

/// A program that starts: what its seat's init is asked, and what Yuna keeps of it once it runs.
#[derive(Debug)]
struct NewProgram {
    id: u64,
    command: Vec<String>,
    accessible: bool,
    argv: Vec<OsString>,
    environment: Vec<(OsString, OsString)>,
    cwd: Option<PathBuf>,
    bound_mb: Option<u32>,
    /// Its runtime folder.
    runtime: PathBuf,
    /// Its log's path, and its file.
    log: PathBuf,
    log_file: File,
    /// Its output's pipe: what Yuna reads, and what the program writes.
    output_read: OwnedFd,
    output_write: OwnedFd,
    /// The last protocol error that a client of its was ended for, before it was known to run.
    protocol_error: Option<ProtocolError>,
    /// When its init was asked for it: a client connected since may be its.
    asked_at: Instant,
}

impl NewProgram {
    fn asked_now(&mut self) {
        self.asked_at = Instant::now();
    }
}

/// The programs of one `yuna mcp`, their seats' inits, the folder of the seats' sockets, the
/// programs' logs and their runtime folders, and the seats' homes.
#[derive(Debug)]
pub struct Programs {
    folder: PathBuf,
    /// The folder itself and its [`LOCK_FILE`], locked while this Yuna lives (`folder.rs`).
    _locks: FolderLocks,
    homes: Homes,
    list: Vec<Program>,
    next_id: u64,
    /// The output sources that stopped reading once their program wrote more than its log
    /// keeps, until the next [`THROTTLE`] ends.
    throttled: Throttled,
    /// What a call asked, and is not done (`asked.rs`).
    asked: Option<Asked>,
    /// What was asked, once done, until the server takes it.
    done: Option<Result<(), String>>,
    /// The program that the last start made.
    last_started: Option<u64>,
    /// The number of the last limit armed, and those whose time came.
    next_limit: u64,
    limits_passed: LimitsPassed,
    /// Each agent seat's init, made at its first program, until the seat closes, Yuna stops, or
    /// the init ends by itself.
    inits: BTreeMap<SeatId, SeatInit>,
    /// How a seat's init is asked to contain its programs.
    wanted: Containment,
    /// The seats whose init woke Yuna since the last look.
    woken: Woken,
    /// The slowed programs' stops and continues their timers made due, sent at the round's end.
    pace_steps: PaceSteps,
    /// The programs whose own process ended since the events were last recorded, with their seats.
    exits: Vec<(SeatId, u64, End)>,
}

/// Removes the folders that no living Yuna holds, those a Yuna killed by SIGKILL left: in
/// `runtime_dir`, the seats' sockets and the programs' logs; in the temporary folder, the seats'
/// homes. Any process of the user's may call it at any time (`folder.rs`).
pub fn sweep_folders(runtime_dir: &Path) {
    PROGRAMS_FOLDER.remove_stale(runtime_dir);
    folder::HOMES_FOLDER.remove_stale(&homes::temp_dir());
}

impl Programs {
    /// Creates the folder of the seats' sockets, the programs' logs and their runtime folders,
    /// `yuna-mcp-<pid>` in `runtime_dir`, readable by its user alone, and locks it and its
    /// [`LOCK_FILE`] for as long as this Yuna lives (`folder.rs`). The seats' homes go in the
    /// temporary folder (`homes.rs`), each made at its seat's first program.
    pub fn new(runtime_dir: &Path) -> io::Result<Programs> {
        let homes = Homes::new(homes::temp_dir());
        let (folder, locks) = PROGRAMS_FOLDER.make(runtime_dir)?;
        Ok(Programs {
            folder,
            _locks: locks,
            homes,
            list: Vec::new(),
            next_id: 1,
            throttled: Throttled::default(),
            asked: None,
            done: None,
            last_started: None,
            next_limit: 0,
            limits_passed: LimitsPassed::default(),
            inits: BTreeMap::new(),
            wanted: inits::wanted_containment(),
            woken: Rc::default(),
            pace_steps: Rc::default(),
            exits: Vec::new(),
        })
    }

    /// Has its programs' ids start at `first`, before any is started: a front's seats count
    /// apart ([`super::Server::serve_front`]).
    pub fn start_ids_at(&mut self, first: u64) {
        self.next_id = first;
    }

    /// Where seat `seat`'s Wayland socket goes, in the folder.
    pub fn socket_path(&self, seat: SeatId) -> PathBuf {
        self.folder.join(format!("seat-{}", seat.0))
    }

    /// Where seat `seat`'s IPC socket goes, which scripts ask, in the folder.
    pub fn yuna_socket_path(&self, seat: SeatId) -> PathBuf {
        self.folder.join(format!("seat-{}.yuna", seat.0))
    }

    /// The folder of seat `seat`'s accessibility bus, in the folder.
    pub fn accessibility_folder(&self, seat: SeatId) -> PathBuf {
        self.folder.join(format!("seat-{}.a11y", seat.0))
    }

    /// The folder of seat `seat`'s session bus, in the folder, beside its accessibility bus's.
    pub fn session_folder(&self, seat: SeatId) -> PathBuf {
        self.folder.join(format!("seat-{}.session", seat.0))
    }

    /// A log at `path`, made anew, kept as a program's is: the write end of a pipe whose output
    /// a source of `handle`'s loop reads into it, its first [`LOG_HEAD`] bytes and its newest
    /// [`LOG_TAIL`], throttled past them with the programs' own. What one of `seat`'s
    /// dbus-daemons writes goes there.
    pub fn bounded_log(&self, handle: &Sources, seat: SeatId, path: &Path) -> io::Result<OwnedFd> {
        let log = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        let (output_read, output_write) = pipe_with(PipeFlags::CLOEXEC)?;
        let log_state = Rc::new(RefCell::new(ProgramLog::new(log, LogSize::Whole)));
        let wake = Wake::of_seat(Source::AccessibilityLog, seat);
        watch_output(handle, wake, output_read, log_state, self.throttled.clone())?;
        Ok(output_write)
    }

    /// The folder of the seats' sockets, the programs' logs and their runtime folders.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The programs of `seat` remembered, in the order they started.
    pub fn list(&self, seat: SeatId) -> Vec<&Program> {
        self.list.iter().filter(|p| p.seat == seat).collect()
    }

    /// What woke Yuna for each program remembered, every seat's, in the order they started.
    pub fn wakes(&self) -> Vec<ProgramWakes> {
        self.list.iter().map(Program::wakes).collect()
    }

    /// Program `id` of `seat`, while it is remembered; none for another seat's.
    pub fn program(&self, seat: SeatId, id: u64) -> Option<&Program> {
        self.list
            .iter()
            .find(|program| program.id == id && program.seat == seat)
    }

    /// Starts a program on `seat`, whose clients connect through `socket`, and its X11 clients
    /// to `x11` when the seat has an X display, in its seat's home, under its seat's init, which
    /// the seat's first program starts, its output read by a source of `handle`'s loop into its
    /// log. Never waits: [`Programs::take_done`] tells when it runs, [`Programs::last_started`] then
    /// gives it, or why it cannot start, an init that cannot, `yuna-init` missing say, included.
    /// Refused at once, with the reason, for an empty command, a variable that cannot be one,
    /// [`MAX_RUNNING`] programs whose tree runs already, all seats together, and a home, a folder or a
    /// log that cannot be made. Nothing else is asked until then.
    pub fn start(
        &mut self,
        handle: &Sources,
        seat: SeatId,
        socket: &Path,
        x11: Option<&X11Display>,
        start: Start,
    ) -> Result<(), String> {
        let Some(program) = start.command.first() else {
            return Err("the command is empty: name a program".to_owned());
        };
        if program.is_empty() {
            return Err("the program's name is empty".to_owned());
        }
        if let Some(bad) = start
            .command
            .iter()
            .chain(start.env.values())
            .find(|text| text.contains('\0'))
        {
            return Err(format!("{} holds a NUL character", shown(bad)));
        }
        if let Some(bad) = start
            .env
            .keys()
            .find(|name| name.is_empty() || name.contains(['=', '\0']))
        {
            return Err(format!("{} cannot name a variable", shown(bad)));
        }
        let bound_mb = memory::bound_mb(start.max_memory_mb)?;
        // What the inits told since they last woke Yuna: a tree that ended frees its place.
        let seats: Vec<SeatId> = self.inits.keys().copied().collect();
        for seat in seats {
            self.read_init(handle, seat);
        }
        if self.trees_running() >= MAX_RUNNING {
            return Err(format!(
                "{MAX_RUNNING} programs run already: stop one first"
            ));
        }
        let home = if needs_home(&start.env) {
            let home = self.homes.seat_home(seat, &self.folder);
            Some(home.map_err(|e| format!("its seat's home cannot be made: {e}"))?)
        } else {
            None
        };
        // Taken first, so that a start that fails leaves no folder or log a later one would
        // find in its way.
        let id = self.next_id;
        self.next_id += 1;
        let runtime = self.folder.join("runtime").join(id.to_string());
        let log = self.folder.join("logs").join(format!("{id}.log"));
        let mut environment =
            program_environment(std::env::vars_os(), &runtime, socket, x11, seat, &start.env);
        if let Some(home) = &home {
            add_home_variables(&mut environment, home, &start.env);
        }
        add_accessibility_variables(&mut environment, start.accessibility.as_ref(), &start.env);
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&runtime)
            .map_err(|e| format!("its runtime folder cannot be created: {e}"))?;
        let files = new_log(&log).and_then(|file| Ok((file, output_pipe()?)));
        let (log_file, (output_read, output_write)) = files.inspect_err(|_| {
            let _ = fs::remove_file(&log);
            let _ = fs::remove_dir_all(&runtime);
        })?;
        let program = NewProgram {
            id,
            argv: start.command.iter().map(OsString::from).collect(),
            command: start.command,
            accessible: start.accessibility.is_some(),
            environment: as_pairs(environment),
            cwd: start.cwd,
            bound_mb,
            runtime,
            log,
            log_file,
            output_read,
            output_write,
            protocol_error: None,
            asked_at: Instant::now(),
        };
        self.begin_start(handle, seat, program);
        Ok(())
    }

    /// The program that the last start made, while it is remembered.
    pub fn last_started(&self) -> Option<&Program> {
        let id = self.last_started?;
        self.list.iter().find(|program| program.id == id)
    }

    /// Counts `new`, which its seat's init `started` with its memory held as `hold`: its output is
    /// read into its log from now on.
    fn add_started(
        &mut self,
        handle: &Sources,
        seat: SeatId,
        new: NewProgram,
        started: Started,
        hold: &Hold,
    ) {
        let id = new.id;
        let (keeps, in_the_way) = self.log_size();
        // Only now: a start that fails costs no program its log.
        for id in in_the_way {
            if let Some(index) = self.list.iter().position(|program| program.id == id) {
                self.forget(handle, index);
            }
        }
        // The program's guardian holds its copies of the pipe's write end: Yuna's own goes, so
        // that the log sees the end of the output once the program and its children close theirs.
        drop(new.output_write);
        let log_state = Rc::new(RefCell::new(ProgramLog::new(new.log_file, keeps)));
        if let Err(error) = watch_output(
            handle,
            Wake::of_seat(Source::ProgramOutput, seat),
            new.output_read,
            log_state.clone(),
            self.throttled.clone(),
        ) {
            tracing::warn!(%error, program = ?new.command[0], "a program's output cannot be read");
            log_state.borrow_mut().ended = true;
        }
        let Some(init) = self.inits.get_mut(&seat) else {
            return;
        };
        init.programs.insert(started.program, id);
        let containment = init.seat.containment();
        let memory = hold.told();
        let pid = started.pid.and_then(Pid::from_raw);
        tracing::info!(program = id, seat = seat.0, pid = ?pid, ?containment, ?memory, command = ?new.command, "program started");
        self.list.push(Program {
            id,
            seat,
            pid,
            command: new.command,
            accessible: new.accessible,
            containment,
            memory,
            end: None,
            log: new.log,
            protocol_error: new.protocol_error,
            started: new.asked_at,
            reaped: None,
            in_init: started.program,
            tree_runs: true,
            log_state,
            pace: Rc::new(Cell::new(Pace::Free)),
            pace_timer: None,
            pace_wakes: Rc::default(),
        });
        self.last_started = Some(id);
        self.forget_oldest_ended(handle);
    }

    /// How many programs' trees run, all seats together: those of programs whose own process
    /// ended included, while a process they left runs under their guardian.
    pub fn trees_running(&self) -> usize {
        self.inits
            .values()
            .map(|init| init.seat.programs_alive())
            .sum()
    }

    /// Sends program `id` of `seat` SIGTERM, then SIGCONT, or SIGKILL when `force`, every process
    /// of its tree: those it started go too, even once it has ended itself, stopped ones, and
    /// those that left its group and its session, included. Its pace ends with it. Never waits:
    /// [`Programs::take_done`] tells when it is done, or why it failed. Refused at once for an unknown
    /// program, another seat's, and one whose whole tree has ended; and while the machine is short of
    /// memory, its pace then unchanged.
    pub fn stop(
        &mut self,
        handle: &Sources,
        seat: SeatId,
        id: u64,
        force: bool,
    ) -> Result<(), String> {
        let signal = if force { Signal::KILL } else { Signal::TERM };
        self.ask_signal(handle, seat, id, signal, Then::Free)
    }

    /// Program `id` of `seat`; refused for an unknown program and for another seat's.
    fn program_mut(&mut self, seat: SeatId, id: u64) -> Result<&mut Program, String> {
        self.list
            .iter_mut()
            .find(|program| program.id == id && program.seat == seat)
            .ok_or_else(|| format!("no program {id} on seat {}", seat.0))
    }

    /// The program of `seat` a client belongs to, `process` as it connected: the one whose tree
    /// its process was in, as the seat's init tells it in the round that accepted the client,
    /// while its pid was still its own; the program that starts, for one under no
    /// program meanwhile; none for a process of a seat under no program, or of another seat. A process in no seat keeps the rule that came before the inits: the
    /// program that was its process, or above it, when it connected, alive then, so that its pid
    /// was its own; else the latest one started before that whose process group it was in. None
    /// for a client whose peer had exited before the accept, which has no lineage and no group,
    /// or of a program forgotten. The answer is read once: the server resolves each client in
    /// the round that accepted it (`Server::resolve_arrivals`), and keeps it.
    pub fn program_of(&self, seat: SeatId, process: &ClientProcess) -> Option<u64> {
        if let (Some(pid), Identity::Exact | Identity::Inexact) = (process.pid, process.identity) {
            for (&owner, init) in &self.inits {
                match init.seat.member(pid) {
                    Some(Member::Program(in_init) | Member::Guardian(in_init)) => {
                        let id = init.programs.get(&in_init).copied();
                        return id.filter(|&id| owner == seat && self.program(seat, id).is_some());
                    }
                    // Its guardian is not known yet: the program that starts, the only one that can
                    // be so.
                    Some(Member::NoProgram) if owner == seat => return self.starting(seat),
                    Some(Member::Init | Member::NoProgram) => return None,
                    None => {}
                }
            }
        }
        let at = process.connected_at;
        let before = |program: &&Program| program.seat == seat && program.started <= at;
        let pid = |program: &Program| program.pid.map(|pid| pid.as_raw_nonzero().get());
        self.list
            .iter()
            .filter(before)
            .filter(|program| program.reaped.is_none_or(|reaped| reaped > at))
            .find(|program| pid(program).is_some_and(|pid| process.lineage.contains(&pid)))
            .or_else(|| {
                self.list
                    .iter()
                    .filter(before)
                    .rfind(|program| pid(program).is_some() && process.group == pid(program))
            })
            .map(|program| program.id)
    }

    /// Records `error` as the last protocol error of program `id`, a client of its was ended
    /// for.
    pub fn note_protocol_error(&mut self, id: u64, error: ProtocolError) {
        if let Some(program) = self.list.iter_mut().find(|program| program.id == id) {
            program.protocol_error = Some(error);
        } else if let Some(program) = self.new_program(id) {
            program.protocol_error = Some(error);
        }
    }

    /// Reaps every child that ended, the seats' inits, orphans Yuna adopted, the buses' daemons
    /// and Xwaylands alike, without waiting. Gives `not_an_init` the pid and status of every
    /// child but a seat's init, so that the compositor learns how an Xwayland ended, which this
    /// reaping took before its own wait on it could. Run when SIGCHLD has come. A seat's init
    /// that ended is logged; its programs are told ended once its own source is read
    /// ([`Programs::service`]).
    pub fn reap(&mut self, mut not_an_init: impl FnMut(Pid, WaitStatus)) {
        reap_children(|pid, status| {
            let raw = pid.as_raw_nonzero().get();
            match self
                .inits
                .iter()
                .find(|(_, init)| init.seat.first_pid() == raw)
            {
                Some((seat, init)) => {
                    if !init.ending {
                        tracing::warn!(seat = seat.0, end = ?End::of(status), "a seat's init ended");
                    }
                }
                None => not_an_init(pid, status),
            }
        });
    }

    /// What the round's end does for the programs: sends the stops and continues the slowed
    /// programs' timers made due, then reads, without waiting, what the inits that woke Yuna
    /// told: what a call asked, now done, and the programs and the trees that ended. An init that
    /// ended is forgotten, every program it ran told ended; the seat's next program starts another.
    pub fn service(&mut self, handle: &Sources) {
        self.send_pace_steps(handle);
        let mut woken = std::mem::take(&mut *self.woken.borrow_mut());
        woken.sort_by_key(|seat| seat.0);
        woken.dedup();
        for seat in woken {
            if let Some(init) = self.inits.get_mut(&seat) {
                init.send_signals_again(handle);
            }
            self.read_init(handle, seat);
            self.advance(handle, seat);
        }
        // Last, so that an answer that came with the limit counts.
        self.give_up_late_steps(handle);
    }

    /// The programs whose own process ended since the last call, with their seats: what the
    /// events tell.
    pub fn take_exits(&mut self) -> Vec<(SeatId, u64, End)> {
        std::mem::take(&mut self.exits)
    }

    /// Reads what `seat`'s init told, without waiting, into its programs. An init that has
    /// ended, or that sent what it should not, which ends it, is forgotten, every program it ran
    /// told ended, its end unknown where its guardian said nothing.
    fn read_init(&mut self, handle: &Sources, seat: SeatId) {
        let Some(init) = self.inits.get_mut(&seat) else {
            return;
        };
        let mut reports = init.seat.read_reports().unwrap_or_else(|error| {
            tracing::warn!(seat = seat.0, %error, "a seat's init failed: it is ended");
            Vec::new()
        });
        let ended = init.seat.ended();
        if ended.is_some() {
            // Its programs told ended: those its failure kept, and those it ended.
            reports.extend(init.seat.read_reports().unwrap_or_default());
        } else if init.seat.reports_closed() {
            // Its socket's end of file would wake Yuna at each round until its first process
            // ends, which that process's pidfd tells.
            init.stop_reading(handle);
        }
        self.take_reports(handle, seat, reports);
        if let Some(end) = ended {
            if let Some(init) = self.inits.remove(&seat) {
                if !init.ending {
                    tracing::warn!(
                        seat = seat.0,
                        ?end,
                        "a seat's init has ended: its programs are told ended, and its next \
                         program starts another"
                    );
                }
                init.forget(handle);
            }
            self.fail_for_ended_init(handle, seat);
        }
    }

    /// Records what `seat`'s init reported: its answers, a program's own end, which the events tell,
    /// and its tree's, which ends its pace.
    fn take_reports(&mut self, handle: &Sources, seat: SeatId, reports: Vec<Report>) {
        for report in reports {
            match report {
                Report::Started { request, started } => {
                    self.program_started(handle, seat, request, started);
                }
                Report::Signalled { request, missed } => {
                    self.program_signalled(handle, seat, request, missed);
                }
                Report::Refused { request, reason } => {
                    self.request_refused(handle, seat, request, reason);
                }
                Report::ProgramEnded { program, end } => {
                    let Some(init) = self.inits.get(&seat) else {
                        continue;
                    };
                    let id = init.programs.get(&program).copied();
                    let Some(entry) = id.and_then(|id| {
                        self.list
                            .iter_mut()
                            .find(|entry| entry.id == id && entry.end.is_none())
                    }) else {
                        continue;
                    };
                    entry.memory.look(&init.group, entry.id);
                    tracing::info!(program = entry.id, ?end, memory = ?entry.memory, "program ended");
                    entry.end = Some(end);
                    entry.reaped = Some(Instant::now());
                    self.exits.push((seat, entry.id, end));
                }
                Report::TreeEnded { program } => {
                    let Some(init) = self.inits.get_mut(&seat) else {
                        continue;
                    };
                    let Some(id) = init.programs.remove(&program) else {
                        continue;
                    };
                    if let Some(entry) = self.list.iter_mut().find(|entry| entry.id == id) {
                        // What it left may have reached the bound after its own end.
                        entry.memory.look(&init.group, id);
                        entry.tree_runs = false;
                        unpace(handle, entry);
                    }
                    init.group.remove(id);
                }
            }
        }
    }

    /// Whether an output source waits for the end of a [`THROTTLE`].
    pub fn has_throttled(&self) -> bool {
        !self.throttled.borrow().is_empty()
    }

    /// Lets the output sources that waited for a [`THROTTLE`] read again.
    pub fn resume_throttled(&self, handle: &Sources) {
        for source in self.throttled.borrow_mut().drain(..) {
            if let Some(token) = source.get() {
                let _ = handle.enable(token);
            }
        }
    }

    /// Every process of `seat`'s programs that lives now, as Yuna sees it, its init and its
    /// guardians apart, read in `/proc` once: what its closing ends. None before its first
    /// program.
    pub fn seat_processes(&self, seat: SeatId) -> Vec<Process> {
        self.inits
            .get(&seat)
            .map(|init| init.seat.processes())
            .unwrap_or_default()
    }

    /// Asks `seat`'s init to send every process of its programs SIGTERM, then SIGCONT: in namespace
    /// mode at once, in tree mode within 2 s. The guardians ignore it, and tell their programs' ends.
    /// Returns whether the init was asked: not when the machine had no memory for the request, or the
    /// init reads none for now, which is then to make again, [`LOOK_AGAIN`] later, lest the programs
    /// hear nothing before SIGKILL.
    #[must_use]
    pub fn terminate_seat(&mut self, handle: &Sources, seat: SeatId) -> bool {
        let Some(init) = self.inits.get_mut(&seat) else {
            return true;
        };
        let Err(error) = init.seat.ask_termination() else {
            return true;
        };
        let again = matches!(
            error.kind(),
            io::ErrorKind::OutOfMemory | io::ErrorKind::WouldBlock
        );
        tracing::warn!(seat = seat.0, %error, "a seat's programs were not terminated");
        self.read_init(handle, seat);
        !again
    }

    /// Whether a process of `seat` runs, its init and its guardians apart: a process of a
    /// program's tree, as its init last told, or one under no program, left by a guardian killed
    /// directly, read in `/proc` ([`yuna_process::Seat::processes`]), so that it gets its
    /// [`END_GRACE`] after SIGTERM as a program's do.
    pub fn seat_runs(&self, seat: SeatId) -> bool {
        self.inits
            .get(&seat)
            .is_some_and(|init| init.seat.programs_alive() > 0 || !init.seat.processes().is_empty())
    }

    /// How many of `seat`'s programs' trees run, as its init last told.
    pub fn trees_running_in(&self, seat: SeatId) -> usize {
        self.inits
            .get(&seat)
            .map_or(0, |init| init.seat.programs_alive())
    }

    /// Asks for the end of `seat`'s init, and with it of every process of the seat, SIGKILL, and does
    /// not wait for it: [`Programs::has_init`] tells when it is done, its programs then told ended.
    pub fn end_seat(&mut self, handle: &Sources, seat: SeatId) {
        if let Some(init) = self.inits.get_mut(&seat) {
            init.ending = true;
            init.seat.end();
            self.read_init(handle, seat);
        }
    }

    /// Whether `seat` has an init: from its first program until it has ended, every process of the
    /// seat with it.
    pub fn has_init(&self, seat: SeatId) -> bool {
        self.inits.contains_key(&seat)
    }

    /// Ends `seat`'s init by force and forgets it: one that did not end within [`KILL_WAIT`] of
    /// [`Programs::end_seat`]. Its programs are told ended.
    pub fn force_seat_end(&mut self, handle: &Sources, seat: SeatId) {
        let Some(init) = self.inits.get_mut(&seat) else {
            return;
        };
        tracing::warn!(
            seat = seat.0,
            "a seat's init did not end within its bound: it is left"
        );
        init.seat.end_by_force();
        let told = init.seat.read_reports().unwrap_or_default();
        self.take_reports(handle, seat, told);
        let left = self.inits.get(&seat).into_iter().flat_map(|init| {
            init.programs.keys().flat_map(|&program| {
                let end = End::Unknown;
                [
                    Report::ProgramEnded { program, end },
                    Report::TreeEnded { program },
                ]
            })
        });
        let left: Vec<Report> = left.collect();
        self.take_reports(handle, seat, left);
        if let Some(init) = self.inits.remove(&seat) {
            init.forget(handle);
        }
        self.fail_for_ended_init(handle, seat);
    }

    /// Ends `seat`'s init, and waits for it, [`KILL_WAIT`] at most: as Yuna stops, its loop over.
    pub fn end_seat_and_wait(&mut self, handle: &Sources, seat: SeatId) {
        self.end_seat(handle, seat);
        let until = Instant::now() + KILL_WAIT;
        while let Some(init) = self.inits.get(&seat) {
            let reports = (!init.seat.reports_closed()).then(|| init.seat.reports());
            let watched: Vec<BorrowedFd<'_>> = reports
                .into_iter()
                .chain([init.seat.init_pidfd()])
                .collect();
            if !processes::wait_readable(&watched, until) {
                self.force_seat_end(handle, seat);
                return;
            }
            self.read_init(handle, seat);
        }
    }

    /// Whether a process runs on any seat, as [`Programs::seat_runs`] reads each.
    pub fn any_seat_runs(&self) -> bool {
        self.inits.keys().any(|&seat| self.seat_runs(seat))
    }

    /// How `seat`'s programs are contained, once its first program has started its init; none
    /// before, and once its init has ended until its next program starts another.
    pub fn seat_containment(&self, seat: SeatId) -> Option<Containment> {
        self.inits.get(&seat).map(|init| init.seat.containment())
    }

    /// The seats that have an init: those that started a program, until they close.
    pub fn seats_with_init(&self) -> Vec<SeatId> {
        self.inits.keys().copied().collect()
    }

    /// The pid of each seat's init's first process, Yuna's child, while it has not exited: what
    /// Yuna's walks of the processes under it leave apart, with their trees. One that has exited
    /// is left out: [`Programs::reap`]'s reaping of every child (`waitpid(-1)`) may have taken
    /// it before its seat is forgotten, at the round's end, and its pid be another's by then.
    pub fn init_roots(&self) -> Vec<i32> {
        self.inits
            .values()
            .filter(|init| !has_exited(init.seat.init_pidfd()).unwrap_or(true))
            .map(|init| init.seat.first_pid())
            .collect()
    }

    /// Forgets the programs of `seat`, which closed, and deletes their logs and runtime
    /// folders, and the seat's home. Their pace has ended already ([`Programs::unpace_seat`]),
    /// and their init too ([`Programs::end_seat`]).
    pub fn forget_seat(&mut self, seat: SeatId) {
        self.homes.remove_seat(seat);
        let folder = self.folder.clone();
        self.list.retain(|program| {
            let kept = program.seat != seat;
            if !kept {
                let _ = fs::remove_file(&program.log);
                let _ = fs::remove_dir_all(folder.join("runtime").join(program.id.to_string()));
            }
            kept
        });
    }

    /// Removes the seats' homes and the folder of logs and runtime folders, once every program
    /// has ended.
    pub fn remove_folder(self) {
        self.homes.remove();
        remove_folder(&self.folder);
    }

    /// Forgets the oldest programs that ended while more than [`MAX_KEPT`] are remembered, and
    /// deletes their logs and runtime folders. A program is forgotten once its own process has
    /// ended, a tree it left included: that tree, which no call can name any more, keeps its
    /// place among the [`MAX_RUNNING`] until it ends or its seat closes, and is left to run as
    /// it likes, continued if it was paced.
    fn forget_oldest_ended(&mut self, handle: &Sources) {
        while self.list.len() > MAX_KEPT {
            let Some(index) = self.list.iter().position(|p| p.end.is_some()) else {
                return;
            };
            self.forget(handle, index);
        }
    }

    /// Forgets the program at `index` of the list, which has ended, as
    /// [`Programs::forget_oldest_ended`] says. A tree it left may still write: its log's file,
    /// which no call can read any more, is emptied, and what comes next is dropped.
    fn forget(&mut self, handle: &Sources, index: usize) {
        let mut program = self.list.remove(index);
        if program.pace() != Pace::Free {
            unpace(handle, &mut program);
            if let Some(init) = self.inits.get_mut(&program.seat) {
                init.signal_or_retry(handle, program.in_init, Signal::CONT);
            }
        }
        program.log_state.borrow_mut().abandon();
        let _ = fs::remove_file(&program.log);
        let _ = fs::remove_dir_all(self.folder.join("runtime").join(program.id.to_string()));
    }

    /// How much a new program's log keeps, and the programs to forget for it: whole while the logs
    /// fit [`LOGS_SHARE`] with it, the oldest programs that ended with a longer log than a small one
    /// forgotten to make room; small when that would not be enough, and then none is forgotten. One
    /// whose output goes on, in a tree it left, stays: an agent may be reading it.
    fn log_size(&self) -> (LogSize, Vec<u64>) {
        let mut taken: u64 = self
            .list
            .iter()
            .map(|program| program.log_state.borrow().may_take())
            .sum();
        let mut in_the_way = Vec::new();
        let mut ended = self.list.iter().filter(|program| program.end.is_some());
        while taken + LogSize::Whole.most() > LOGS_SHARE {
            let Some(program) = ended.next() else {
                return (LogSize::Small, Vec::new());
            };
            let log = program.log_state.borrow();
            if log.ended && log.kept() > LogSize::Small.most() {
                taken -= log.may_take();
                in_the_way.push(program.id);
            }
        }
        (LogSize::Whole, in_the_way)
    }
}
