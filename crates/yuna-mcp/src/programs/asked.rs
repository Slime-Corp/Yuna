//! What a `spawn` call asked of its seat's init, until it is done: a program's start, with the init's
//! own and the seat's control group before it, or a signal to a program's tree.
//!
//! Nothing here waits. Each step sends its request and returns; what answers it wakes the loop, and
//! the round's end takes it (`Programs::service`). **One thing is asked at a time**, since a call's
//! effect must be there for the call that follows: the server holds back its client's calls meanwhile
//! (`../spawn.rs`), and its loop goes on serving the seat's windows.
//!
//! Each step has its limit, on real time. Past it the call fails, and nothing else does: what the init
//! does later is undone, a program that starts is ended and a tree that freezes continued, or, for one
//! that goes on, told ([`Late`]).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use rustix::pipe::{PipeFlags, pipe_with};
use rustix::process::Signal;
use yuna_loop::{After, Ready, Rearm, SourceKey};
use yuna_process::{
    ANSWER_BOUND, INIT_EXECUTABLE, ProgramStart, START_BOUND, SeatStart, SeatStarting, Started,
    own_executable,
};
use yuna_types::SeatId;

use super::inits::{SeatInit, Woken};
use super::memory::{Asking, GROUP_BOUND, Hold, SeatGroup};
use super::pace::{Pace, unpace};
use super::{NewProgram, Programs};
use yuna_core::Sources;
use yuna_core::rest::{Source, Wake};

/// What was asked, and is not done.
#[derive(Debug)]
pub(super) struct Asked {
    seat: SeatId,
    step: Step,
    /// The limit of its step, by the number it gives in `Programs::limits_passed`.
    limit: (u64, SourceKey),
}

/// What it waits for now.
#[derive(Debug)]
enum Step {
    /// The seat's init, for its first program.
    Init {
        start: SeatStart,
        reports: SourceKey,
        program: Box<NewProgram>,
    },
    /// The seat's control group, for its first bound program.
    Group {
        asking: Box<Asking>,
        readable: SourceKey,
        writable: SourceKey,
        program: Box<NewProgram>,
    },
    /// The program, asked of the init by this request.
    Program {
        request: u64,
        program: Box<NewProgram>,
        hold: Hold,
    },
    /// A signal to this program's tree, asked of the init by this request.
    Signal {
        request: u64,
        program: u64,
        signal: Signal,
        then: Then,
    },
}

/// What a program's pace becomes once a signal has reached its tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Then {
    /// It runs as it likes, or ends.
    Free,
    Frozen,
    /// It runs this many hundredths of the time.
    Slow(u8),
}

/// A request given up, whose answer may still come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Late {
    /// The start of this program: it is ended.
    Program(u64),
    /// A signal to this program's tree: one frozen is continued, and one that goes on is told so.
    Signal { program: u64, signal: Signal },
}

/// The limits whose time came, by their numbers, since the round's end last looked.
pub(super) type LimitsPassed = Rc<RefCell<Vec<u64>>>;

/// Watches `fd` until it is `ready`: each time, `seat` is noted in `woken`.
pub(super) fn watch(
    handle: &Sources,
    seat: SeatId,
    woken: &Woken,
    fd: BorrowedFd<'_>,
    ready: Ready,
) -> io::Result<SourceKey> {
    let woken = woken.clone();
    let wake = Wake::of_seat(Source::SeatInit, seat);
    handle.watch(wake, fd.try_clone_to_owned()?, ready, move |_| {
        woken.borrow_mut().push(seat);
        After::Continue
    })
}

impl Programs {
    /// The program that was asked of `seat`'s init and is not known to run, one of whose clients may be
    /// here before the init's answer; none while a start given up may still come, which nothing would
    /// tell from it.
    pub(super) fn starting(&self, seat: SeatId) -> Option<u64> {
        let Some(Asked {
            seat: of,
            step: Step::Program { program, .. },
            ..
        }) = &self.asked
        else {
            return None;
        };
        let late = self.inits.get(&seat).is_some_and(|init| {
            init.late
                .values()
                .any(|late| matches!(late, Late::Program(_)))
        });
        (*of == seat && !late).then_some(program.id)
    }

