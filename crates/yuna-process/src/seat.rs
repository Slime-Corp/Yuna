//! A seat's programs, contained under an init of their own, `yuna-init`
//! ([ADR-0174](../../../docs/adr/0174-agents-programs-in-a-namespace-per-seat-its-init-yuna-init.md),
//! [ADR-0175](../../../docs/adr/0175-yuna-process-and-its-second-executable-yuna-init.md)): Yuna's
//! side, a [`Seat`], which asks the init for programs and signals, reads its reports, and tells
//! which processes are the seat's. Nothing here waits for the init: a request is sent, and its answer
//! comes among the reports.
//!
//! How the init starts is `seat_start.rs`; its own side, `init.rs` and `guardian.rs`; their messages,
//! `protocol.rs`.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::marker::PhantomData;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rustix::process::Signal;

use crate::process::{End, has_exited, kill, pid_of_pidfd, reap, stat_of};
use crate::protocol::{self, Incoming, Message, REPORT_MAX, SpawnMemory, SpawnRequest};
use crate::tree::{Process, living_under, living_under_by_scan};

/// The name of the init's executable, beside Yuna's own.
pub const INIT_EXECUTABLE: &str = "yuna-init";

/// How many processes a membership's walk up the parents follows, at most.
const MAX_MEMBER_DEPTH: usize = 256;

/// How many readings of `/proc` end the processes that a seat's init left under no guardian, at most,
/// when Yuna ends the seat without its init: each finds what the last one's processes forked meanwhile.
const MAX_FORCED_READINGS: usize = 8;

/// How a seat's programs are contained.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Containment {
    /// In new user, PID and mount namespaces, under the init as their pid 1: when the init dies,
    /// the kernel ends every process of the namespace.
    Namespace,
    /// Under the init and their guardians, subreapers, without namespaces: what the kernel's
    /// refusal leaves, or what a test asks for.
    Tree,
}

/// How a program's memory is held, from before it executes anything.
#[derive(Debug, Clone, Copy)]
pub enum MemoryHold<'a> {
    /// It is not.
    Unbound,
    /// Each process of the program may have this many bytes of data, the kernel's `RLIMIT_DATA`:
    /// its heap and its private writable mappings, but no memory it shares.
    EachProcess(u64),
    /// The program joins a control group, whose `cgroup.procs` this is, open for writing: the
    /// group's bounds hold it and everything it starts. Its guardian stays outside.
    Group(BorrowedFd<'a>),
}

/// A program to start: what it runs, exactly its environment, its folder, where its output and its
/// errors go, and how its memory is held. Its standard input is `/dev/null`.
#[derive(Debug, Clone, Copy)]
pub struct ProgramStart<'a> {
    /// The program, then its arguments: never empty. The program is found on the `PATH` of
    /// `environment` when it names no folder.
    pub argv: &'a [OsString],
    /// The program's whole environment: nothing else is added, nothing of Yuna's is kept.
    pub environment: &'a [(OsString, OsString)],
    /// Its folder; none for Yuna's, as it was when the seat started.
    pub cwd: Option<&'a Path>,
    /// Its standard output.
    pub stdout: BorrowedFd<'a>,
    /// Its standard error.
    pub stderr: BorrowedFd<'a>,
    /// How its memory is held.
    pub memory: MemoryHold<'a>,
}

/// A program started: its id in its seat, which its reports name, and its pid as Yuna sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Started {
    /// The program's id in its seat.
    pub program: u64,
    /// Its process's pid in Yuna's PID namespace, never the seat's; none when the program had
    /// ended and been reaped already, its guardian killed (by a program's `kill -9 -1`, say)
    /// before Yuna read its pid. Its reports say how it ended.
    pub pid: Option<i32>,
}

/// What a seat's init says: its answers to the requests, each named by the number that asking gave, and
/// its programs' ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Report {
    /// The program that `request` asked for runs.
    Started {
        /// The request.
        request: u64,
        /// The program.
        started: Started,
    },
    /// The signal that `request` asked for was sent.
    Signalled {
        /// The request.
        request: u64,
        /// How many processes it missed.
        missed: u32,
    },
    /// What `request` asked for was not done: a program that cannot start, a tree that has ended, an
    /// init that ended before it answered.
    Refused {
        /// The request.
        request: u64,
        /// Why.
        reason: String,
    },
    /// The program's own process ended; processes it left may still run, under its guardian.
    ProgramEnded {
        /// The program's id.
        program: u64,
        /// How it ended; [`End::Unknown`] when its guardian was killed first.
        end: End,
    },
    /// No process is left of the program: its guardian has ended. It no longer counts among the
    /// seat's programs.
    TreeEnded {
        /// The program's id.
        program: u64,
    },
}

