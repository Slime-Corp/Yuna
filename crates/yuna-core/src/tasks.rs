//! The table of tasks, and the one spawner of Yuna's threads
//! ([ADR-0152](../../../docs/adr/0152-the-table-of-tasks-one-spawner-the-x11-manager-inline-at-m2-17.md)).
//!
//! Every thread Yuna starts is a [`Task`] of the table below and goes through [`spawn`], which
//! names it `yuna-…` within the 15 bytes Linux keeps of a thread's name: the parity script finds
//! Yuna's own threads by that name. Clippy's `disallowed-methods` (`clippy.toml`) refuses
//! `std::thread`'s spawns anywhere else in Yuna's sources; tests, examples and `yuna-bench` allow
//! it at their roots, and test modules inside `src/` expect it at theirs: their threads are not
//! Yuna's. Programs Yuna starts are not tasks: they start through `yuna-process`, which clears
//! their capabilities and ties them to the state thread (ADR-0174, ADR-0175).
//!
//! The table, a task at a time. Each gives its owner; its inbox, its bound and what happens when
//! it is full; its place in the stop order at exit; whether its failure is contained or fatal;
//! its scheduling class; and its clock.
//!
//! - **The state thread**, the thread that made the [`Compositor`](crate::Compositor).
//!   - Owner: the program (`yuna/src/main.rs`), or the test that made it.
//!   - Inbox: the event loop's sources, each bounded where it reads
//!     ([ADR-0131](../../../docs/adr/0131-bounds-on-what-a-client-or-an-agent-may-ask.md)); what
//!     it sends is bounded too: a client past 1 MiB of unread events is ended
//!     ([ADR-0136](../../../docs/adr/0136-a-client-that-stops-reading-1-mib-and-its-motion-merged.md)).
//!   - Stop: last; it stops every other task, then returns.
//!   - Failure: fatal. The panic hook ends the process (`yuna/src/fatal.rs`,
//!     [ADR-0080](../../../docs/adr/0080-what-survives-a-failure-and-yunas-own-panics.md)); the
//!     keeper that starts Yuna again comes with the desktop, at Stage 2b.
//!   - Class: normal. Clock: Yuna's [`Clock`](yuna_clock::Clock), real or manual.
//! - **The X11 manager**, one per running Xwayland (`xwayland/manager/`): no thread, a future that the state thread
//!   moves in turns, the same way in production and in tests.
//!   - Owner: its seat's Xwayland, in `xwayland/mod.rs`.
//!   - Inbox: what Yuna owes it (`owed.rs`), bounded at `MAX_OWED_BYTES`, 8 MiB. Past it, or once the
//!     manager has taken nothing for `MANAGER_STALL`, Yuna ends that Xwayland. What it posts is handled before
//!     its next turn; the managers' turns and events take slices of a round, of `MANAGER_SLICE` at most each: as it
//!     begins, at a manager's time limit, and once commands went to the managers.
//!   - Stop: dropped, its Xwayland killed and reaped within `REAP_BOUND`, 1 s.
//!   - Failure: contained (`contained`, below). Its end, a panic too, ends its Xwayland and that seat's X11 programs; the
//!     seat's next X11 connection starts another.
//!   - Class: the state thread's. Clock: Yuna's.
//! - **[`Task::Encoder`]**, `yuna-capture`, in `yuna mcp` (`yuna-mcp/src/captures.rs`).
//!   - Owner: `yuna mcp`'s server.
//!   - Inbox: none; it takes its frame when it starts, and sends its one image back on a channel
//!     that holds `MAX_ENCODERS` images, in its type. At most `MAX_ENCODERS`, 4, run at once, or
//!     the cores less one if fewer, at least one: a capture copied meanwhile waits for one, and
//!     one asked meanwhile is refused.
//!   - Stop: joined when the server finishes, within its bound; past it, detached.
//!   - Failure: contained; its panic fails its capture alone.
//!   - Class: normal. Clock: none; it reads the real clock only to log how long it took.
//!
//! - **[`Task::GpuWatch`]**, `yuna-gpu`, one per Yuna drawing with Vulkan (`render/watch.rs`).
//!   - Owner: the state, which draws (`flights.rs`).
//!   - Inbox: the frames given to the GPU, a list under a `Mutex` neither side waits under,
//!     bounded by the frames out: one an output, and those of outputs gone, 32 in all. It
//!     answers by a ping, which wakes the loop to ask the renderer which frames are done.
//!   - Stop: asked when the compositor drops, then joined within its bound; past it, left, and the
//!     device with it, never closed: closing it unloads its driver, whose code the process's exit
//!     may be running. It keeps the device open itself, so that the renderer may go before it.
//!   - Failure: contained. The loop, woken, waits for the frame in flight, and for each one itself
//!     from then on.
//!   - Class: normal. Clock: none. On the manual clock the loop waits for each frame in its place,
//!     and gives it those alone that passed the wait's bound.
//!
//! - **[`Task::Captures`]**, `yuna-copies`, one per Yuna on the real clock (`capture_task.rs`).
//!   - Owner: the state, which queues captures (`captures_out.rs`).
//!   - Inbox: a channel the captures bound: each of those asked has one job in it at most, and one
//!     that gives its memory back. A client keeps `MAX_CAPTURE_SESSIONS_PER_CLIENT` of them, all
//!     clients `MAX_CAPTURE_SESSIONS`, agents `MAX_AGENT_COPIES`, those abandoned included; one past
//!     them is refused when it is asked. It answers on a channel, by a ping.
//!   - Stop: asked when the compositor drops, then joined within its bound; past it, left, and the
//!     device with it, as for the task above.
//!   - Failure: contained. The captures it had fail, their clients may ask again, and the loop does
//!     its work from then on.
//!   - Class: normal. Clock: none; on the manual clock the loop does its work in its place.
//!
//! - **[`Task::Cursors`]**, `yuna-cursors`, on the real clock, one at a time (`drawing/named_cursors.rs`).
//!   - Owner: the state, whose captures show the cursor that a program names.
//!   - Inbox: none; it reads one cursor of the theme, sends it on a channel that holds it, by a ping,
//!     and ends.
//!   - Stop: joined when the compositor drops, within its bound; past it, detached: it holds the file
//!     that it reads, and nothing else.
//!   - Failure: contained; Yuna's own arrow shows in its place. One that the disk keeps is waited for a quarter
//!     of a second, then no other is read until it ends.
//!   - Class: normal. Clock: none; on the manual clock the loop reads in its place.
//!
//! - **[`Task::Pipelines`]**, `yuna-pipelines`, on the real clock, one at a time
//!   (`drawing/video_pipelines.rs`).
//!   - Owner: the state, once a client made a first video's buffer.
//!   - Inbox: none; it compiles the pipelines that draw videos, once a renderer, and ends. It says so by an
//!     eventfd, which the commits that show a video wait for.
//!   - Stop: joined when the compositor drops, or its renderer is replaced, within its bound; past it, left,
//!     and the device with it, as for the tasks above.
//!   - Failure: contained; the commits go on, and the frame that shows a video compiles, or draws without it.
//!   - Class: normal. Clock: none; on the manual clock the loop compiles in its place.
//!
//! - **[`Task::X11Files`]**, `yuna-x11-files`, on the real clock (`xwayland/mod.rs`): one to make the
//!   files of the seat's X display, one to remove them.
//!   - Owner: the core's XWayland.
//!   - Inbox: none; the first sends the display on a channel that holds it, and ends.
//!   - Stop: joined when the compositor drops, within its bound; past it, detached: a lock left names a
//!     process that is gone, and the next server takes it. Ended while it writes the lock, it may leave
//!     `/tmp/.tX<n>-lock-<pid>`, a few bytes that only a Yuna of the same pid takes away; ended while it
//!     makes the seat's folder, that folder, which `yuna mcp`'s next sweep takes.
//!   - Failure: contained; the seat has no X display. A `/tmp` that does not answer is waited for
//!     `DISPLAY_BOUND`, then the seat's programs start without one.
//!   - Class: normal. Clock: none; on the manual clock the loop does it in its place.
//!
//! - **[`Task::Sweep`]**, `yuna-sweep`, in `yuna mcp`'s front (`yuna-mcp/src/front/`), which has no state
//!   thread: its process's first thread runs it.
//!   - Owner: the front.
//!   - Inbox: none; it removes the folders that killed Yunas left, once, and ends. One at a time.
//!   - Stop: joined when the front ends, within its bound; past it, detached: what is left is
//!     swept by the next `yuna mcp`.
//!   - Failure: contained; the folders stay.
//!   - Class: normal. Clock: none.
//!
//! Every task runs at the normal scheduling class: an agent's Yuna is never lowered for a game
//! ([ADR-0082](../../../docs/adr/0082-the-requirements-of-stage-2s-core-its-bets-made-rules-or-deferred.md)
//! item 24). At a session pause and at a GPU loss, the stop order is none until Stage 2b brings
//! both.
//!
//! Outside the table, since they are not Yuna's core:
//!
//! - `yuna-wlcs-server`, the thread of WLCS's module (`crates/yuna-wlcs/src/server.rs`), a test
//!   harness on the real clock: 16 bytes, of which Linux keeps `yuna-wlcs-serve`, which the
//!   `yuna-…` prefix still matches. Its one spawn expects clippy's lint.
//! - The threads that Mesa starts inside Yuna's process: on the processor, `llvmpipe-<n>`,
//!   `yuna:disk$0` for its shader cache, and its compute pool, which names its threads not at
//!   all, so that they show the process's name, `yuna`; on a GPU, its driver's queues. Clippy
//!   sees Yuna's sources alone, never a library's threads; the parity script counts each
//!   process's main thread and its `yuna-…` threads, which leaves Mesa's out.
//! - The threads of tests, examples and `yuna-bench`.

