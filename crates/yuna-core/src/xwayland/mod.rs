//! XWayland: X11 programs on Yuna, one Xwayland, the seat's, started on demand, behind a cookie
//! ([ADR-0066](../../../../docs/adr/0066-yunas-own-x11-window-manager-on-x11rb.md),
//! [ADR-0067](../../../../docs/adr/0067-one-xwayland-per-seat-on-demand-behind-a-cookie.md),
//! [ADR-0068](../../../../docs/adr/0068-x11-windows-drawn-by-yuna-through-an-area-filter.md)).
//!
//! When XWayland is on ([`XwaylandConfig`]), the seat gets, with its Wayland socket, an X
//! display: a number, two listening sockets, a lock and a cookie (`display.rs`). Its files are in
//! `/tmp`, on a disk that may be slow: while Yuna serves, on the real clock, a thread makes them, and
//! another removes them when the seat closes ([`Task::X11Files`]). Yuna
//! watches the sockets; nothing runs until an X11 program connects. The display then goes
//! through three phases, all on Yuna's loop, none of them waiting:
//!
//! - **Watching**: the first connection starts Xwayland (`server.rs`) on the display's sockets,
//!   with a Wayland connection Yuna records as a client of the seat, at the client scale S, the
//!   largest of the seat's outputs then, fixed for that Xwayland's life. Yuna stops watching: the
//!   waiting program stays in the socket's backlog until Xwayland accepts it.
//! - **Serving**: once `-displayfd` gives the number, the manager connects and takes
//!   charge (`yuna-xwm`); once it owns `WM_S0`, Xwayland accepts the waiting program. A start
//!   that has not reached that point within [`START_TIMEOUT`] is ended. Xwayland ends itself
//!   [`XwaylandConfig::idle_seconds`] after its last X11 client leaves; it may also crash, be
//!   killed, or be ended by Yuna when its manager fails or stalls: when it has taken none of the
//!   commands Yuna owes it for [`MANAGER_STALL`], and still none [`STALL_RECHECK`] later, its Xwayland not at work
//!   meanwhile ([`LONGEST_ANSWER`]), or when they pass their bound (`yuna-xwm/src/owed.rs`). Its pidfd reaps it, or, in `yuna mcp`,
//!   the reaping of every child gives its status ([`Xwayland::child_reaped`]); its Wayland
//!   client goes, and the display is watched again.
//! - **Paused**: after starts that fail in a row, the display waits before it is watched again
//!   ([`pause_after`]); programs that connect meanwhile wait in the backlog.
//!
//! While it serves, its manager moves in turns that Yuna's loop gives it, when something it waits for came: what
//! it posts, what X11 windows do, is handled after each. Turns and events take a slice of each round
//! ([`MANAGER_SLICE`]). Yuna's state makes windows of the layout of them (`windows.rs`),
//! menus of its override-redirect windows (`menus.rs`), each paired with its Wayland surface
//! through xwayland-shell-v1 (`shell.rs`), and waits on their sync requests and pings
//! (`answers.rs`); what the state decides goes back to the manager as commands, at the round's
//! end ([`Xwayland::send_commands`]), and it takes them in a turn at once, unless it waits for X11's answer: then its
//! watchdog is armed, and only until it takes them, so that none stays armed at rest. The manager also carries the
//! seat's clipboard and primary selection between X11 and Wayland, both ways
//! (`yuna-xwm/src/bridge.rs`), Yuna's state deciding what the seat's Wayland selections are
//! (`selections.rs`). And it carries drags between them, both ways: XDND
//! (`yuna-xwm/src/xdnd.rs`), the seat's drags decided on Yuna's side (`drag_session.rs`, carried out by
//! `drags.rs`).
//!
//! Closing the seat ends its Xwayland and removes its display's files; so does the compositor when
//! it drops, which reaps the Xwayland within `REAP_BOUND`. At rest, before the first connection and after Xwayland exits, Yuna holds two
//! sockets and nothing else: no process, no timer.

mod answers;
mod display;
mod drag_session;
mod drags;
mod menus;
mod selections;
mod server;
mod shell;
mod windows;

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use rustix::io::Errno;
use rustix::process::{Pid, WaitStatus};
use yuna_clock::ClockMode;
use yuna_loop::{After, LoopHandle, Ready, Rearm, Received, SourceKey};
use yuna_process::{End, Work, find_program, kill, kill_and_reap, reap, work_of};
use yuna_types::SeatId;

use crate::clock::Deadline;
use crate::drawing::render::Device;
use crate::rest::{Source, Wake};
use crate::state::State;
use crate::tasks::{Task, TaskThread, spawn};
pub use answers::{X11_PING_TIMEOUT, X11_SYNC_TIMEOUT};
use display::{Display, ReserveError, Shortfall};
pub use display::{MAX_DISPLAYS, remove_displays_after_panic};
pub use drag_session::HeldPress;
pub(crate) use drags::{DRAG_ICON_ROLE, DragPick, X11DragSource};
pub(crate) use menus::ShownMenus;
pub use menus::{DrawnX11Menu, MAX_MENUS_PER_CLIENT, MAX_MENUS_PER_XWAYLAND};
pub(crate) use shell::{SURFACE_ROLE, shell_global};
pub(crate) use windows::{X11Client, X11Toplevel, X11Windows};
use yuna_xwm::{ManagerEvent, OverBound, Stop, X11Manager};

/// How long Xwayland waits, by default, once its last X11 client has left, before it ends:
/// `-terminate`'s delay, as KWin has it. A program started again within it finds Xwayland
/// running.
pub const IDLE_SECONDS: u32 = 10;

/// How long what needs a seat's X display waits for its files, before it goes without: they take
/// milliseconds, a second or two on a disk loaded far past its speed.
pub const DISPLAY_BOUND: Duration = Duration::from_secs(5);

/// How long a start may take, from the spawn to the manager owning `WM_S0`, before Yuna ends it
/// as failed: a start takes a fraction of a second, a few seconds on a loaded machine.
pub const START_TIMEOUT: Duration = Duration::from_secs(30);

/// How long an Xwayland that closed its manager's connection has to exit before Yuna ends it.
/// It closes it when it exits, its teardown taking milliseconds; an Xwayland still there after
/// it lost its manager otherwise, to another client's `KillClient`.
pub const MANAGER_GRACE: Duration = Duration::from_secs(5);

/// How long a manager may go without taking any of the commands Yuna owes it before Yuna takes it
/// as stalled and, after one more look [`STALL_RECHECK`] later, ends its Xwayland, as when it
/// fails, unless that one is at work ([`LONGEST_ANSWER`]): its X11 programs then start a new one.
/// A manager takes them in its next turn and between X11's events, once X11 answered what it asked, within milliseconds, within a second on a machine loaded far
/// past its cores; one that waits on an Xwayland stopped or hung never does.
pub const MANAGER_STALL: Duration = Duration::from_secs(10);

/// How long after a manager's watchdog first finds it stalled Yuna looks once more before it
/// ends its Xwayland. When Yuna's whole process was stopped (a debugger, `SIGSTOP`, a machine
/// swapping hard), the watchdog fires as soon as Yuna runs again, while Xwayland,
/// which runs again at the same moment, has not yet answered its manager: it does within
/// milliseconds, within a second on a machine loaded far past its cores, as [`MANAGER_STALL`]
/// counts. A manager that is stalled takes nothing in either.
pub const STALL_RECHECK: Duration = Duration::from_secs(1);