/// Which part of a seat a process is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Member {
    /// The seat's init: its first process, or its namespace's pid 1.
    Init,
    /// A program's guardian.
    Guardian(u64),
    /// A process of a program's tree, under its guardian.
    Program(u64),
    /// A process in the seat under no program: one a program left when its guardian was
    /// killed, which the init adopted.
    NoProgram,
}

/// A program the seat runs, as Yuna knows it.
#[derive(Debug)]
struct Program {
    id: u64,
    /// Its guardian's pid as Yuna sees it, none when the guardian had been reaped already, and
    /// a pidfd that names it.
    guardian_pid: Option<i32>,
    guardian: OwnedFd,
    ended: bool,
}

/// What a request asked for, until its answer comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// This program.
    Program(u64),
    Signal,
    /// The end of every process of the seat, after which its init is killed.
    End,
}

/// A seat's programs under their init: started by [`SeatStart`](crate::SeatStart), ended by [`Seat::end`] or when dropped,
/// and with Yuna, however Yuna ends.
///
/// The init's parent-death signal follows the *thread* that started the seat: a seat is started
/// from a thread that lives as long as it, Yuna's state thread, and stays there (it is not
/// `Send`). Started from a thread that then ends, it is ended.
///
/// **Its calls never wait for the init**, but 15 ms for the kernel to find memory for a request. It
/// starts no thread and owns no event loop: its caller watches [`Seat::reports`] and
/// [`Seat::init_pidfd`] in its own loop, and reads the answers and the reports with
/// [`Seat::read_reports`]. How long an answer is worth waiting for is the caller's to say
/// ([`ANSWER_BOUND`](crate::ANSWER_BOUND)): one that comes later still comes, and harms nothing.
///
/// A malformed or oversized message from the init ends the seat, and the call returns the error:
/// never a panic.
pub struct Seat {
    /// The init's executable, named in errors.
    init_path: PathBuf,
    containment: Containment,
    /// Why the namespaces were refused, when they were asked for.
    refusal: Option<String>,
    socket: OwnedFd,
    /// The write end of the pipe the first process checks Yuna's life by, held for the seat's
    /// life: when it closes, the init ends.
    _life: OwnedFd,
    /// The seat's first process, Yuna's child: its pidfd, and its pid.
    first: OwnedFd,
    first_pid: i32,
    pid_one: Option<PidOne>,
    programs: Vec<Program>,
    next_program: u64,
    next_request: u64,
    /// The requests not answered yet. An init that reads none takes no more once its socket is full,
    /// which bounds them.
    asked: Vec<(u64, Asked)>,
    /// What the next [`Seat::read_reports`] gives first.
    unread: VecDeque<Report>,
    buffer: Vec<u8>,
    /// No report can come any more: the init has closed its socket, or sent what it should not.
    closed: bool,
    /// Whether its end was asked: it takes no request.
    ending: bool,
    /// Whether its first process was reaped, or was found reaped by another.
    ended: bool,
    /// Not `Send`: the init's parent-death signal follows the thread that started it.
    _thread: PhantomData<*const ()>,
}

/// In namespace mode, the namespace's pid 1.
pub(crate) struct PidOne {
    pub(crate) pidfd: OwnedFd,
    /// Its pid as Yuna sees it.
    pub(crate) pid: i32,
    /// Its PID namespace's device and inode.
    pub(crate) namespace: (u64, u64),
}

/// What a start gives the seat it made (`seat_start.rs`).
pub(crate) struct Made {
    pub(crate) init_path: PathBuf,
    pub(crate) containment: Containment,
    pub(crate) refusal: Option<String>,
    pub(crate) socket: OwnedFd,
    pub(crate) life: OwnedFd,
    pub(crate) first: OwnedFd,
    pub(crate) first_pid: i32,
    pub(crate) pid_one: Option<PidOne>,
    pub(crate) buffer: Vec<u8>,
}

/// The path of `yuna-init` beside the running executable; an error naming that path when no file
/// is there.
pub fn init_beside_current_exe() -> io::Result<PathBuf> {
    beside_current_exe(INIT_EXECUTABLE)
}

