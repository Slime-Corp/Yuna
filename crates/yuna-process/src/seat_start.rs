//! The start of a seat's init: `yuna-init` run, its hello checked, and its readiness, namespaces made,
//! each taken as it comes. Nothing here waits: a [`SeatStart`] is advanced when its socket can be read,
//! until it gives the [`Seat`].

use std::fs;
use std::io;
use std::marker::PhantomData;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use rustix::net::{AddressFamily, SocketFlags, SocketType, socketpair};
use rustix::pipe::{PipeFlags, pipe_with};
use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open};

use crate::child::{Setup, spawn_part};
use crate::process::{kill, pid_of_pidfd, reap};
use crate::protocol::{self, HELLO, HELLO_PREFIX, Message, REPORT_MAX, Received};
use crate::seat::{Containment, INIT_EXECUTABLE, Made, PidOne, Seat, check_executable};
use crate::signals::PARENT_DEATH_SIGNAL;

/// How long a start is worth waiting for: its init's hello and its readiness, namespaces made. It is
/// generous, for a machine under load. The caller holds it to that, and says it with
/// [`SeatStart::too_late`].
pub const START_BOUND: Duration = Duration::from_secs(5);

/// How long an answer to a request is worth waiting for: a program's start, or a signal, which the
/// init's own walks bound at 2 s. The caller holds a request to it; an answer that comes later harms
/// nothing.
pub const ANSWER_BOUND: Duration = Duration::from_secs(5);

/// Why the kernel refused a seat's namespaces, once it has in this process: the kernel's answer,
/// which the process's later seats take without asking again.
static NAMESPACES_REFUSED: OnceLock<String> = OnceLock::new();

/// A seat whose init starts: advanced each time [`SeatStart::reports`] can be read. Dropped, its init is
/// killed. Its thread is the seat's, as [`Seat`] says.
pub struct SeatStart {
    init: PathBuf,
    /// How this try contains it.
    containment: Containment,
    /// Why the kernel refused the namespaces, when they were asked for and it did.
    refusal: Option<String>,
    socket: OwnedFd,
    life: OwnedFd,
    first: FirstProcess,
    buffer: Vec<u8>,
    _thread: PhantomData<*const ()>,
}

/// How far a start is, once advanced.
pub enum SeatStarting {
    /// Its init has not said all yet.
    Waiting(SeatStart),
    /// The kernel refused the namespaces: another init starts without them, on another
    /// [`SeatStart::reports`], to be watched in the place of the last.
    Again(SeatStart),
    /// It runs.
    Started(Seat),
}

/// The seat's first process while it starts, killed when dropped; none once it is the seat's.
///
/// Known by a pidfd from its start, never by its pid alone: the caller's reaping of every child may
/// take it at any time, and its pid be another's.
struct FirstProcess(Option<Known>);

struct Known {
    pidfd: OwnedFd,
    pid: i32,
    /// Whether it said its hello.
    greeted: bool,
}

impl Drop for FirstProcess {
    fn drop(&mut self) {
        if let Some(known) = self.0.take() {
            kill(&known.pidfd);
            let _ = reap(known.pidfd.as_fd());
        }
    }
}

/// `error` with the path of the init it is about.
fn of_init(init: &Path, error: &io::Error) -> io::Error {
    io::Error::new(
        error.kind(),
        format!("yuna-init at {}: {error}", init.display()),
    )
}

impl SeatStart {
    /// Starts the `yuna-init` at `init`, to contain its seat as `wanted`; in tree mode if the kernel
    /// refuses the namespaces, which [`Seat::containment`] and [`Seat::refusal`] then say. An init
    /// missing or that cannot run is refused now; one of another build, by [`SeatStart::advance`], each
    /// with its reason.
    ///
    /// The kernel's policy refusing the namespaces (EPERM, EACCES, EINVAL, ENOSYS) is remembered
    /// for the process's life: the next seats asked in namespace mode start in tree mode at
    /// once, with the same reason, and the refusal is logged once. A refusal that may not last,
    /// a limit reached (ENOSPC, EUSERS) or a fork refused for a moment (EAGAIN, ENOMEM), puts
    /// this seat alone in tree mode, with a warning: the next seat tries the namespaces again.
    pub fn begin(init: &Path, wanted: Containment) -> io::Result<SeatStart> {
        check_executable(INIT_EXECUTABLE, init)?;
        match (wanted, NAMESPACES_REFUSED.get()) {
            (Containment::Namespace, Some(refusal)) => {
                SeatStart::attempt(init, Containment::Tree, Some(refusal.clone()))
            }
            _ => SeatStart::attempt(init, wanted, None),
        }
    }