    /// The program `id`, while its init is asked for it.
    pub(super) fn new_program(&mut self, id: u64) -> Option<&mut NewProgram> {
        match &mut self.asked {
            Some(Asked {
                step: Step::Program { program, .. },
                ..
            }) if program.id == id => Some(program),
            _ => None,
        }
    }

    /// What was asked, once it is done, or why it failed. Given once.
    pub fn take_done(&mut self) -> Option<Result<(), String>> {
        self.done.take()
    }

    /// Whether a signal to program `id`'s tree is asked: none of its pace's steps goes meanwhile, or one
    /// might stop it again after.
    pub(super) fn is_signalling(&self, id: u64) -> bool {
        matches!(
            &self.asked,
            Some(Asked { step: Step::Signal { program, .. }, .. }) if *program == id
        )
    }

    /// Starts `program` on `seat`, from the first step it needs.
    pub(super) fn begin_start(&mut self, handle: &Sources, seat: SeatId, program: NewProgram) {
        let program = Box::new(program);
        if self.inits.contains_key(&seat) {
            self.ask_group(handle, seat, program);
            return;
        }
        let started = own_executable(INIT_EXECUTABLE)
            .map_err(|error| {
                format!(
                    "{error}. `cargo build -p yuna-process` builds {INIT_EXECUTABLE} beside Yuna's \
                     own executable, as a build of the workspace does"
                )
            })
            .and_then(|init| {
                SeatStart::begin(&init, self.wanted).map_err(|error| error.to_string())
            });
        match started {
            Ok(start) => self.wait_for_init(handle, seat, start, program),
            Err(error) => self.init_failed(seat, *program, &error),
        }
    }

    fn init_failed(&mut self, seat: SeatId, program: NewProgram, error: &str) {
        let reason = format!("its seat's init cannot start: {error}");
        self.start_failed(seat, program, reason);
    }

    /// Waits for `start`'s init to say what comes next.
    fn wait_for_init(
        &mut self,
        handle: &Sources,
        seat: SeatId,
        start: SeatStart,
        program: Box<NewProgram>,
    ) {
        let watched =
            watch(handle, seat, &self.woken, start.reports(), Ready::ToRead).and_then(|reports| {
                self.arm_limit(handle, seat, START_BOUND)
                    .inspect_err(|_| handle.remove(reports))
                    .map(|limit| (reports, limit))
            });
        match watched {
            Ok((reports, limit)) => {
                self.asked = Some(Asked {
                    seat,
                    step: Step::Init {
                        start,
                        reports,
                        program,
                    },
                    limit,
                });
            }
            Err(error) => {
                let reason = format!("its seat's init cannot be watched: {error}");
                self.start_failed(seat, *program, reason);
            }
        }
    }

    /// Asks for `seat`'s control group, if `program` is bound and the seat's first so; then for the
    /// program.
    fn ask_group(&mut self, handle: &Sources, seat: SeatId, program: Box<NewProgram>) {
        let Some(init) = self.inits.get_mut(&seat) else {
            return self.start_failed(seat, *program, "its seat's init has ended".to_owned());
        };
        if !init.group.is_to_ask(program.bound_mb) {
            return self.ask_program(handle, seat, program);
        }
        let asking = Asking::begin(init.seat.first_pid(), init.seat.init_pid());
        let watched = asking.and_then(|asking| {
            self.watch_group(handle, seat, &asking)
                .map(|(readable, writable, limit)| (Box::new(asking), readable, writable, limit))
                .map_err(|error| error.to_string())
        });
        match watched {
            Ok((asking, readable, writable, limit)) => {
                self.asked = Some(Asked {
                    seat,
                    step: Step::Group {
                        asking,
                        readable,
                        writable,
                        program,
                    },
                    limit,
                });
                // Its first words go now.
                self.advance(handle, seat);
            }
            Err(reason) => {
                self.group_answered(seat, SeatGroup::answered(seat, Err(reason)));
                self.ask_program(handle, seat, program);
            }
        }
    }