/// The path of the executable `name`, one of Yuna's own, beside the running one; an error naming
/// that path when no file is there.
pub fn beside_current_exe(name: &str) -> io::Result<PathBuf> {
    let executable = std::env::current_exe()?;
    let path = executable
        .parent()
        .map(|folder| folder.join(name))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} has no folder", executable.display()),
            )
        })?;
    check_executable(name, &path)?;
    Ok(path)
}

/// An error naming `path` when no file is there for `name`.
pub(crate) fn check_executable(name: &str, path: &Path) -> io::Result<()> {
    match fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(()),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{name} at {} is not a file", path.display()),
        )),
        Err(error) => Err(io::Error::new(
            error.kind(),
            format!(
                "{name} is not at {}: {error}; it is built and installed beside Yuna",
                path.display()
            ),
        )),
    }
}

impl Seat {
    pub(crate) fn new(made: Made) -> Seat {
        Seat {
            init_path: made.init_path,
            containment: made.containment,
            refusal: made.refusal,
            socket: made.socket,
            _life: made.life,
            first: made.first,
            first_pid: made.first_pid,
            pid_one: made.pid_one,
            programs: Vec::new(),
            next_program: 1,
            next_request: 1,
            asked: Vec::new(),
            unread: VecDeque::new(),
            buffer: made.buffer,
            closed: false,
            ending: false,
            ended: false,
            _thread: PhantomData,
        }
    }

    /// How the seat's programs are contained.
    pub fn containment(&self) -> Containment {
        self.containment
    }

    /// Why the kernel refused the namespaces, when they were asked for and the seat runs in tree
    /// mode instead.
    pub fn refusal(&self) -> Option<&str> {
        self.refusal.as_deref()
    }

    /// The init's pid as Yuna sees it: the namespace's pid 1 in namespace mode, the seat's first
    /// process in tree mode.
    pub fn init_pid(&self) -> i32 {
        self.pid_one
            .as_ref()
            .map_or(self.first_pid, |pid_one| pid_one.pid)
    }

    /// The seat's first process's pid, Yuna's child: in tree mode, the init itself.
    pub fn first_pid(&self) -> i32 {
        self.first_pid
    }