    /// Starts the init once, to contain its seat as `containment`.
    fn attempt(
        init: &Path,
        containment: Containment,
        refusal: Option<String>,
    ) -> io::Result<SeatStart> {
        let (socket, theirs) = socketpair(
            AddressFamily::UNIX,
            SocketType::SEQPACKET,
            SocketFlags::CLOEXEC,
            None,
        )?;
        let (life_read, life) = pipe_with(PipeFlags::CLOEXEC)?;
        let (death_signal, mode) = match containment {
            Containment::Namespace => (Signal::KILL, "namespace"),
            Containment::Tree => (PARENT_DEATH_SIGNAL, "tree"),
        };
        let mut child = spawn_part(
            init,
            "seat",
            &[theirs.as_fd(), life_read.as_fd()],
            &[mode],
            death_signal,
            Setup::LeaveYuna,
        )
        .map_err(|error| {
            let cannot = io::Error::new(error.kind(), format!("it cannot start: {error}"));
            of_init(init, &cannot)
        })?;
        let pid = Pid::from_child(&child);
        // Before anything can reap it.
        let pidfd = pidfd_open(pid, PidfdFlags::empty())
            .inspect_err(|_| {
                let _ = child.kill();
                let _ = child.wait();
            })
            .map_err(|error| of_init(init, &error.into()))?;
        let first = Known {
            pidfd,
            pid: pid.as_raw_nonzero().get(),
            greeted: false,
        };
        Ok(SeatStart {
            init: init.to_owned(),
            containment,
            refusal,
            socket,
            life,
            first: FirstProcess(Some(first)),
            buffer: vec![0; REPORT_MAX],
            _thread: PhantomData,
        })
    }