/// How long a manager may go without taking any command while its Xwayland is at work, used the processor between
/// two looks: it is slow, not hung, and to end it would end every X11 program of the seat. Thousands of windows opened
/// at once kept one at work for 17 s on a loaded machine. Past it, Xwayland is taken as one that never answers.
pub const LONGEST_ANSWER: Duration = Duration::from_secs(60);

/// How long Yuna gives turns to its managers and handles their events at a time, at most: as a round of its loop
/// begins, when a manager's time limit comes, and once commands went to them. A burst of
/// thousands, a program opening its windows, never keeps its loop from its clients for long.
/// Within it, the slice ends sooner, 1 ms before the earliest deadline armed when the round
/// began, a frame most often, on the real clock.
pub const MANAGER_SLICE: Duration = Duration::from_millis(8);

/// How long before the clock's next deadline a slice of the managers' events ends: the round
/// then reaches that deadline on time.
const SLICE_MARGIN: Duration = Duration::from_millis(1);

/// How many turns and events a slice holds on the manual clock, which real time never cuts: what a round
/// does there is the same however slow the machine. A burst past it goes on in the next rounds.
const MANUAL_SLICE: usize = 4_096;

/// What is left of the time that one round gives its managers.
struct Slice {
    /// When it ends, on the real clock.
    end: Option<Instant>,
    /// How many turns and events it still holds.
    left: usize,
}

impl Slice {
    /// This round's: it ends [`MANAGER_SLICE`] from now, or [`SLICE_MARGIN`] before the earliest deadline armed
    /// now, a frame most often, if that comes first. A deadline the events arm meanwhile, an idle output's refresh
    /// at once after a window opens, does not end it: a burst would otherwise go one event a frame. On the manual
    /// clock, whose deadlines are not real time, it is [`MANUAL_SLICE`].
    fn of_round(state: &State) -> Slice {
        if state.clock.mode() != ClockMode::Real {
            return Slice {
                end: None,
                left: MANUAL_SLICE,
            };
        }
        let until = state.clock.next_deadline().map(|deadline| {
            deadline
                .saturating_sub(state.clock.now())
                .saturating_sub(SLICE_MARGIN)
        });
        let longest = until.map_or(MANAGER_SLICE, |until| until.min(MANAGER_SLICE));
        Slice {
            end: Some(Instant::now() + longest),
            left: usize::MAX,
        }
    }

    /// Takes the room of a turn or of an event.
    fn take_one(&mut self) {
        self.left = self.left.saturating_sub(1);
    }

    fn is_over(&self) -> bool {
        self.left == 0 || self.end.is_some_and(|end| Instant::now() >= end)
    }
}

/// Takes from `posted`, in order, what it hands to `handle_event`, until `slice` is over: the rest waits for the next
/// rounds. One is handled at least, so that a backlog always moves. Returns how many were.
fn handle_within<T>(
    slice: &mut Slice,
    posted: &mut VecDeque<T>,
    mut handle_event: impl FnMut(T),
) -> usize {
    let mut handled = 0;
    while let Some(event) = posted.pop_front() {
        handle_event(event);
        handled += 1;
        slice.take_one();
        if slice.is_over() {
            break;
        }
    }
    handled
}

/// How long a failed start is remembered: the next failure within it is one more in a row.
pub const FAILURE_MEMORY: Duration = Duration::from_secs(60);

/// The pause after the second failure in a row, doubled at each further one up to
/// [`LONGEST_PAUSE`].
pub const FIRST_PAUSE: Duration = Duration::from_secs(1);

/// The longest pause between starts that fail.
pub const LONGEST_PAUSE: Duration = Duration::from_secs(30);

/// XWayland's settings in the compositor's [`Config`](crate::Config).
#[derive(Debug, Clone)]
pub struct XwaylandConfig {
    /// How long Xwayland stays once its last X11 client has gone, in whole seconds
    /// (`-terminate`); [`IDLE_SECONDS`] by default.
    pub idle_seconds: u32,
    /// The folders Xwayland is looked for in, as `PATH` lists them; Yuna's own `PATH` when none.
    pub search_path: Option<OsString>,
    /// The folder of the seat's Xauthority file, made by Yuna, when the compositor does not listen:
    /// the seat then gets a display from the start, without a Wayland socket. For tests. When it
    /// listens, the folder is beside its socket.
    pub display_folder: Option<PathBuf>,
    /// Told `true` as an X11 manager's turn starts, and `false` as it ends: a panic meanwhile is the manager's, which
    /// ends its Xwayland alone, though it runs on the state thread. For a panic hook that stops Yuna at a panic of
    /// its state; nothing by default.
    pub contain: fn(bool),
}

impl Default for XwaylandConfig {
    fn default() -> XwaylandConfig {
        XwaylandConfig {
            idle_seconds: IDLE_SECONDS,
            search_path: None,
            display_folder: None,
            contain: |_| {},
        }
    }
}

/// A seat's X display, as [`Compositor::x11_display`](crate::Compositor::x11_display) gives
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct X11Display {
    /// Its number.
    pub number: u32,
    /// Its Xauthority file, the cookie X11 programs give: `XAUTHORITY`.
    pub xauthority: PathBuf,
    /// The process id of its Xwayland, from its start until it is reaped; none at rest.
    pub server: Option<i32>,
}

impl X11Display {
    /// Its name, as `DISPLAY` gives it: `:<number>`.
    pub fn name(&self) -> String {
        format!(":{}", self.number)
    }
}

/// The folder of the Xauthority file of the seat whose Wayland socket is at `socket`: beside it,
/// named after it, `<socket>.x11`.
pub(crate) fn folder_beside(socket: &Path) -> PathBuf {
    let mut folder = socket.as_os_str().to_owned();
    folder.push(".x11");
    PathBuf::from(folder)
}

/// What the event loop's sources noted during a round, for [`Xwayland::handle_notes`]: the callbacks add to it.
type Notes = Rc<RefCell<Vec<Note>>>;

/// What one of the event loop's sources noted.
#[derive(Debug)]
enum Note {
    /// A seat's display is reserved, or cannot be; none when the thread that was to do it ended without
    /// a word.
    Reserved(SeatId, Option<Reserved>),
    /// A seat's display is not reserved after [`DISPLAY_BOUND`].
    ReservedLate(SeatId),
    /// A seat's socket has a connection waiting.
    Connection(SeatId),
    /// An Xwayland wrote its display number on `-displayfd`, or closed it without one.
    Displayed { server: u64, number: Option<u32> },
    /// Something that an Xwayland's manager waits for came.
    ManagerWoken { server: u64 },
    /// An Xwayland has not started, or not exited, in time.
    Overdue { server: u64 },
    /// An Xwayland's manager's watchdog came due: it may have taken no command for
    /// [`MANAGER_STALL`].
    Stalled { server: u64 },
    /// An Xwayland has ended, and was reaped.
    Exited { server: u64, end: End },
    /// A seat's pause after failed starts has ended.
    PauseEnded(SeatId),
}

/// A display reserved, with what `/tmp` could not hold, or why there is none.
type Reserved = Result<(Display, Shortfall), ReserveError>;

/// Where a display's files are made and removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FilesWork {
    /// Where it is asked: before Yuna serves anyone, and on the manual clock, whose rounds are the same
    /// at each run.
    InPlace,
    /// On a thread of their own.
    OnAThread,
}