use std::convert::Infallible;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The most bytes of a thread's name that Linux keeps (`TASK_COMM_LEN`, less its final zero).
pub const MAX_THREAD_NAME: usize = 15;

/// A task of the table: what one of Yuna's threads does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    /// One capture's PNG encoder, in `yuna mcp`.
    Encoder,
    /// What waits for the GPU to end each frame, with the Vulkan renderer.
    GpuWatch,
    /// What makes captures' memory, waits for the GPU to copy them and writes them to their clients.
    Captures,
    /// What reads a cursor that a program names from its theme's files.
    Cursors,
    /// What compiles the pipelines that draw videos.
    Pipelines,
    /// What makes or removes the files of a seat's X display.
    X11Files,
    /// The sweep of the folders that killed Yunas left, in `yuna mcp`'s front.
    Sweep,
}

impl Task {
    /// The name of its thread: `yuna-…`, in [`MAX_THREAD_NAME`] bytes.
    pub fn thread_name(self) -> &'static str {
        match self {
            Task::Encoder => "yuna-capture",
            Task::GpuWatch => "yuna-gpu",
            Task::Captures => "yuna-copies",
            Task::Cursors => "yuna-cursors",
            Task::Pipelines => "yuna-pipelines",
            Task::X11Files => "yuna-x11-files",
            Task::Sweep => "yuna-sweep",
        }
    }

    /// How long a stop waits for its thread to end, at most, before it is detached.
    pub fn join_bound(self) -> Duration {
        match self {
            // A 4K image encodes in 68 to 79 ms in a release build (docs/debt.md), longer in a
            // debug build; an image no one will read is left past the bound.
            Task::Encoder => Duration::from_secs(1),
            // It looks whether it is asked to stop ten times a second while the GPU draws, and at
            // once otherwise.
            Task::GpuWatch => Duration::from_secs(1),
            // The same while the GPU copies; else milliseconds, what it makes or writes.
            Task::Captures => Duration::from_secs(1),
            // Milliseconds; only a disk that does not answer takes longer, for nobody any more.
            Task::Cursors => Duration::from_millis(100),
            // Tens of milliseconds, more on a loaded processor; nothing cuts it short.
            Task::Pipelines => Duration::from_secs(1),
            // Milliseconds, a second or two on a loaded disk.
            Task::X11Files => Duration::from_secs(3),
            // Seconds on a loaded disk; the seats' homes may hold anything. Only the front's exit
            // waits, its client answered and its Yunas ended.
            Task::Sweep => Duration::from_secs(5),
        }
    }
}