    /// Watches `asking`'s bus, to read and to write, and arms its limit.
    fn watch_group(
        &mut self,
        handle: &Sources,
        seat: SeatId,
        asking: &Asking,
    ) -> io::Result<(SourceKey, SourceKey, (u64, SourceKey))> {
        let readable = watch(handle, seat, &self.woken, asking.fd(), Ready::ToRead)?;
        let writable = watch(handle, seat, &self.woken, asking.fd(), Ready::ToWrite)
            .inspect_err(|_| handle.remove(readable))?;
        let limit = self.arm_limit(handle, seat, GROUP_BOUND).inspect_err(|_| {
            handle.remove(readable);
            handle.remove(writable);
        })?;
        Ok((readable, writable, limit))
    }

    fn group_answered(&mut self, seat: SeatId, group: SeatGroup) {
        if let Some(init) = self.inits.get_mut(&seat) {
            init.group = group;
        }
    }

    /// Asks `seat`'s init for `program`, its memory held.
    fn ask_program(&mut self, handle: &Sources, seat: SeatId, mut program: Box<NewProgram>) {
        let Some(init) = self.inits.get_mut(&seat) else {
            return self.start_failed(seat, *program, "its seat's init has ended".to_owned());
        };
        let hold = init.group.hold(seat, program.id, program.bound_mb);
        // A client of its connected from now on is its.
        program.asked_now();
        let request = init.seat.ask_program(&ProgramStart {
            argv: &program.argv,
            environment: &program.environment,
            cwd: program.cwd.as_deref(),
            stdout: program.output_write.as_fd(),
            stderr: program.output_write.as_fd(),
            memory: hold.for_the_init(),
        });
        let asked = request.and_then(|request| {
            let limit = self.arm_limit(handle, seat, ANSWER_BOUND)?;
            Ok((request, limit))
        });
        match asked {
            Ok((request, limit)) => {
                self.asked = Some(Asked {
                    seat,
                    step: Step::Program {
                        request,
                        program,
                        hold,
                    },
                    limit,
                });
            }
            Err(error) => {
                self.start_failed(seat, *program, error.to_string());
                // One that the failure ended is forgotten: the next program starts another.
                self.read_init(handle, seat);
            }
        }
    }

    /// Asks for `signal` to every process of program `id`'s tree, through its seat's init: after
    /// SIGTERM, SIGCONT too, as systemd does; done, for SIGSTOP, once every process is stopped; for
    /// SIGKILL, once none is left; within 2 s of the init's taking it. The program's pace is then as
    /// `then` says. Refused, with why, for an unknown program, another seat's, and one whose whole tree
    /// has ended.
    pub(super) fn ask_signal(
        &mut self,
        handle: &Sources,
        seat: SeatId,
        id: u64,
        signal: Signal,
        then: Then,
    ) -> Result<(), String> {
        let program = self
            .program(seat, id)
            .ok_or_else(|| format!("no program {id} on seat {}", seat.0))?;
        let ended = || format!("program {id} has ended, and every process of its tree with it");
        if !program.tree_runs {
            return Err(ended());
        }
        let in_init = program.in_init;
        let Some(init) = self
            .inits
            .get_mut(&seat)
            .filter(|init| init.programs.get(&in_init) == Some(&id))
        else {
            return Err(ended());
        };
        let asked = init.seat.ask_signal(in_init, signal);
        if asked.is_ok() && signal == Signal::STOP {
            init.keep_frozen(in_init);
        }
        let armed = asked.and_then(|request| {
            let limit = self.arm_limit(handle, seat, ANSWER_BOUND)?;
            Ok((request, limit))
        });
        let (request, limit) = match armed {
            Ok(armed) => armed,
            Err(error) => {
                self.read_init(handle, seat);
                return Err(cannot_be_signalled(id, &error.to_string()));
            }
        };
        self.asked = Some(Asked {
            seat,
            step: Step::Signal {
                request,
                program: id,
                signal,
                then,
            },
            limit,
        });
        Ok(())
    }