/// A display that its thread reserves.
#[derive(Debug)]
struct Reserving {
    seat: SeatId,
    thread: TaskThread,
    /// Its channel's source.
    answer: SourceKey,
    /// The timer of [`DISPLAY_BOUND`]; none once it came, or once the seat closed: nothing waits for the
    /// display any more.
    limit: Option<SourceKey>,
    /// Whether the seat closed since: the display goes as soon as it comes.
    unwanted: bool,
}

/// XWayland in a compositor: Xwayland's program, each seat's display, and each Xwayland that
/// runs or ends.
#[derive(Debug)]
pub(crate) struct Xwayland {
    program: PathBuf,
    idle_seconds: u32,
    /// [`XwaylandConfig::contain`].
    contain: fn(bool),
    /// Whether Xwayland draws on the CPU alone, without GLX: when Yuna draws on llvmpipe
    /// (`server.rs`).
    software: bool,
    /// The seat's display, once it is there.
    seat: Option<SeatDisplay>,
    /// The seat's display, while it is not there yet.
    reserving: Option<Reserving>,
    /// The threads that remove displays' files: one a seat closed, joined when Yuna stops.
    removing: Vec<TaskThread>,
    /// Every Xwayland from its start until it is reaped, by its id; ids are never reused.
    servers: HashMap<u64, XServer>,
    next_server: u64,
    /// What the event loop's sources noted since the last round.
    notes: Notes,
    /// What the managers posted and Yuna has not handled yet, in order, each with its Xwayland.
    posted: VecDeque<(u64, ManagerEvent)>,
    /// Xwaylands ended whose end the event loop could not watch: each is reaped at a round that finds it gone.
    unwatched: Vec<OwnedFd>,
    /// Whether `/tmp`'s refusal of a lock or a file socket was said: once.
    tmp_logged: bool,
}

/// A seat's display and where it stands.
#[derive(Debug)]
struct SeatDisplay {
    seat: SeatId,
    display: Display,
    /// The sources that watch its sockets.
    watchers: Vec<SourceKey>,
    phase: Phase,
    /// The starts that failed in a row, and when the last one did.
    failures: u32,
    last_failure: Option<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Its sockets are watched for a first connection.
    Watching,
    /// Its sockets wait, after failed starts, until this timer fires.
    Paused(SourceKey),
    /// This Xwayland serves it.
    Serving(u64),
}

/// An Xwayland, from its start until it is reaped.
#[derive(Debug)]
struct XServer {
    seat: SeatId,
    pid: Pid,
    /// Signals it; the event loop watches another descriptor of it, which reaps it.
    pidfd: OwnedFd,
    /// The client scale its Wayland connection got, S, fixed for its life (ADR-0068).
    scale: f64,
    started: Instant,
    /// Whether its manager owns `WM_S0`: X11 clients are let in.
    ready: bool,
    /// Its `-wm` connection, until `-displayfd` says it is ready and the manager takes it.
    wm: Option<UnixStream>,
    /// Until it stops.
    manager: Option<X11Manager>,
    /// Whether its manager wants a turn.
    wants_a_turn: bool,
    /// Its manager's earliest time limit, as Yuna's clock was last given it. Kept once it came: a manager that waits
    /// for X11 still says it, and it is not armed again.
    limit: Option<Duration>,
    /// Its manager's source.
    sources: Vec<SourceKey>,
    notes: Notes,
    /// The timer that ends it if it does not start, or exit, in time.
    overdue: Option<SourceKey>,
    /// The timer that checks, while its manager owes commands, that it
    /// takes them within [`MANAGER_STALL`].
    watchdog: Option<SourceKey>,
    /// What its watchdog saw once it found its manager stalled: it is ended if nothing moved
    /// [`STALL_RECHECK`] later.
    stall_suspected: Option<Suspicion>,
}

/// What a manager's watchdog saw of a stall.
#[derive(Debug, Clone, Copy)]
struct Suspicion {
    /// When the oldest command the manager owed was sent.
    since: Instant,
    /// What its Xwayland had worked by then; none when the kernel does not tell.
    work: Option<Work>,
}

impl Suspicion {
    /// Whether this one, seen `now`, asks for another look rather than for Xwayland's end: it is the first of that
    /// stall, or Xwayland worked since `before`, the stall not [`LONGEST_ANSWER`] old yet.
    fn asks_another_look(self, before: Option<Suspicion>, now: Instant) -> bool {
        let Some(before) = before.filter(|before| before.since == self.since) else {
            return true;
        };
        self.is_at_work_since(before) && now.saturating_duration_since(self.since) < LONGEST_ANSWER
    }

    /// Whether its Xwayland worked since `before`.
    fn is_at_work_since(self, before: Suspicion) -> bool {
        match (self.work, before.work) {
            (Some(work), Some(earlier)) => work.went_on_since(earlier),
            _ => false,
        }
    }
}

impl XServer {
    /// Ends it: SIGKILL, its sources but its pidfd's removed, its manager let go. Its pidfd's
    /// source reaps it, and its exit is handled then.
    fn end(&mut self, handle: &LoopHandle<State>) {
        kill(&self.pidfd);
        self.release(handle);
    }

    /// Removes its sources but its pidfd's, and lets its manager go.
    fn release(&mut self, handle: &LoopHandle<State>) {
        let timers = self.overdue.take().into_iter().chain(self.watchdog.take());
        for token in self.sources.drain(..).chain(timers) {
            handle.remove(token);
        }
        self.manager = None;
        self.wm = None;
    }

    /// Arms its watchdog at `due`, replacing the one armed.
    fn arm_watchdog(&mut self, id: u64, due: Instant, handle: &LoopHandle<State>) {
        if let Some(token) = self.watchdog.take() {
            handle.remove(token);
        }
        let notes = self.notes.clone();
        let armed = handle.timer(
            Wake::of_seat(Source::XwaylandTimeout, self.seat),
            due.saturating_duration_since(Instant::now()),
            move |_| {
                notes.borrow_mut().push(Note::Stalled { server: id });
                Rearm::Never
            },
        );
        match armed {
            Ok(token) => self.watchdog = Some(token),
            Err(error) => {
                tracing::warn!(%error, "a manager's watchdog cannot be armed");
            }
        }
    }

    /// Disarms its watchdog, and forgets a stall it suspected: its manager owes nothing it
    /// waited on.
    fn disarm_watchdog(&mut self, handle: &LoopHandle<State>) {
        self.stall_suspected = None;
        if let Some(token) = self.watchdog.take() {
            handle.remove(token);
        }
    }

    /// Arms the timer that ends it after `delay`, replacing the one armed.
    fn arm_overdue(&mut self, id: u64, delay: Duration, handle: &LoopHandle<State>) {
        if let Some(token) = self.overdue.take() {
            handle.remove(token);
        }
        let notes = self.notes.clone();
        let armed = handle.timer(
            Wake::of_seat(Source::XwaylandTimeout, self.seat),
            delay,
            move |_| {
                notes.borrow_mut().push(Note::Overdue { server: id });
                Rearm::Never
            },
        );
        match armed {
            Ok(token) => self.overdue = Some(token),
            Err(error) => tracing::warn!(%error, "Xwayland's timer cannot be armed"),
        }
    }
}