/// A task's thread, until it is joined. Dropping it detaches the thread, which ends on its own.
#[derive(Debug)]
pub struct TaskThread {
    name: &'static str,
    thread: JoinHandle<()>,
    /// Disconnected once the thread's work has returned or unwound: its sender drops then.
    finished: Receiver<Infallible>,
}

/// How a join within a bound ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Joined {
    /// The thread's work returned.
    Ended,
    /// The thread's work panicked; the panic hook has logged it.
    Panicked,
    /// The bound passed first: the thread was detached, and a warning logged.
    Detached,
}

/// Runs `work`, a task's on the state thread, whose panic ends that task alone, as one on a thread of its own would:
/// `None` then, the panic hook having logged it. `contain` tells that hook, which stops Yuna at a panic of its state,
/// when `work` starts and when it has ended ([`XwaylandConfig::contain`](crate::XwaylandConfig::contain)). The caller
/// drops all that `work` could have left half changed: it must touch nothing of Yuna's state.
pub(crate) fn contained<T>(contain: fn(bool), work: impl FnOnce() -> T) -> Option<T> {
    contain(true);
    let done = catch_unwind(AssertUnwindSafe(work));
    contain(false);
    done.ok()
}

/// Starts `work` on a thread of its own, named for `task`. Fails as `std::thread` does, when the
/// system refuses a thread.
pub fn spawn(task: Task, work: impl FnOnce() + Send + 'static) -> io::Result<TaskThread> {
    let name = task.thread_name();
    let (done, finished) = mpsc::sync_channel::<Infallible>(0);
    #[expect(
        clippy::disallowed_methods,
        reason = "the one spawner of Yuna's threads (ADR-0152)"
    )]
    let thread = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            // Dropped as `work` returns or unwinds, which tells `join_by` the work is done.
            let _done = done;
            work();
        })?;
    Ok(TaskThread {
        name,
        thread,
        finished,
    })
}