    /// The socket its init speaks on: readable when [`SeatStart::advance`] has something to take.
    pub fn reports(&self) -> BorrowedFd<'_> {
        self.socket.as_fd()
    }

    /// The error of a start that did not end within [`START_BOUND`].
    pub fn too_late(&self) -> io::Error {
        let error = io::Error::new(
            io::ErrorKind::TimedOut,
            format!(
                "{}: it did not come within {} s",
                self.awaited(),
                START_BOUND.as_secs()
            ),
        );
        of_init(&self.init, &error)
    }

    /// What its init is to say next.
    fn awaited(&self) -> &'static str {
        if self.greeted() {
            "its start"
        } else {
            "its hello"
        }
    }

    fn greeted(&self) -> bool {
        matches!(self.first.0, Some(Known { greeted: true, .. }))
    }

    /// Takes what its init said, without waiting. An init of another build, one that ended, or one
    /// that says what it should not is the error, and is killed.
    pub fn advance(mut self) -> io::Result<SeatStarting> {
        loop {
            let received =
                protocol::receive_record(self.socket.as_fd(), &mut self.buffer, REPORT_MAX);
            let (length, descriptors) = match received {
                Ok(Received::Record(length, descriptors)) => (length, descriptors),
                Ok(Received::Nothing) => return Ok(SeatStarting::Waiting(self)),
                Ok(Received::Closed) => {
                    let error = io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        format!("{}: it ended before it said it", self.awaited()),
                    );
                    return Err(of_init(&self.init, &error));
                }
                Err(error) => {
                    let error =
                        io::Error::new(error.kind(), format!("{}: {error}", self.awaited()));
                    return Err(of_init(&self.init, &error));
                }
            };
            if self.greeted() {
                return self.take_readiness(length, descriptors);
            }
            self.take_hello(length, descriptors)
                .map_err(|error| of_init(&self.init, &error))?;
        }
    }

    /// Its hello, which names its build, with a pidfd of the first process.
    fn take_hello(&mut self, length: usize, mut descriptors: Vec<OwnedFd>) -> io::Result<()> {
        let hello = &self.buffer[..length];
        if !hello.starts_with(HELLO_PREFIX.as_bytes()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "it is not yuna-init: its first message is not a hello",
            ));
        }
        if hello != HELLO.as_bytes() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "it is of another build, \"{}\", where Yuna is \"{HELLO}\": the two are built \
                     and installed together",
                    String::from_utf8_lossy(hello)
                ),
            ));
        }
        let (Some(first), true) = (descriptors.pop(), descriptors.is_empty()) else {
            return Err(protocol::malformed("a hello without its pidfd"));
        };
        // The pidfd must name the process Yuna started, never another one. Both name none once it was
        // reaped, which may come first: one that the kernel refuses the namespaces ends right after its
        // hello. Yuna's own is read last, so that a reaping between the two reads is not taken for
        // another process.
        let named = pid_of_pidfd(first.as_fd())?;
        let Some(known) = &mut self.first.0 else {
            return Err(protocol::malformed("its first process is not known"));
        };
        if named != Some(known.pid)
            && !(named.is_none() && pid_of_pidfd(known.pidfd.as_fd())?.is_none())
        {
            return Err(protocol::malformed(format!(
                "its hello's pidfd is not of the process Yuna started: {named:?}, where Yuna \
                 started {}",
                known.pid
            )));
        }
        known.greeted = true;
        Ok(())
    }

    /// Its readiness, or the namespaces' refusal, after which another init starts without them.
    fn take_readiness(
        mut self,
        length: usize,
        descriptors: Vec<OwnedFd>,
    ) -> io::Result<SeatStarting> {
        let named = |error: io::Error| of_init(&self.init, &error);
        let message = protocol::decode(&self.buffer[..length], &descriptors).map_err(named)?;
        let pid_one = match (message, self.containment) {
            (
                Message::Ready {
                    containment: Containment::Tree,
                },
                Containment::Tree,
            ) => None,
            (
                Message::Ready {
                    containment: Containment::Namespace,
                },
                Containment::Namespace,
            ) => Some(pid_one(descriptors).map_err(named)?),
            (Message::Refused { reason, lasting }, Containment::Namespace) => {
                note_refusal(&reason, lasting);
                // Dropped, this try's first process is killed: it ends by itself once it has said why.
                let again = SeatStart::attempt(&self.init, Containment::Tree, Some(reason))?;
                return Ok(SeatStarting::Again(again));
            }
            (message, _) => {
                let error = protocol::malformed(format!("{message:?} where its readiness belongs"));
                return Err(named(error));
            }
        };
        let Some(first) = self.first.0.take() else {
            return Err(named(protocol::malformed("its first process is not known")));
        };
        Ok(SeatStarting::Started(Seat::new(Made {
            init_path: self.init,
            containment: self.containment,
            refusal: self.refusal,
            socket: self.socket,
            life: self.life,
            first: first.pidfd,
            first_pid: first.pid,
            pid_one,
            buffer: self.buffer,
        })))
    }
}

/// The namespace's pid 1, whose pidfd came in `descriptors` with its readiness.
fn pid_one(descriptors: Vec<OwnedFd>) -> io::Result<PidOne> {
    let pidfd = descriptors
        .into_iter()
        .next()
        .ok_or_else(|| protocol::malformed("a namespace's readiness without its pidfd"))?;
    let pid = pid_of_pidfd(pidfd.as_fd())?.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "its pid 1 ended as it started",
        )
    })?;
    let namespace = fs::metadata(format!("/proc/{pid}/ns/pid"))
        .map(|metadata| (metadata.dev(), metadata.ino()))
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("its PID namespace cannot be read: {error}"),
            )
        })?;
    Ok(PidOne {
        pidfd,
        pid,
        namespace,
    })
}

/// Logs the kernel's refusal of the namespaces, and remembers one that lasts.
fn note_refusal(reason: &str, lasting: bool) {
    if !lasting {
        tracing::warn!(
            %reason,
            "a seat's namespaces could not be made for now: this seat runs in tree mode, the \
             next one tries them again"
        );
    } else if NAMESPACES_REFUSED.set(reason.to_owned()).is_ok() {
        tracing::warn!(
            %reason,
            "the kernel refuses a seat's namespaces: this process's seats run in tree mode, \
             without their own /proc, and an init killed at the same time as Yuna leaves its \
             programs running"
        );
    }
}

impl std::fmt::Debug for SeatStart {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SeatStart")
            .field("containment", &self.containment)
            .field("refusal", &self.refusal)
            .field("awaited", &self.awaited())
            .finish_non_exhaustive()
    }
}