impl Xwayland {
    /// XWayland as `config` asks, for a compositor drawing on `device`, Xwayland found on its
    /// search path; none when it is not there, which is said: X11 programs then get no display.
    pub(crate) fn new(config: &XwaylandConfig, device: &Device) -> Option<Xwayland> {
        let search_path = config
            .search_path
            .clone()
            .or_else(|| std::env::var_os("PATH"))
            .unwrap_or_default();
        let Some(program) = find_program("Xwayland", &search_path) else {
            tracing::warn!("Xwayland is not on PATH: X11 programs get no display");
            return None;
        };
        Some(Xwayland {
            program,
            idle_seconds: config.idle_seconds,
            contain: config.contain,
            software: *device == Device::Software,
            seat: None,
            reserving: None,
            removing: Vec::new(),
            servers: HashMap::new(),
            next_server: 1,
            notes: Notes::default(),
            posted: VecDeque::new(),
            unwatched: Vec::new(),
            tmp_logged: false,
        })
    }

    /// Gives `seat` an X display, its Xauthority file in `folder`, and watches its sockets. A
    /// display that cannot be made is logged, and the seat goes without: X11 programs never stop
    /// a seat
    /// ([ADR-0080](../../../../docs/adr/0080-what-survives-a-failure-and-yunas-own-panics.md)).
    ///
    /// On a thread, the display is there once the thread is done: until then [`Xwayland::is_reserving`]
    /// says so.
    pub(crate) fn add_seat(
        &mut self,
        seat: SeatId,
        folder: &Path,
        work: FilesWork,
        handle: &LoopHandle<State>,
    ) {
        if work == FilesWork::OnAThread {
            match reserve_on_a_thread(seat, folder.to_owned(), &self.notes, handle) {
                Ok(reserving) => {
                    self.reserving = Some(reserving);
                    return;
                }
                Err(error) => {
                    tracing::warn!(%error, "an X display's files are made on Yuna's own thread");
                }
            }
        }
        self.reserved(seat, Display::reserve(folder), handle);
    }

    /// Whether the seat's display is being made, and is worth waiting for.
    pub(crate) fn is_reserving(&self) -> bool {
        self.reserving
            .as_ref()
            .is_some_and(|reserving| reserving.limit.is_some())
    }

    /// Takes what `seat`'s thread did: a display that a seat closed since does not want goes at once.
    fn take_reserved(
        &mut self,
        seat: SeatId,
        reserved: Option<Reserved>,
        handle: &LoopHandle<State>,
    ) {
        let Some(reserving) = self.reserving.take_if(|reserving| reserving.seat == seat) else {
            return;
        };
        handle.remove(reserving.answer);
        if let Some(limit) = reserving.limit {
            handle.remove(limit);
        }
        if reserving.unwanted {
            self.removing.push(reserving.thread);
            if let Some(Ok((display, _))) = reserved {
                self.remove_files(display, FilesWork::OnAThread);
            }
            return;
        }
        match reserved {
            Some(reserved) => self.reserved(seat, reserved, handle),
            None => tracing::warn!(seat = seat.0, "no X display for a seat: its thread ended"),
        }
    }

    /// `seat`'s display is late: what waits for it goes without. It is taken all the same once it comes.
    fn reserved_late(&mut self, seat: SeatId) {
        if let Some(reserving) = self
            .reserving
            .as_mut()
            .filter(|reserving| reserving.seat == seat)
        {
            reserving.limit = None;
            tracing::warn!(
                seat = seat.0,
                "/tmp does not answer: a seat's programs start without an X display"
            );
        }
    }

    /// Gives `seat` the display `reserved`, and watches its sockets.
    fn reserved(&mut self, seat: SeatId, reserved: Reserved, handle: &LoopHandle<State>) {
        let (display, shortfall) = match reserved {
            Ok(reserved) => reserved,
            Err(error) => {
                tracing::warn!(%error, seat = seat.0, "no X display for a seat");
                return;
            }
        };
        if let Some(error) = shortfall.tmp
            && !std::mem::replace(&mut self.tmp_logged, true)
        {
            tracing::warn!(
                %error,
                "/tmp holds no X11 lock or file socket: X11 programs reach Yuna's displays \
                 through their abstract sockets alone"
            );
        }
        let mut watchers = Vec::new();
        for socket in display.sockets() {
            match watch(socket, seat, &self.notes, handle) {
                Ok(token) => watchers.push(token),
                Err(error) => {
                    tracing::warn!(%error, seat = seat.0, "no X display for a seat");
                    for token in watchers {
                        handle.remove(token);
                    }
                    return;
                }
            }
        }
        let number = display.number;
        tracing::info!(seat = seat.0, display = number, "X display reserved");
        self.seat = Some(SeatDisplay {
            seat,
            display,
            watchers,
            phase: Phase::Watching,
            failures: 0,
            last_failure: None,
        });
    }

    /// Takes `seat`'s display away: ends its Xwayland, stops watching its sockets, and removes
    /// its files.
    pub(crate) fn remove_seat(
        &mut self,
        seat: SeatId,
        work: FilesWork,
        handle: &LoopHandle<State>,
    ) {
        if let Some(reserving) = self
            .reserving
            .as_mut()
            .filter(|reserving| reserving.seat == seat)
        {
            // Its display is taken when it comes, so that this thread never removes its files.
            reserving.unwanted = true;
            if let Some(limit) = reserving.limit.take() {
                handle.remove(limit);
            }
        }
        let Some(removed) = self.seat.take_if(|it| it.seat == seat) else {
            return;
        };
        for &token in &removed.watchers {
            handle.remove(token);
        }
        match removed.phase {
            Phase::Watching => {}
            Phase::Paused(timer) => handle.remove(timer),
            Phase::Serving(id) => {
                if let Some(server) = self.servers.get_mut(&id) {
                    server.end(handle);
                }
            }
        }
        tracing::info!(
            seat = seat.0,
            display = removed.display.number,
            "X display removed"
        );
        self.remove_files(removed.display, work);
    }

    /// Removes the files of `display`, which nothing uses any more.
    fn remove_files(&mut self, display: Display, work: FilesWork) {
        if work == FilesWork::OnAThread {
            // Refused a thread, the work is dropped here, the display with it.
            match spawn(Task::X11Files, move || drop(display)) {
                Ok(thread) => self.removing.push(thread),
                Err(error) => {
                    tracing::warn!(%error, "an X display's files are removed on Yuna's own thread");
                }
            }
        }
    }

    /// `seat`'s display, while it has one.
    pub(crate) fn display(&self, seat: SeatId) -> Option<X11Display> {
        let seat_display = self.seat.as_ref().filter(|it| it.seat == seat)?;
        let server = match seat_display.phase {
            Phase::Serving(id) => self
                .servers
                .get(&id)
                .map(|server| server.pid.as_raw_nonzero().get()),
            Phase::Watching | Phase::Paused(_) => None,
        };
        Some(X11Display {
            number: seat_display.display.number,
            xauthority: seat_display.display.xauthority.path.clone(),
            server,
        })
    }

    /// Acts on what the event loop's sources noted, in order: starts, readiness, ends. Then gives the managers their
    /// turns and handles what they posted, for a slice of the round ([`Slice`]): what is left waits
    /// for the next rounds, which come at once ([`Xwayland::has_backlog`]), so that the deadlines due between, the
    /// frames first, run on time. A manager without a turn reads nothing, and X11's own buffers hold what comes.
    pub(crate) fn handle_notes(&mut self, state: &mut State, handle: &LoopHandle<State>) {
        let slice = Slice::of_round(state);
        self.unwatched.retain(|pidfd| reap(pidfd.as_fd()).is_none());
        let notes = self.notes.take();
        for note in notes {
            match note {
                Note::Reserved(seat, reserved) => self.take_reserved(seat, reserved, handle),
                Note::ReservedLate(seat) => self.reserved_late(seat),
                Note::Connection(seat) => self.start(seat, state, handle),
                Note::Displayed { server, number } => self.displayed(server, number, state, handle),
                Note::ManagerWoken { server } => {
                    if let Some(xserver) = self.servers.get_mut(&server) {
                        xserver.wants_a_turn = true;
                    }
                }
                Note::Overdue { server } => self.overdue(server, handle),
                Note::Stalled { server } => self.stalled(server, handle),
                Note::Exited { server, end } => self.exited(server, end, state, handle),
                Note::PauseEnded(seat) => self.watch(seat, handle),
            }
        }
        self.move_managers(slice, state, handle);
    }