impl TaskThread {
    /// Whether the thread's work has ended. Never waits.
    pub fn is_finished(&self) -> bool {
        self.thread.is_finished()
    }

    /// Waits until the thread's work ends, at most until `deadline`, then joins it. Past the
    /// deadline, the thread is detached and a warning names it: a stop never waits without end.
    pub fn join_by(self, deadline: Instant) -> Joined {
        let wait = deadline.saturating_duration_since(Instant::now());
        match self.finished.recv_timeout(wait) {
            Err(RecvTimeoutError::Disconnected) => match self.thread.join() {
                Ok(()) => Joined::Ended,
                Err(_) => Joined::Panicked,
            },
            Err(RecvTimeoutError::Timeout) => {
                tracing::warn!(
                    thread = self.name,
                    "a thread did not end within its bound: it is left to end alone"
                );
                Joined::Detached
            }
            Ok(never) => match never {},
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_is_yunas_within_fifteen_bytes() {
        assert_eq!(Task::Encoder.thread_name(), "yuna-capture");
        for task in [
            Task::Encoder,
            Task::GpuWatch,
            Task::Captures,
            Task::Cursors,
            Task::Pipelines,
            Task::X11Files,
            Task::Sweep,
        ] {
            let name = task.thread_name();
            assert!(name.len() <= MAX_THREAD_NAME, "{name}");
            assert!(name.starts_with("yuna-"), "{name}");
        }
    }

    #[test]
    fn the_kernel_keeps_the_whole_name() {
        let (sender, named) = mpsc::channel();
        let thread = spawn(Task::X11Files, move || {
            let _ = sender.send(std::fs::read_to_string("/proc/thread-self/comm"));
        })
        .expect("a thread");
        let comm = named.recv().expect("its name").expect("read");
        assert_eq!(comm, "yuna-x11-files\n");
        assert_eq!(
            thread.join_by(Instant::now() + Duration::from_secs(10)),
            Joined::Ended
        );
    }

    #[test]
    fn a_join_tells_a_panic_apart() {
        let thread = spawn(Task::Encoder, || panic!("a test's task panics")).expect("a thread");
        assert_eq!(
            thread.join_by(Instant::now() + Duration::from_secs(10)),
            Joined::Panicked
        );
    }

    #[test]
    fn a_contained_panic_ends_its_work_alone() {
        assert_eq!(contained(|_| {}, || 1), Some(1));
        assert_eq!(
            contained(|_| {}, || -> u8 { panic!("a test's task panics") }),
            None
        );
    }

    #[test]
    fn a_thread_past_its_bound_is_detached() {
        let (release, held) = mpsc::channel::<()>();
        let thread = spawn(Task::Encoder, move || {
            let _ = held.recv();
        })
        .expect("a thread");
        let began = Instant::now();
        assert_eq!(
            thread.join_by(began + Duration::from_millis(50)),
            Joined::Detached
        );
        assert!(began.elapsed() >= Duration::from_millis(50));
        drop(release);
    }

    #[test]
    fn a_deadline_already_passed_still_joins_a_thread_that_ended() {
        let thread = spawn(Task::Encoder, || {}).expect("a thread");
        while !thread.is_finished() {
            std::thread::yield_now();
        }
        assert_eq!(thread.join_by(Instant::now()), Joined::Ended);
    }
}