    /// Takes what came for the step under way on `seat`: its init's words, or systemd's.
    pub(super) fn advance(&mut self, handle: &Sources, seat: SeatId) {
        let Some(asked) = self.asked.take_if(|asked| asked.seat == seat) else {
            return;
        };
        let Asked { step, limit, .. } = asked;
        match step {
            Step::Init {
                start,
                reports,
                program,
            } => match start.advance() {
                Ok(SeatStarting::Waiting(start)) => {
                    let step = Step::Init {
                        start,
                        reports,
                        program,
                    };
                    self.asked = Some(Asked { seat, step, limit });
                }
                Ok(SeatStarting::Again(start)) => {
                    handle.remove(reports);
                    handle.remove(limit.1);
                    self.wait_for_init(handle, seat, start, program);
                }
                Ok(SeatStarting::Started(started)) => {
                    handle.remove(limit.1);
                    match SeatInit::watched(handle, seat, started, reports, &self.woken) {
                        Ok(init) => {
                            self.inits.insert(seat, init);
                            self.ask_group(handle, seat, program);
                        }
                        Err(error) => {
                            let reason = format!("its seat's init cannot be watched: {error}");
                            self.start_failed(seat, *program, reason);
                        }
                    }
                }
                Err(error) => {
                    handle.remove(reports);
                    handle.remove(limit.1);
                    self.init_failed(seat, *program, &error.to_string());
                }
            },
            Step::Group {
                mut asking,
                readable,
                writable,
                program,
            } => {
                let given = match asking.advance() {
                    Ok(None) => {
                        let set = if asking.wants_write() {
                            handle.enable(writable)
                        } else {
                            handle.disable(writable)
                        };
                        if let Err(error) = set {
                            tracing::debug!(%error, "systemd's bus is not watched for writing");
                        }
                        let step = Step::Group {
                            asking,
                            readable,
                            writable,
                            program,
                        };
                        self.asked = Some(Asked { seat, step, limit });
                        return;
                    }
                    Ok(Some(scope)) => Ok(scope),
                    Err(reason) => Err(reason),
                };
                for source in [readable, writable, limit.1] {
                    handle.remove(source);
                }
                self.group_answered(seat, SeatGroup::answered(seat, given));
                self.ask_program(handle, seat, program);
            }
            // The init answers these among its reports.
            step => self.asked = Some(Asked { seat, step, limit }),
        }
    }

    /// Arms the limit of a step that begins, `after` from now, and gives its number and its timer.
    fn arm_limit(
        &mut self,
        handle: &Sources,
        seat: SeatId,
        after: Duration,
    ) -> io::Result<(u64, SourceKey)> {
        self.next_limit += 1;
        let number = self.next_limit;
        let passed = self.limits_passed.clone();
        let wake = Wake::of_seat(Source::SeatInit, seat);
        let timer = handle.timer(wake, after, move || {
            passed.borrow_mut().push(number);
            Rearm::Never
        })?;
        Ok((number, timer))
    }

    /// Gives up the step whose limit has passed: its call fails, but for the control group, without
    /// which the program starts all the same.
    pub(super) fn give_up_late_steps(&mut self, handle: &Sources) {
        let passed = std::mem::take(&mut *self.limits_passed.borrow_mut());
        let Some(Asked { seat, step, .. }) =
            self.asked.take_if(|asked| passed.contains(&asked.limit.0))
        else {
            return;
        };
        let silent = format!(
            "its seat's init did not answer within {} s",
            ANSWER_BOUND.as_secs()
        );
        match step {
            Step::Init {
                start,
                reports,
                program,
            } => {
                handle.remove(reports);
                let error = start.too_late().to_string();
                self.init_failed(seat, *program, &error);
            }
            Step::Group {
                readable,
                writable,
                program,
                ..
            } => {
                handle.remove(readable);
                handle.remove(writable);
                let reason = format!("no answer from systemd within {GROUP_BOUND:?}");
                self.group_answered(seat, SeatGroup::answered(seat, Err(reason)));
                self.ask_program(handle, seat, program);
            }
            Step::Program {
                request, program, ..
            } => {
                self.note_late(seat, request, Late::Program(program.id));
                // Its group stays: the program may still join it.
                self.forget_new(&program);
                let reason = format!("{silent}: if the program starts later, it is ended");
                self.done = Some(Err(reason));
            }
            Step::Signal {
                request,
                program,
                signal,
                ..
            } => {
                self.note_late(seat, request, Late::Signal { program, signal });
                self.done = Some(Err(cannot_be_signalled(program, &silent)));
            }
        }
    }

    fn note_late(&mut self, seat: SeatId, request: u64, late: Late) {
        tracing::warn!(seat = seat.0, ?late, "a seat's init is late to answer");
        if let Some(init) = self.inits.get_mut(&seat) {
            init.late.insert(request, late);
        }
    }