    /// The time limit of `seat`'s manager came, on Yuna's clock: it has a turn at that time.
    pub(crate) fn limit_came(
        &mut self,
        seat: SeatId,
        state: &mut State,
        handle: &LoopHandle<State>,
    ) {
        for xserver in self.servers.values_mut() {
            if xserver.seat == seat {
                xserver.wants_a_turn = true;
            }
        }
        self.move_managers(Slice::of_round(state), state, handle);
    }

    /// Gives a turn to each manager that wants one, and handles what it posted, again and again until none wants
    /// one or `slice` is over. An event or a turn at least, so that each round moves them.
    fn move_managers(&mut self, mut slice: Slice, state: &mut State, handle: &LoopHandle<State>) {
        let mut moved = false;
        loop {
            let mut posted = std::mem::take(&mut self.posted);
            let handled = handle_within(&mut slice, &mut posted, |(id, event)| {
                self.manager_event(id, event, state, handle);
            });
            let is_backlog = !posted.is_empty();
            self.posted = posted;
            moved |= handled > 0;
            if is_backlog || moved && slice.is_over() || !self.give_turns(state.clock.now()) {
                break;
            }
            slice.take_one();
            moved = true;
        }
        self.follow_limits(state);
        self.watch_managers(handle);
    }

    /// Gives a turn, at `now` on Yuna's clock, to each manager that wants one. Whether any did.
    fn give_turns(&mut self, now: Duration) -> bool {
        let mut any = false;
        for (&id, xserver) in &mut self.servers {
            let Some(manager) = xserver.manager.as_mut().filter(|_| xserver.wants_a_turn) else {
                continue;
            };
            let (posted, goes_on) = manager.advance(now, self.contain);
            xserver.wants_a_turn = goes_on;
            self.posted
                .extend(posted.into_iter().map(|event| (id, event)));
            any = true;
        }
        any
    }

    /// Has Yuna's clock give each manager a turn at its earliest time limit, once: one that waits for X11 then looks
    /// at it once X11 answers. A limit already passed stays armed, or is: its turn comes in this round, or in the
    /// next, at once.
    fn follow_limits(&mut self, state: &mut State) {
        for xserver in self.servers.values_mut() {
            let limit = xserver.manager.as_ref().and_then(X11Manager::limit);
            if limit == xserver.limit {
                continue;
            }
            xserver.limit = limit;
            let deadline = Deadline::X11Manager(xserver.seat);
            state.clock.disarm(deadline);
            if let Some(limit) = limit {
                state.clock.arm(deadline, limit);
            }
        }
    }

    /// Arms the watchdog of each manager that owes commands, and disarms the others', so that none stays armed at
    /// rest.
    fn watch_managers(&mut self, handle: &LoopHandle<State>) {
        for (&id, xserver) in &mut self.servers {
            match xserver.manager.as_ref().and_then(X11Manager::owes_since) {
                Some(since) => {
                    if xserver.watchdog.is_none() {
                        xserver.arm_watchdog(id, since + MANAGER_STALL, handle);
                    }
                }
                None => xserver.disarm_watchdog(handle),
            }
        }
    }

    /// Manager `id`'s watchdog came due: if it has taken none of Yuna's commands for
    /// [`MANAGER_STALL`], it is stalled; it is looked at once more
    /// [`STALL_RECHECK`] later, and if it still owes the same oldest command, its Xwayland ends
    /// as when it fails, unless it is at work ([`LONGEST_ANSWER`]): it is then looked at again as much later. If the
    /// manager took some since, its watchdog counts from the oldest it owes now.
    fn stalled(&mut self, id: u64, handle: &LoopHandle<State>) {
        let Some(xserver) = self.servers.get_mut(&id) else {
            return;
        };
        xserver.watchdog = None;
        let Some(since) = xserver.manager.as_ref().and_then(X11Manager::owes_since) else {
            return;
        };
        let now = Instant::now();
        let due = since + MANAGER_STALL;
        if now < due {
            xserver.arm_watchdog(id, due, handle);
            return;
        }
        let seen = Suspicion {
            since,
            work: work_of(xserver.pid),
        };
        let before = xserver.stall_suspected.replace(seen);
        if seen.asks_another_look(before, now) {
            if before.is_none_or(|before| before.since != since) {
                tracing::info!(
                    seat = xserver.seat.0,
                    owed_for = ?since.elapsed(),
                    "Xwayland is slow to answer its manager: it is looked at again until it does"
                );
            }
            xserver.arm_watchdog(id, now + STALL_RECHECK, handle);
            return;
        }
        tracing::warn!(
            seat = xserver.seat.0,
            owed_for = ?since.elapsed(),
            at_work = before.is_some_and(|before| seen.is_at_work_since(before)),
            "Xwayland's manager takes none of Yuna's commands: it is stalled, and Xwayland ends"
        );
        xserver.end(handle);
    }

    /// Whether something waits from an earlier round, noted, posted or a manager's turn: the loop must not sleep.
    pub(crate) fn has_backlog(&self) -> bool {
        !self.notes.borrow().is_empty()
            || !self.posted.is_empty()
            || self
                .servers
                .values()
                .any(|xserver| xserver.wants_a_turn && xserver.manager.is_some())
    }

    /// The process Yuna runs in reaped its child `pid`, which ended with `status`: if it was
    /// an Xwayland, its end is noted, before the end its pidfd, finding it reaped, will note
    /// unknown, and that second note finds it gone already.
    pub(crate) fn child_reaped(&self, pid: Pid, status: WaitStatus) {
        let Some(end) = End::of(status) else {
            return;
        };
        if let Some((&id, _)) = self.servers.iter().find(|(_, xserver)| xserver.pid == pid) {
            self.notes
                .borrow_mut()
                .push(Note::Exited { server: id, end });
        }
    }