    /// The socket the init's reports come on: readable when one waits, or when the init has
    /// ended. The caller watches it, then calls [`Seat::read_reports`].
    pub fn reports(&self) -> BorrowedFd<'_> {
        self.socket.as_fd()
    }

    /// A pidfd of the seat's first process, Yuna's child, which lives as long as the seat's init:
    /// readable once it has exited, then [`Seat::ended`] reaps it, unless the caller's reaping of
    /// every child took it first.
    pub fn init_pidfd(&self) -> BorrowedFd<'_> {
        self.first.as_fd()
    }

    /// Whether no report can come any more: the init has closed its socket, or failed.
    /// [`Seat::reports`] then reads as its end of file at once, again and again: its caller stops
    /// watching it, and waits for [`Seat::init_pidfd`].
    pub fn reports_closed(&self) -> bool {
        self.closed
    }

    /// How many programs the seat runs: those whose tree has not ended, the program's own process
    /// ended or not.
    pub fn programs_alive(&self) -> usize {
        self.programs.len()
    }

    /// Asks for a program under a guardian of its own, and gives the request's number, which its
    /// answer names: [`Report::Started`] once it runs, or [`Report::Refused`]. A program that ended at
    /// once, its guardian killed before Yuna read its pid, has none, and its reports say how it ended.
    /// Refused at once, the seat unharmed: a request over its bound (128 KiB of arguments, environment
    /// and folder), one that the init's socket has no room for
    /// ([`WouldBlock`](io::ErrorKind::WouldBlock)), and a machine short of memory
    /// ([`OutOfMemory`](io::ErrorKind::OutOfMemory)). Refused by the init's answer: a program that
    /// cannot start, a seat at its bound of programs (256), and a guardian killed before it answered.
    pub fn ask_program(&mut self, start: &ProgramStart<'_>) -> io::Result<u64> {
        if start.argv.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a program to start needs its name",
            ));
        }
        let program = self.next_program;
        let mut descriptors = vec![start.stdout, start.stderr];
        let memory = match start.memory {
            MemoryHold::Unbound => SpawnMemory::Unbound,
            MemoryHold::EachProcess(bytes) => SpawnMemory::EachProcess(bytes),
            MemoryHold::Group(processes) => {
                descriptors.push(processes);
                SpawnMemory::Group
            }
        };
        let request = self.ask(Asked::Program(program), &descriptors, |request| {
            Message::Spawn(SpawnRequest {
                request,
                program,
                argv: start.argv.to_vec(),
                environment: start.environment.to_vec(),
                cwd: start.cwd.map(|cwd| cwd.as_os_str().to_owned()),
                memory,
            })
        })?;
        self.next_program += 1;
        Ok(request)
    }

    /// Asks for `signal` to be sent to every process of program `program`'s tree, its guardian apart,
    /// through pidfds checked against the tree; SIGCONT follows SIGTERM. Gives the request's number,
    /// which its answer names, [`Report::Signalled`]: for SIGSTOP, once every one is stopped; for
    /// SIGKILL, once none is left; within 2 s of the init's taking it. Or [`Report::Refused`], for a
    /// tree that has ended. Refused at once as [`Seat::ask_program`] is.
    pub fn ask_signal(&mut self, program: u64, signal: Signal) -> io::Result<u64> {
        self.ask(Asked::Signal, &[], |request| Message::SignalProgram {
            request,
            program,
            signal,
        })
    }

    /// Asks for SIGTERM, then SIGCONT, so that a stopped process acts on it, to every process of the
    /// seat, its init apart: in namespace mode the namespace's pid 1 sends them (`kill(-1)`); in tree
    /// mode the init sends them to its tree, as [`Seat::ask_signal`] says. The guardians ignore them,
    /// and report their programs' ends. Answered, and refused at once, as [`Seat::ask_signal`] is.
    ///
    /// No other signal goes to a whole seat but the one that ends it ([`Seat::end`]): SIGSTOP would
    /// stop the guardians, and a program is frozen alone.
    pub fn ask_termination(&mut self) -> io::Result<u64> {
        self.ask(Asked::Signal, &[], |request| Message::SignalSeat {
            request,
            signal: Signal::TERM,
        })
    }

    /// Sends `signal` to every process of program `program`'s tree, as
    /// [`Seat::ask_signal`] does, but asks for no answer: what a slowed program's stops and continues use, so that each wakes its caller
    /// once, by its own timer. Its walks read the `children` files alone, never confirmed by the
    /// whole of `/proc`: a process they skip as its siblings end is caught by the program's next
    /// step. Nothing tells whether it reached the tree: a program whose tree
    /// has ended is passed over. A socket full, its init not reading for a moment, drops the
    /// request with a [`WouldBlock`](io::ErrorKind::WouldBlock) error, and a machine short of
    /// memory with an [`OutOfMemory`](io::ErrorKind::OutOfMemory) one, at once; both leave the seat
    /// running: a slowed program's next step comes within a period, and ending every program of
    /// the seat for one missed step would be far worse. Any other error says that the seat has
    /// ended, or that its init could not take the request, which ends the seat.
    pub fn send_program_signal(&mut self, program: u64, signal: Signal) -> io::Result<()> {
        self.check_running()?;
        let message = Message::SignalProgramUnanswered { program, signal };
        match protocol::send_at_once(self.socket.as_fd(), &message) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Err(error),
            Err(error) if protocol::short_of_memory(&error) => Err(protocol::to_try_again(error)),
            Err(error) => Err(self.fail_with(error)),
        }
    }

    /// Every process of the seat that lives now, its init and its programs' guardians apart, as
    /// Yuna sees them: the processes of its programs' trees, and those under no program. Read
    /// in `/proc` without waiting, as [`living_under`](crate::living_under) reads it, then from
    /// the whole of `/proc` when that shows none, as
    /// [`living_under_confirmed`](crate::living_under_confirmed) does: an empty answer holds
    /// every process that lived through the reading. As any reading of it, the answer may be
    /// stale by the time it is used, and a process forked as it reads may be missed. Empty once
    /// the seat has ended.
    pub fn processes(&self) -> Vec<Process> {
        if has_exited(self.first.as_fd()).unwrap_or(true) {
            return Vec::new();
        }
        // The init's first process has not exited, so no reaping took it: its pid is its own, and
        // so is its tree as `/proc` shows it.
        let guardians: Vec<i32> = self
            .programs
            .iter()
            .filter_map(|program| program.guardian_pid)
            .collect();
        let apart =
            |process: &Process| process.pid == self.init_pid() || guardians.contains(&process.pid);
        let found: Vec<Process> = living_under(self.first_pid, &[])
            .into_iter()
            .filter(|process| !apart(process))
            .collect();
        if !found.is_empty() {
            return found;
        }
        // The init and the guardians alone: a `children` file may have skipped a process as its
        // siblings ended, and the closing that reads none ends the seat at once.
        living_under_by_scan(self.first_pid, &[])
            .into_iter()
            .filter(|process| !apart(process))
            .collect()
    }

    /// The answers and the reports that came since the last call, in the order they came, without
    /// waiting. When the init has ended, every request it had not answered is refused, and every
    /// program it ran is reported ended. A malformed message ends the seat, and is the error: the
    /// reports read before it are kept for the next call.
    pub fn read_reports(&mut self) -> io::Result<Vec<Report>> {
        while !self.closed {
            match protocol::receive(self.socket.as_fd(), &mut self.buffer, REPORT_MAX) {
                Ok(Incoming::Message(message, descriptors)) => {
                    if let Err(error) = self.take(message, descriptors) {
                        return Err(self.fail_with(error));
                    }
                }
                Ok(Incoming::Nothing) => break,
                Ok(Incoming::Closed) => self.reports_end(),
                Err(error) => return Err(self.fail_with(error)),
            }
        }
        Ok(self.unread.drain(..).collect())
    }

    /// Reaps the seat's first process if it has exited, without waiting: how it ended, or none
    /// while it runs. In namespace mode it exits once no process is left in the namespace. Its exit
    /// ends the seat.
    pub fn ended(&mut self) -> Option<End> {
        let end = reap(self.first.as_fd())?;
        self.reports_end();
        self.ending = true;
        self.ended = true;
        Some(end)
    }

    /// Asks for the end of the seat, and of every process of it, and does not wait for it:
    /// [`Seat::init_pidfd`] tells that end, and [`Seat::ended`] reaps it. In namespace mode the
    /// namespace's pid 1 gets SIGKILL, with which the kernel ends the namespace. In tree mode the init
    /// SIGKILLs its tree, and gets SIGKILL itself once it answered: the caller reads the reports until
    /// then. An init that cannot be asked, one that failed or takes no request, is ended by
    /// [`Seat::end_by_force`]; so should be one that does not end within the caller's bound.
    pub fn end(&mut self) {
        if self.ending {
            return;
        }
        // Stopped, it would neither see its namespace end nor answer.
        let _ = rustix::process::pidfd_send_signal(&self.first, Signal::CONT);
        if let Some(pid_one) = &self.pid_one {
            self.ending = true;
            kill(&pid_one.pidfd);
            return;
        }
        let asked = self.ask(Asked::End, &[], |request| Message::SignalSeat {
            request,
            signal: Signal::KILL,
        });
        self.ending = true;
        if asked.is_err() {
            self.end_by_force();
        }
    }

    /// Ends the seat without its init's help, and does not wait: SIGKILL to the init, and in tree mode,
    /// before it, to every process it has under no guardian; each guardian ends its own tree once the
    /// init has ended.
    pub fn end_by_force(&mut self) {
        self.ending = true;
        if has_exited(self.first.as_fd()).unwrap_or(true) {
            return;
        }
        match &self.pid_one {
            Some(pid_one) => {
                kill(&pid_one.pidfd);
            }
            None => self.kill_what_no_guardian_has(),
        }
        kill(&self.first);
    }

    /// SIGKILLs the processes under the tree-mode init that no guardian has. Only while the init has
    /// not exited: its pid is its own until Yuna reaps it, so the readings never follow another
    /// process's.
    fn kill_what_no_guardian_has(&self) {
        let guardians: Vec<i32> = self
            .programs
            .iter()
            .filter_map(|program| program.guardian_pid)
            .collect();
        for program in &self.programs {
            // Stopped, it would not see the init end.
            let _ = rustix::process::pidfd_send_signal(&program.guardian, Signal::CONT);
        }
        let mut killed: Vec<Process> = Vec::new();
        for _ in 0..MAX_FORCED_READINGS {
            let mut found = living_under_by_scan(self.first_pid, &guardians);
            found.retain(|process| {
                let same =
                    |known: &Process| known.pid == process.pid && known.started == process.started;
                !killed.iter().any(same)
            });
            if found.is_empty() {
                return;
            }
            for process in found {
                process.signal(Signal::KILL);
                killed.push(process);
            }
        }
        tracing::warn!("processes of a seat that failed may outlive its end");
    }

    /// Which part of the seat process `pid`, as Yuna sees it, is, if it is the seat's: one under
    /// its init, and in namespace mode any process of the seat's PID namespace too. A process is
    /// a program's when it is under that program's guardian, a namespace nested in the seat's
    /// included, as bwrap, Flatpak, Chromium's sandbox or Steam's pressure-vessel make. As any
    /// reading of `/proc`, the answer may be stale by the time it is used: a process may end,
    /// and its pid be another's.
    pub fn member(&self, pid: i32) -> Option<Member> {
        if pid <= 0 {
            return None;
        }
        // The init's pids name it only while it lives: once ended, another process may have
        // taken either, and would be claimed as the seat's.
        let first_alive = !has_exited(self.first.as_fd()).unwrap_or(true);
        let pid_one_alive = match &self.pid_one {
            Some(pid_one) => !has_exited(pid_one.pidfd.as_fd()).unwrap_or(true),
            None => first_alive,
        };
        if (pid == self.first_pid && first_alive) || (pid == self.init_pid() && pid_one_alive) {
            return Some(Member::Init);
        }
        // In the seat's own namespace, the process is the seat's whatever the walk finds. In
        // another, it may be in one nested in the seat's: the walk up its parents decides, as it
        // does in tree mode, a seat's processes all being under its init.
        let in_namespace = self.pid_one.as_ref().is_some_and(|pid_one| {
            fs::metadata(format!("/proc/{pid}/ns/pid"))
                .is_ok_and(|metadata| (metadata.dev(), metadata.ino()) == pid_one.namespace)
        });
        let yuna = rustix::process::getpid().as_raw_nonzero().get();
        let mut current = pid;
        for _ in 0..MAX_MEMBER_DEPTH {
            if let Some(program) = self.programs.iter().find(|program| {
                program.guardian_pid == Some(current)
                    && !has_exited(program.guardian.as_fd()).unwrap_or(true)
            }) {
                return Some(if current == pid {
                    Member::Guardian(program.id)
                } else {
                    Member::Program(program.id)
                });
            }
            if current == self.init_pid() && pid_one_alive {
                return Some(Member::NoProgram);
            }
            match stat_of(current) {
                // No process above Yuna is a seat's.
                Some(stat) if stat.parent > 0 && stat.parent != yuna => current = stat.parent,
                _ => break,
            }
        }
        // In its namespace, under no program the walk could find.
        in_namespace.then_some(Member::NoProgram)
    }

    fn check_running(&self) -> io::Result<()> {
        if self.closed || self.ending {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                format!("the seat's init, {}, has ended", self.init_path.display()),
            ));
        }
        Ok(())
    }

    /// Sends the init the request that `message` makes of its number, for `asked`, without waiting for
    /// it to read, and gives that number. Refused, the seat unharmed: a request over its bound, a socket
    /// full, the init reading none for now, and a machine short of memory for 15 ms.
    fn ask(
        &mut self,
        asked: Asked,
        descriptors: &[BorrowedFd<'_>],
        message: impl FnOnce(u64) -> Message,
    ) -> io::Result<u64> {
        self.check_running()?;
        let request = self.next_request;
        let message = message(request);
        match protocol::send(self.socket.as_fd(), &message, descriptors, false) {
            Ok(()) => {
                self.next_request += 1;
                self.asked.push((request, asked));
                Ok(request)
            }
            Err(error) if error.kind() == io::ErrorKind::InvalidInput => Err(error),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "the seat's init reads no request for now: try again",
            )),
            Err(error) if protocol::short_of_memory(&error) => Err(protocol::to_try_again(error)),
            Err(error) => Err(self.fail_with(error)),
        }
    }

    /// Notes what `message` tells, for the next [`Seat::read_reports`]; an error for one that the init
    /// should not have sent.
    fn take(&mut self, message: Message, descriptors: Vec<OwnedFd>) -> io::Result<()> {
        if let Some(request) = message.answers() {
            let Some(index) = self.asked.iter().position(|&(asked, _)| asked == request) else {
                return Err(protocol::malformed(format!(
                    "{message:?} answering no request"
                )));
            };
            let (_, asked) = self.asked.remove(index);
            return self.take_answer(request, asked, message, descriptors);
        }
        let report = match message {
            Message::ProgramEnded { program, end } => {
                if let Some(entry) = self.programs.iter_mut().find(|entry| entry.id == program) {
                    entry.ended = true;
                }
                Report::ProgramEnded { program, end }
            }
            Message::TreeEnded { program } => {
                self.programs.retain(|entry| entry.id != program);
                Report::TreeEnded { program }
            }
            message => {
                return Err(protocol::malformed(format!(
                    "{message:?} answering no request"
                )));
            }
        };
        self.unread.push_back(report);
        Ok(())
    }

    /// Notes the init's answer to `request`, which asked for `asked`.
    fn take_answer(
        &mut self,
        request: u64,
        asked: Asked,
        message: Message,
        descriptors: Vec<OwnedFd>,
    ) -> io::Result<()> {
        let report = match (message, asked) {
            (message, Asked::End) => {
                if !matches!(message, Message::Signalled { missed: 0, .. }) {
                    tracing::warn!(answer = ?message, "processes of a seat may outlive its end");
                }
                kill(&self.first);
                return Ok(());
            }
            (Message::Started { program, .. }, Asked::Program(asked)) if program == asked => {
                let started = self.program_started(program, descriptors)?;
                Report::Started { request, started }
            }
            (Message::Signalled { missed, .. }, Asked::Signal) => {
                Report::Signalled { request, missed }
            }
            (Message::Failed { reason, .. }, _) => Report::Refused { request, reason },
            (message, asked) => {
                return Err(protocol::malformed(format!(
                    "{message:?} answering {asked:?}"
                )));
            }
        };
        self.unread.push_back(report);
        Ok(())
    }

    /// Counts `program`, which runs, its guardian's and its own pidfds in `descriptors`.
    fn program_started(&mut self, program: u64, descriptors: Vec<OwnedFd>) -> io::Result<Started> {
        let [guardian, own]: [OwnedFd; 2] = descriptors
            .try_into()
            .map_err(|_| protocol::malformed("a start without its pidfds"))?;
        let guardian_pid = pid_of_pidfd(guardian.as_fd())?;
        let pid = pid_of_pidfd(own.as_fd())?;
        // Its guardian reaps from now on: the pids are read. Unsent, it reaps at its bound.
        let _ = protocol::send(
            self.socket.as_fd(),
            &Message::Acknowledged { program },
            &[],
            false,
        );
        self.programs.push(Program {
            id: program,
            guardian_pid,
            guardian,
            ended: false,
        });
        Ok(Started { program, pid })
    }

    /// No report can come any more: every request not answered is refused, and every program still
    /// counted is reported ended, its own process with an unknown end if its guardian said nothing.
    fn reports_end(&mut self) {
        self.closed = true;
        for (request, asked) in std::mem::take(&mut self.asked) {
            if asked != Asked::End {
                self.unread.push_back(Report::Refused {
                    request,
                    reason: "the seat's init has ended".to_owned(),
                });
            }
        }
        for program in std::mem::take(&mut self.programs) {
            if !program.ended {
                self.unread.push_back(Report::ProgramEnded {
                    program: program.id,
                    end: End::Unknown,
                });
            }
            self.unread.push_back(Report::TreeEnded {
                program: program.id,
            });
        }
    }

    /// Ends the seat for `error`, which it returns: what a malformed message does. Its init cannot be
    /// trusted with its end.
    fn fail_with(&mut self, error: io::Error) -> io::Error {
        tracing::warn!(%error, "a seat's init failed: the seat is ended");
        self.end_by_force();
        self.reports_end();
        error
    }
}

impl std::fmt::Debug for Seat {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Seat")
            .field("containment", &self.containment)
            .field("refusal", &self.refusal)
            .field("first_pid", &self.first_pid)
            .field("init_pid", &self.init_pid())
            .field("programs", &self.programs.len())
            .field("ended", &self.ended)
            .finish_non_exhaustive()
    }
}

impl Drop for Seat {
    /// Ends it, by force if it has not ended, and does not wait: its first process is then left to its
    /// caller's reaping of every child.
    fn drop(&mut self) {
        if !self.ended {
            self.end_by_force();
            let _ = reap(self.first.as_fd());
        }
    }
}