    /// Takes the step that waits for the answer to `request` of `seat`'s init, its limit disarmed.
    fn take_answered(&mut self, handle: &Sources, seat: SeatId, request: u64) -> Option<Step> {
        let asked = self.asked.take_if(|asked| {
            asked.seat == seat
                && matches!(
                    asked.step,
                    Step::Program { request: of, .. } | Step::Signal { request: of, .. }
                        if of == request
                )
        })?;
        handle.remove(asked.limit.1);
        Some(asked.step)
    }

    /// `seat`'s init runs `started`, asked by `request`: a program like the others from now on, or, if
    /// its call was given up, one to end.
    pub(super) fn program_started(
        &mut self,
        handle: &Sources,
        seat: SeatId,
        request: u64,
        started: Started,
    ) {
        match self.take_answered(handle, seat, request) {
            Some(Step::Program { program, hold, .. }) => {
                self.add_started(handle, seat, *program, started, &hold);
                self.done = Some(Ok(()));
            }
            _ => {
                let Some(init) = self.inits.get_mut(&seat) else {
                    return;
                };
                if let Some(Late::Program(id)) = init.late.remove(&request) {
                    // Known by its id, so that its group goes with its tree.
                    init.programs.insert(started.program, id);
                    init.signal_or_retry(handle, started.program, Signal::KILL);
                }
            }
        }
    }

    /// `seat`'s init sent the signal that `request` asked for, to all but `missed` processes.
    pub(super) fn program_signalled(
        &mut self,
        handle: &Sources,
        seat: SeatId,
        request: u64,
        missed: u32,
    ) {
        let Some(Step::Signal {
            program,
            signal,
            then,
            ..
        }) = self.take_answered(handle, seat, request)
        else {
            self.signalled_late(handle, seat, request, missed);
            return;
        };
        let mut done = match missed {
            0 => Ok(()),
            missed => Err(cannot_be_signalled(
                program,
                &format!("{missed} processes of its tree were missed by {signal:?}"),
            )),
        };
        if let Ok(entry) = self.program_mut(seat, program) {
            unpace(handle, entry);
            match then {
                Then::Free => {}
                Then::Frozen if entry.tree_runs => entry.pace.set(Pace::Frozen),
                Then::Frozen => {}
                Then::Slow(run_percent) => {
                    if done.is_ok() {
                        done = self.pace(handle, seat, program, run_percent);
                    }
                }
            }
        }
        self.done = Some(done);
    }

    /// The answer of a signal that no call waits for: a seat's SIGTERM, or one given up. Unless a call
    /// signals the program now, whose answer decides, one frozen after its call failed is continued,
    /// if it is not told frozen; and one told frozen that goes on, or ends, is told free.
    fn signalled_late(&mut self, handle: &Sources, seat: SeatId, request: u64, missed: u32) {
        let late = self
            .inits
            .get_mut(&seat)
            .and_then(|init| init.late.remove(&request));
        let Some(Late::Signal {
            program: id,
            signal,
        }) = late
        else {
            if missed > 0 {
                tracing::warn!(
                    seat = seat.0,
                    missed,
                    "processes of a seat were not terminated"
                );
            }
            return;
        };
        if self.is_signalling(id) {
            return;
        }
        let Ok(program) = self.program_mut(seat, id) else {
            return;
        };
        let in_init = program.in_init;
        match (signal, program.pace.get()) {
            (Signal::STOP, Pace::Free) => {
                if let Some(init) = self.inits.get_mut(&seat) {
                    init.signal_or_retry(handle, in_init, Signal::CONT);
                }
            }
            // A slowed program's own steps continue it.
            (Signal::STOP, _) => {}
            (_, Pace::Frozen) => unpace(handle, program),
            (_, _) => {}
        }
    }