    /// Starts Xwayland for `seat`, whose socket has a connection waiting, if it is watched. On the
    /// state thread, as every process Yuna starts
    /// ([ADR-0174](../../../../docs/adr/0174-agents-programs-in-a-namespace-per-seat-its-init-yuna-init.md)):
    /// Xwayland's parent-death signal follows the thread that starts it, which lives as long as
    /// Yuna.
    fn start(&mut self, seat: SeatId, state: &mut State, handle: &LoopHandle<State>) {
        let Some(seat_display) = self.seat.as_mut().filter(|it| it.seat == seat) else {
            return;
        };
        if seat_display.phase != Phase::Watching {
            return;
        }
        // Xwayland accepts on them from now on; Yuna would only wake for nothing.
        for &token in &seat_display.watchers {
            if let Err(error) = handle.disable(token) {
                tracing::warn!(%error, "an X11 socket cannot stop being watched");
            }
        }
        let scale = largest_scale(state, seat);
        let spawned = match server::spawn(
            &self.program,
            &seat_display.display,
            self.idle_seconds,
            self.software,
        ) {
            Ok(spawned) => spawned,
            Err(error) => {
                tracing::warn!(%error, seat = seat.0, "Xwayland cannot start");
                self.after_server(seat, true, handle);
                return;
            }
        };
        let id = self.next_server;
        self.next_server += 1;
        if let Err(error) = reap_on_exit(&spawned.pidfd, id, seat, &self.notes, handle) {
            tracing::warn!(%error, seat = seat.0, "Xwayland cannot be watched: it ends");
            kill(&spawned.pidfd);
            self.unwatched.push(spawned.pidfd);
            self.after_server(seat, true, handle);
            return;
        }
        seat_display.phase = Phase::Serving(id);
        let number = seat_display.display.number;
        let mut xserver = XServer {
            seat,
            pid: spawned.pid,
            pidfd: spawned.pidfd,
            scale,
            started: Instant::now(),
            ready: false,
            wm: Some(spawned.wm),
            manager: None,
            wants_a_turn: false,
            limit: None,
            sources: Vec::new(),
            notes: self.notes.clone(),
            overdue: None,
            watchdog: None,
            stall_suspected: None,
        };
        tracing::info!(
            seat = seat.0,
            display = number,
            pid = spawned.pid.as_raw_nonzero().get(),
            scale,
            "Xwayland started"
        );
        xserver.arm_overdue(id, START_TIMEOUT, handle);
        state.x11_server_started(id, seat, scale);
        let connected = state
            .insert_xwayland_client(
                spawned.wayland,
                scale,
                id,
                spawned.pid.as_raw_nonzero().get(),
            )
            .map_err(|error| error.to_string())
            .and_then(|()| watch_displayfd(spawned.displayfd, id, seat, &self.notes, handle));
        if let Err(reason) = connected {
            tracing::warn!(%reason, seat = seat.0, "Xwayland cannot start: it ends");
            xserver.end(handle);
        }
        self.servers.insert(id, xserver);
    }

    /// Xwayland `id` wrote its display number, or closed `-displayfd` without one: its manager
    /// starts, on Yuna's clock, or it ends.
    fn displayed(
        &mut self,
        id: u64,
        number: Option<u32>,
        state: &State,
        handle: &LoopHandle<State>,
    ) {
        let Some(xserver) = self.servers.get_mut(&id) else {
            return;
        };
        let Some(number) = number else {
            tracing::warn!(
                seat = xserver.seat.0,
                "Xwayland closed -displayfd without a display number: it ends"
            );
            xserver.end(handle);
            return;
        };
        let Some(wm) = xserver.wm.take() else {
            return;
        };
        tracing::debug!(
            seat = xserver.seat.0,
            display = number,
            "Xwayland is ready for its manager"
        );
        let seat = xserver.seat;
        let started = X11Manager::new(wm, xserver.scale, state.clock.now()).and_then(|manager| {
            let source = watch_manager(manager.wakes()?, id, seat, &xserver.notes, handle)?;
            Ok((manager, source))
        });
        match started {
            Ok((manager, source)) => {
                xserver.sources.push(source);
                xserver.manager = Some(manager);
                xserver.wants_a_turn = true;
            }
            Err(error) => {
                tracing::warn!(%error, seat = xserver.seat.0, "Xwayland cannot start: it ends");
                xserver.end(handle);
            }
        }
    }

    /// What manager `id` posted: its start and its end are this module's; what its windows do
    /// goes to the state (`windows.rs`).
    fn manager_event(
        &mut self,
        id: u64,
        event: ManagerEvent,
        state: &mut State,
        handle: &LoopHandle<State>,
    ) {
        let Some(xserver) = self.servers.get_mut(&id) else {
            return;
        };
        match event {
            ManagerEvent::Ready => {
                xserver.ready = true;
                if let Some(token) = xserver.overdue.take() {
                    handle.remove(token);
                }
                tracing::info!(
                    seat = xserver.seat.0,
                    took_ms = xserver.started.elapsed().as_millis(),
                    "Xwayland ready"
                );
                state.x11_selections_ready(id);
            }
            ManagerEvent::Stopped(stop) => {
                xserver.manager = None;
                // Nothing would take its wakes any more: one still there would wake the loop again and again.
                for source in xserver.sources.drain(..) {
                    handle.remove(source);
                }
                match stop {
                    Stop::Closed => xserver.arm_overdue(id, MANAGER_GRACE, handle),
                    Stop::Panicked => {
                        tracing::error!(
                            seat = xserver.seat.0,
                            "Xwayland's manager panicked: Xwayland ends"
                        );
                        xserver.end(handle);
                    }
                    Stop::Failed(reason) => {
                        tracing::warn!(
                            %reason,
                            seat = xserver.seat.0,
                            "Xwayland's manager failed: Xwayland ends"
                        );
                        xserver.end(handle);
                    }
                }
            }
            event => state.x11_event(id, event),
        }
    }

    /// Passes the commands the state left for the managers to each, in order, at the round's end, so that the state never
    /// holds a manager, whose life is its Xwayland's. Each that got some has a turn at once, up to what a
    /// round's slice allows, unless it is in the middle of others: what it posts waits for the next round, which comes
    /// at once. A command for an Xwayland whose manager is gone is dropped. A manager owed more than its bound is taken
    /// as stalled: its Xwayland ends, as when its manager fails.
    pub(crate) fn send_commands(&mut self, state: &mut State, handle: &LoopHandle<State>) {
        state.x11_selection_commands();
        state.x11_drag_commands();
        let now = state.clock.now();
        let mut given = Vec::new();
        for (id, command) in state.x11.take_outbox() {
            let Some(xserver) = self.servers.get_mut(&id) else {
                continue;
            };
            let Some(manager) = &xserver.manager else {
                continue;
            };
            match manager.send(command, now) {
                Ok(()) if xserver.wants_a_turn || given.contains(&id) => {}
                Ok(()) => given.push(id),
                Err(OverBound { bound }) => {
                    tracing::warn!(
                        seat = xserver.seat.0,
                        bound,
                        "Xwayland's manager is owed more commands than its bound: it is \
                         stalled, and Xwayland ends"
                    );
                    xserver.end(handle);
                }
            }
        }
        if given.is_empty() {
            return;
        }
        for id in &given {
            if let Some(xserver) = self.servers.get_mut(id) {
                xserver.wants_a_turn = true;
            }
        }
        let mut slice = Slice::of_round(state);
        while self.give_turns(now) && !slice.is_over() {
            slice.take_one();
        }
        self.follow_limits(state);
        self.watch_managers(handle);
    }

    fn overdue(&mut self, id: u64, handle: &LoopHandle<State>) {
        let Some(xserver) = self.servers.get_mut(&id) else {
            return;
        };
        xserver.overdue = None;
        if xserver.ready {
            tracing::warn!(
                seat = xserver.seat.0,
                "Xwayland outlived its manager: it ends"
            );
        } else {
            tracing::warn!(
                seat = xserver.seat.0,
                timeout = ?START_TIMEOUT,
                "Xwayland did not start in time: it ends"
            );
        }
        xserver.end(handle);
    }

    /// Xwayland `id` has ended and been reaped: its seat's display is watched again, or pauses
    /// after starts that failed in a row.
    fn exited(&mut self, id: u64, end: End, state: &mut State, handle: &LoopHandle<State>) {
        let Some(mut xserver) = self.servers.remove(&id) else {
            return;
        };
        xserver.release(handle);
        if xserver.limit.is_some() {
            state.clock.disarm(Deadline::X11Manager(xserver.seat));
        }
        state.x11_server_gone(id);
        // `-terminate` exits with 0. An end unknown comes from a pidfd that found its process
        // reaped by another, which gave its status first (`child_reaped`): it is known only to be
        // after its start.
        let failed = !xserver.ready || !matches!(end, End::Exited(0) | End::Unknown);
        let seat = xserver.seat;
        if failed {
            tracing::warn!(seat = seat.0, ?end, ready = xserver.ready, "Xwayland ended");
        } else {
            tracing::info!(seat = seat.0, ?end, "Xwayland stopped");
        }
        let serving = self
            .seat
            .as_ref()
            .is_some_and(|it| it.seat == seat && it.phase == Phase::Serving(id));
        if serving {
            self.after_server(seat, failed, handle);
        }
    }

    /// Once `seat`'s Xwayland has ended, or failed to start: counts a failure in a row, then
    /// watches the display again, at once or after a pause.
    fn after_server(&mut self, seat: SeatId, failed: bool, handle: &LoopHandle<State>) {
        let Some(seat_display) = self.seat.as_mut().filter(|it| it.seat == seat) else {
            return;
        };
        let now = Instant::now();
        if failed {
            let in_a_row = seat_display
                .last_failure
                .is_some_and(|at| now.duration_since(at) < FAILURE_MEMORY);
            seat_display.failures = if in_a_row {
                seat_display.failures + 1
            } else {
                1
            };
            seat_display.last_failure = Some(now);
        } else {
            seat_display.failures = 0;
        }
        let Some(pause) = pause_after(seat_display.failures) else {
            self.watch(seat, handle);
            return;
        };
        if pause >= LONGEST_PAUSE {
            // Xwayland fails before it can serve anyone: the connections waiting since would
            // start it again at each pause's end, for ever. Their programs gave up long ago.
            seat_display.display.refuse_waiting();
        }
        tracing::warn!(
            seat = seat.0,
            failures = seat_display.failures,
            ?pause,
            "Xwayland failed in a row: its X11 programs wait"
        );
        let notes = self.notes.clone();
        let armed = handle.timer(
            Wake::of_seat(Source::XwaylandPause, seat),
            pause,
            move |_| {
                notes.borrow_mut().push(Note::PauseEnded(seat));
                Rearm::Never
            },
        );
        match armed {
            Ok(timer) => seat_display.phase = Phase::Paused(timer),
            // Without a timer, at once rather than never.
            Err(_) => self.watch(seat, handle),
        }
    }

    /// Watches `seat`'s sockets again for a connection.
    fn watch(&mut self, seat: SeatId, handle: &LoopHandle<State>) {
        let Some(seat_display) = self.seat.as_mut().filter(|it| it.seat == seat) else {
            return;
        };
        seat_display.phase = Phase::Watching;
        for &token in &seat_display.watchers {
            if let Err(error) = handle.enable(token) {
                tracing::warn!(%error, seat = seat.0, "an X11 socket cannot be watched again");
            }
        }
    }
}

impl Drop for Xwayland {
    /// The stop order at exit (`tasks.rs`): lets every manager go, ends every Xwayland and
    /// reaps each, waiting at most `REAP_BOUND` for each, with no loop left to watch them; then
    /// joins the threads of the displays' files within their bound. The files of
    /// a display still there go after.
    fn drop(&mut self) {
        for xserver in self.servers.values_mut() {
            xserver.manager = None;
            kill_and_reap(&xserver.pidfd);
        }
        for pidfd in &self.unwatched {
            kill_and_reap(pidfd);
        }
        let files_by = Instant::now() + Task::X11Files.join_bound();
        // A display reserved and not taken waits in its channel: it goes with the loop, its files with it.
        let reserving = self.reserving.take().map(|reserving| reserving.thread);
        for thread in self.removing.drain(..).chain(reserving) {
            thread.join_by(files_by);
        }
    }
}

/// Reserves `seat`'s display on a thread, its Xauthority file in `folder`: noted once done.
fn reserve_on_a_thread(
    seat: SeatId,
    folder: PathBuf,
    notes: &Notes,
    handle: &LoopHandle<State>,
) -> io::Result<Reserving> {
    let (answered, late) = (notes.clone(), notes.clone());
    let (sender, answers) = yuna_loop::channel(1)?;
    let answer = handle.on_message(
        Wake::of_seat(Source::XwaylandDisplay, seat),
        answers,
        move |received, _: &mut State| {
            let reserved = match received {
                Received::Message(reserved) => Some(reserved),
                Received::Closed => None,
            };
            answered.borrow_mut().push(Note::Reserved(seat, reserved));
        },
    )?;
    let limit = handle
        .timer(
            Wake::of_seat(Source::XwaylandTimeout, seat),
            DISPLAY_BOUND,
            move |_| {
                late.borrow_mut().push(Note::ReservedLate(seat));
                Rearm::Never
            },
        )
        .inspect_err(|_| handle.remove(answer))?;
    let thread = spawn(Task::X11Files, move || {
        // Not taken, Yuna having stopped: the display is dropped here.
        let _ = sender.send(Display::reserve(&folder));
    })
    .inspect_err(|_| {
        handle.remove(answer);
        handle.remove(limit);
    })?;
    Ok(Reserving {
        seat,
        thread,
        answer,
        limit: Some(limit),
        unwanted: false,
    })
}

/// How long `seat`'s display pauses after `failures` starts failed in a row: none after one, so
/// that a crash costs a program nothing; then [`FIRST_PAUSE`], doubled at each further failure,
/// up to [`LONGEST_PAUSE`]. A start costs Xwayland a fraction of a second of a core: a crash
/// loop takes at most about a quarter of one, and once its cause is gone, X11 programs wait at
/// most [`LONGEST_PAUSE`].
pub(crate) fn pause_after(failures: u32) -> Option<Duration> {
    let doublings = failures.checked_sub(2)?;
    let pause = FIRST_PAUSE.saturating_mul(1 << doublings.min(16));
    Some(pause.min(LONGEST_PAUSE))
}

/// The largest scale among `seat`'s outputs; 1 for a seat without one.
fn largest_scale(state: &State, seat: SeatId) -> f64 {
    state
        .outputs
        .iter()
        .filter(|output| output.seat == seat)
        .map(|output| output.mode.scale().get())
        .reduce(f64::max)
        .unwrap_or(1.0)
}

/// Watches a display's listening socket for a connection, for `seat`.
fn watch(
    socket: &OwnedFd,
    seat: SeatId,
    notes: &Notes,
    handle: &LoopHandle<State>,
) -> Result<SourceKey, String> {
    let notes = notes.clone();
    let socket = socket.try_clone().map_err(|error| error.to_string())?;
    handle
        .watch(
            Wake::of_seat(Source::X11Connection, seat),
            socket,
            Ready::ToRead,
            move |_, _| {
                notes.borrow_mut().push(Note::Connection(seat));
                After::Continue
            },
        )
        .map_err(|error| error.to_string())
}