    /// `seat`'s init refused what `request` asked, for `reason`.
    pub(super) fn request_refused(
        &mut self,
        handle: &Sources,
        seat: SeatId,
        request: u64,
        reason: String,
    ) {
        match self.take_answered(handle, seat, request) {
            Some(Step::Program { program, .. }) => self.start_failed(seat, *program, reason),
            Some(Step::Signal { program, .. }) => {
                self.done = Some(Err(cannot_be_signalled(program, &reason)));
                self.continue_if_free(handle, seat, program);
            }
            _ => {
                let late = self
                    .inits
                    .get_mut(&seat)
                    .and_then(|init| Some((init.late.remove(&request)?, &init.group)));
                match late {
                    Some((Late::Program(id), group)) => group.remove(id),
                    Some((Late::Signal { program, .. }, _)) => {
                        self.continue_if_free(handle, seat, program);
                    }
                    None => {
                        tracing::warn!(seat = seat.0, %reason, "a seat's init refused a request")
                    }
                }
            }
        }
    }

    /// Continues program `id`, a signal of which was refused, if it is told running: a freeze given up
    /// before may have stopped it, whose undoing was dropped, or left, for that signal. A call that
    /// signals it now decides instead.
    fn continue_if_free(&mut self, handle: &Sources, seat: SeatId, id: u64) {
        if self.is_signalling(id) {
            return;
        }
        let Some(program) = self.program(seat, id) else {
            return;
        };
        if program.pace.get() != Pace::Free {
            return;
        }
        let in_init = program.in_init;
        if let Some(init) = self.inits.get_mut(&seat) {
            init.signal_or_retry(handle, in_init, Signal::CONT);
        }
    }

    /// `program` does not start, for `reason`: nothing is left of it.
    fn start_failed(&mut self, seat: SeatId, program: NewProgram, reason: String) {
        if let Some(init) = self.inits.get(&seat) {
            init.group.remove(program.id);
        }
        self.forget_new(&program);
        self.done = Some(Err(reason));
    }

    /// Deletes the log and the runtime folder of `program`, which does not run.
    fn forget_new(&self, program: &NewProgram) {
        let _ = fs::remove_file(&program.log);
        let _ = fs::remove_dir_all(&program.runtime);
    }

    /// Fails what is asked on `seat`, whose init has ended: its control group, which the init was not to
    /// answer, or what an init ended by force left unanswered.
    pub(super) fn fail_for_ended_init(&mut self, handle: &Sources, seat: SeatId) {
        let Some(Asked { step, limit, .. }) = self.asked.take_if(|asked| asked.seat == seat) else {
            return;
        };
        handle.remove(limit.1);
        let reason = "its seat's init has ended".to_owned();
        match step {
            Step::Init {
                reports, program, ..
            } => {
                handle.remove(reports);
                self.start_failed(seat, *program, reason);
            }
            Step::Group {
                readable,
                writable,
                program,
                ..
            } => {
                handle.remove(readable);
                handle.remove(writable);
                self.start_failed(seat, *program, reason);
            }
            Step::Program { program, .. } => self.start_failed(seat, *program, reason),
            Step::Signal { program, .. } => {
                self.done = Some(Err(cannot_be_signalled(program, &reason)));
            }
        }
    }

    /// Gives up what is asked, as Yuna stops: an init that starts is killed.
    pub fn abandon_asked(&mut self, handle: &Sources) {
        let Some(Asked { step, limit, .. }) = self.asked.take() else {
            return;
        };
        handle.remove(limit.1);
        match step {
            Step::Init { reports, .. } => handle.remove(reports),
            Step::Group {
                readable, writable, ..
            } => {
                handle.remove(readable);
                handle.remove(writable);
            }
            Step::Program { .. } | Step::Signal { .. } => {}
        }
        self.done = Some(Err("Yuna stops".to_owned()));
    }
}

fn cannot_be_signalled(id: u64, why: &str) -> String {
    format!("program {id} cannot be signalled: {why}")
}

/// The end of the pipe that a program writes its output to, and the one that Yuna reads.
pub(super) fn output_pipe() -> Result<(OwnedFd, OwnedFd), String> {
    pipe_with(PipeFlags::CLOEXEC)
        .map_err(|error| format!("its output's pipe cannot be created: {error}"))
}

/// The environment of a program as its init takes it.
pub(super) fn as_pairs(environment: BTreeMap<OsString, OsString>) -> Vec<(OsString, OsString)> {
    environment.into_iter().collect()
}

/// A log's file, made anew at `path`.
pub(super) fn new_log(path: &PathBuf) -> Result<File, String> {
    use std::os::unix::fs::OpenOptionsExt as _;
    File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|error| format!("its log cannot be created: {error}"))
}