/// Watches Xwayland `id`'s process, `seat`'s, through a copy of `pidfd`, until it ends, then
/// reaps it.
fn reap_on_exit(
    pidfd: &OwnedFd,
    id: u64,
    seat: SeatId,
    notes: &Notes,
    handle: &LoopHandle<State>,
) -> Result<SourceKey, String> {
    let notes = notes.clone();
    let pidfd = pidfd.try_clone().map_err(|error| error.to_string())?;
    handle
        .watch(
            Wake::of_seat(Source::XwaylandExited, seat),
            pidfd,
            Ready::ToRead,
            move |pidfd, _| {
                let Some(end) = reap(pidfd.as_fd()) else {
                    return After::Continue;
                };
                notes.borrow_mut().push(Note::Exited { server: id, end });
                After::Remove
            },
        )
        .map_err(|error| error.to_string())
}

/// Reads Xwayland `id`'s `-displayfd`, `seat`'s, until a whole line, its display number, or
/// its end.
fn watch_displayfd(
    displayfd: OwnedFd,
    id: u64,
    seat: SeatId,
    notes: &Notes,
    handle: &LoopHandle<State>,
) -> Result<(), String> {
    let notes = notes.clone();
    let mut line = Vec::new();
    handle
        .watch(
            Wake::of_seat(Source::XwaylandDisplay, seat),
            displayfd,
            Ready::ToRead,
            move |displayfd, _| {
                let mut bytes = [0; 16];
                let number = loop {
                    match rustix::io::read(displayfd.as_fd(), &mut bytes) {
                        Ok(0) => break None,
                        Ok(read) => {
                            line.extend_from_slice(&bytes[..read]);
                            if let Some(end) = line.iter().position(|&byte| byte == b'\n') {
                                break std::str::from_utf8(&line[..end])
                                    .ok()
                                    .and_then(|text| text.trim().parse().ok());
                            }
                            // A number is a few digits: a longer line is no number.
                            if line.len() > 32 {
                                break None;
                            }
                        }
                        Err(Errno::AGAIN) => return After::Continue,
                        Err(Errno::INTR) => {}
                        Err(_) => break None,
                    }
                };
                notes
                    .borrow_mut()
                    .push(Note::Displayed { server: id, number });
                After::Remove
            },
        )
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// Watches `wakes`, what manager `id`, `seat`'s, waits for.
fn watch_manager(
    wakes: OwnedFd,
    id: u64,
    seat: SeatId,
    notes: &Notes,
    handle: &LoopHandle<State>,
) -> io::Result<SourceKey> {
    let notes = notes.clone();
    handle.watch(
        Wake::of_seat(Source::X11Manager, seat),
        wakes,
        Ready::ToRead,
        move |_, _| {
            notes.borrow_mut().push(Note::ManagerWoken { server: id });
            After::Continue
        },
    )
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn one_failure_does_not_pause_and_more_pause_twice_as_long_up_to_a_bound() {
        let seconds = |failures| pause_after(failures).map(|pause| pause.as_secs());
        assert_eq!(seconds(0), None);
        assert_eq!(seconds(1), None);
        assert_eq!(seconds(2), Some(1));
        assert_eq!(seconds(3), Some(2));
        assert_eq!(seconds(6), Some(16));
        assert_eq!(seconds(7), Some(30));
        assert_eq!(seconds(u32::MAX), Some(30));
    }

    #[test]
    fn the_managers_figures_are_the_cores() {
        assert_eq!(
            yuna_xwm::MAX_PROPERTIES_PER_CLIENT,
            crate::MAX_WINDOWS_PER_CLIENT
        );
        assert_eq!(yuna_xwm::MAX_WINDOWS_COMMANDED, crate::MAX_WINDOWS);
    }

    #[test]
    fn a_stall_is_looked_at_again_while_xwayland_works_for_a_minute_at_most() {
        let own = rustix::process::getpid();
        let work = work_of(own).expect("this process works");
        let later = loop {
            let later = work_of(own).expect("this process works");
            if later.went_on_since(work) {
                break later;
            }
        };
        let since = Instant::now();
        let seen = |work| Suspicion { since, work };
        let (before, at) = (seen(Some(work)), since + MANAGER_STALL + STALL_RECHECK);
        assert!(before.asks_another_look(None, at), "the first look");
        assert!(seen(Some(later)).asks_another_look(Some(before), at));
        assert!(!seen(Some(later)).asks_another_look(Some(before), since + LONGEST_ANSWER));
        assert!(!seen(None).asks_another_look(Some(before), at), "gone");
        let of_another = Suspicion {
            since: since + STALL_RECHECK,
            work: Some(work),
        };
        assert!(
            of_another.asks_another_look(Some(before), at),
            "a new stall"
        );
    }

    /// A slice of `length`, on the real clock.
    fn slice_of(length: Duration) -> Slice {
        Slice {
            end: Some(Instant::now() + length),
            left: usize::MAX,
        }
    }

    #[test]
    fn a_slice_over_handles_one_event_and_leaves_the_rest_in_order() {
        for mut slice in [slice_of(Duration::ZERO), Slice { end: None, left: 1 }] {
            let mut posted = VecDeque::from([1, 2, 3]);
            let mut handled = Vec::new();
            let count = handle_within(&mut slice, &mut posted, |event| handled.push(event));
            assert_eq!((count, handled), (1, vec![1]));
            assert_eq!(posted, [2, 3]);
        }
    }

    #[test]
    fn the_managers_events_past_the_slices_end_wait() {
        // Each event takes a millisecond or more: a slice of 20 ms handles a few dozen at most,
        // however slow the machine, and one at least.
        let mut slice = slice_of(Duration::from_millis(20));
        let mut posted: VecDeque<usize> = (0..1_000).collect();
        let handled = handle_within(&mut slice, &mut posted, |_| {
            std::thread::sleep(Duration::from_millis(1));
        });
        assert!((1..=21).contains(&handled), "{handled} handled");
        assert_eq!(handled + posted.len(), 1_000);
        assert_eq!(posted.front(), Some(&handled));
    }

    #[test]
    fn a_slice_not_over_handles_every_event() {
        let mut slice = slice_of(Duration::from_secs(3600));
        let mut posted: VecDeque<usize> = (0..1_000).collect();
        assert_eq!(handle_within(&mut slice, &mut posted, |_| {}), 1_000);
        assert!(posted.is_empty());
    }

    #[test]
    fn the_folder_of_a_seats_cookie_is_beside_its_socket() {
        assert_eq!(
            folder_beside(Path::new("/run/user/1000/yuna-mcp-7/seat-2")),
            Path::new("/run/user/1000/yuna-mcp-7/seat-2.x11")
        );
    }

    #[test]
    fn a_program_is_found_only_in_absolute_folders_and_executable() {
        let folder = std::env::temp_dir().join(format!("yuna-find-test-{}", std::process::id()));
        let (plain, executable) = (folder.join("plain"), folder.join("executable"));
        fs::create_dir_all(&plain).expect("a folder");
        fs::create_dir_all(&executable).expect("a folder");
        fs::write(plain.join("Xwayland"), "").expect("a file");
        fs::write(executable.join("Xwayland"), "").expect("a file");
        fs::set_permissions(
            executable.join("Xwayland"),
            fs::Permissions::from_mode(0o755),
        )
        .expect("its mode");
        let path = |folders: &[&Path]| std::env::join_paths(folders).expect("a PATH");
        assert_eq!(
            find_program("Xwayland", &path(&[&plain, &executable])),
            Some(executable.join("Xwayland"))
        );
        assert_eq!(find_program("Xwayland", &path(&[&plain])), None);
        assert_eq!(
            find_program("Xwayland", &path(&[Path::new("relative")])),
            None
        );
        assert_eq!(find_program("Xwayland", &OsString::new()), None);
        fs::remove_dir_all(&folder).expect("the folder goes");
    }
}
