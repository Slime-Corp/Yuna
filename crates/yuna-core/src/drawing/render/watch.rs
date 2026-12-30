//! The task that waits for the GPU so that the loop does not: [`FrameWatch`], given each frame the
//! loop gave to the GPU, wakes the loop when the GPU is done with it, or when it is overdue
//! ([`Task::GpuWatch`](crate::tasks::Task)).

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use yuna_loop::Waker;
use yuna_render::{Frame, GpuWaiter, RenderError};

use crate::Error;
use crate::drawing::flights::MOST_FRAMES_OUT;
use crate::tasks::{Joined, Task, TaskThread, spawn};

/// How long the task waits for the GPU before it looks whether it is asked to stop: ten looks a
/// second at most, while a frame is being drawn alone.
const SLICE: Duration = Duration::from_millis(100);

/// The frames being drawn, watched on a thread of its own, which sleeps while there is none.
pub(crate) struct FrameWatch {
    shared: Arc<Shared>,
    /// What the task waits with, held here too: it keeps the device open, and the last to let it go
    /// unloads its driver, which only the loop's thread may do.
    waiter: Arc<GpuWaiter>,
    /// None once stopped.
    thread: Option<TaskThread>,
}

impl fmt::Debug for FrameWatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FrameWatch").finish_non_exhaustive()
    }
}

/// What the loop and the task share.
struct Shared {
    asked: Mutex<Asked>,
    changed: Condvar,
}

#[derive(Default)]
struct Asked {
    /// The frames given to the GPU and not known done, in that order, which is the GPU's: at most
    /// one an output, and those of outputs gone, `MOST_FRAMES_OUT` in all (`flights.rs`). With each,
    /// when it was given.
    frames: VecDeque<(Frame, Instant)>,
    /// How many of them, from the first, the loop was woken for because they are overdue.
    told_overdue: usize,
    /// When the last frames ended that the loop has not asked about, [`MOST_FRAMES_OUT`] at most:
    /// the loop may find one done before the task does, and asks about it no more.
    ended_at: VecDeque<(Frame, Instant)>,
    stop: bool,
    /// The task takes no frame any more, asked to stop or not.
    ended: bool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Asked> {
        // What a panic would leave is whole: each change of it is one call.
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl FrameWatch {
    /// Starts the task, which pings `done` each time a frame ends, or is overdue, `bound` after it was
    /// given.
    pub(crate) fn start(
        waiter: GpuWaiter,
        bound: Duration,
        done: Waker,
    ) -> Result<FrameWatch, Error> {
        let shared = Arc::new(Shared {
            asked: Mutex::default(),
            changed: Condvar::new(),
        });
        let waiter = Arc::new(waiter);
        let task = (Arc::clone(&shared), Arc::clone(&waiter));
        let work = move || watch(&task.0, &task.1, bound, &done);
        let thread = spawn(Task::GpuWatch, work)
            .map_err(|e| Error::Renderer(format!("no thread to wait for the GPU on: {e}")))?;
        Ok(FrameWatch {
            shared,
            waiter,
            thread: Some(thread),
        })
    }

    /// Has the loop woken once the GPU is done with `frame`, the last given to it, or when it is
    /// overdue.
    pub(crate) fn add(&self, frame: Frame) {
        self.shared.lock().frames.push_back((frame, Instant::now()));
        self.shared.changed.notify_one();
    }

    /// When `frame`, which is done, ended, as the task saw; none if it has not seen it yet. Asked once
    /// a frame.
    pub(crate) fn ended_at(&self, frame: &Frame) -> Option<Instant> {
        let ended = &mut self.shared.lock().ended_at;
        let found = ended.iter().position(|(ended, _)| ended == frame)?;
        ended.remove(found).map(|(_, at)| at)
    }

    /// Whether the task runs: a frame given to one that ended would never be told done.
    pub(crate) fn runs(&self) -> bool {
        !self.shared.lock().ended
    }
}

impl FrameWatch {
    /// Waits for the task, asked to stop, until `deadline`. Left past it, the task may end while the
    /// process exits, whose exit handlers run the driver's code: the device is then never closed, so
    /// that the task does not unload it under them.
    fn leave_by(&mut self, deadline: Instant) {
        if let Some(thread) = self.thread.take()
            && thread.join_by(deadline) == Joined::Detached
        {
            std::mem::forget(Arc::clone(&self.waiter));
        }
    }
}

impl Drop for FrameWatch {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.changed.notify_one();
        self.leave_by(Instant::now() + Task::GpuWatch.join_bound());
    }
}

/// However the task ends, a panic included, says so, then wakes the loop, which waits for the frames
/// still out itself.
struct TellTheEnd<'a> {
    shared: &'a Shared,
    done: &'a Waker,
}

impl Drop for TellTheEnd<'_> {
    fn drop(&mut self) {
        self.shared.lock().ended = true;
        self.done.wake();
    }
}

/// The task: waits for each frame asked, in turn, and pings `done` after it, and for each overdue.
fn watch(shared: &Shared, waiter: &GpuWaiter, bound: Duration, done: &Waker) {
    let _end = TellTheEnd { shared, done };
    while let Some(frame) = next(shared) {
        if !wait(shared, waiter, (&frame, bound), done) {
            return;
        }
        let now = Instant::now();
        let mut asked = shared.lock();
        asked.frames.pop_front();
        if asked.ended_at.len() == MOST_FRAMES_OUT {
            asked.ended_at.pop_front();
        }
        asked.ended_at.push_back((frame, now));
        asked.told_overdue = asked.told_overdue.saturating_sub(1);
        drop(asked);
        done.wake();
    }
}

/// The next frame to wait for, once there is one; none once asked to stop.
fn next(shared: &Shared) -> Option<Frame> {
    let mut asked = shared.lock();
    loop {
        if asked.stop {
            return None;
        }
        if let Some(&(frame, _)) = asked.frames.front() {
            return Some(frame);
        }
        asked = shared
            .changed
            .wait(asked)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

/// Waits until the GPU is done with `frame`, or lost; `false` once asked to stop. Meanwhile, pings
/// `done` for each frame overdue since its last look.
fn wait(
    shared: &Shared,
    waiter: &GpuWaiter,
    (frame, bound): (&Frame, Duration),
    done: &Waker,
) -> bool {
    loop {
        match waiter.wait(frame.submission(), SLICE) {
            Ok(()) | Err(RenderError::DeviceLost) => return true,
            Err(error) => {
                let mut asked = shared.lock();
                if asked.stop {
                    return false;
                }
                let is_overdue = |(_, given): &&(Frame, Instant)| given.elapsed() >= bound;
                let overdue = asked.frames.iter().take_while(is_overdue).count();
                if overdue > asked.told_overdue {
                    asked.told_overdue = overdue;
                    done.wake();
                }
                drop(asked);
                // A wait that failed may have returned at once.
                if error != RenderError::TimedOut {
                    std::thread::sleep(SLICE);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::*;

    fn a_watch() -> FrameWatch {
        let renderer =
            crate::drawing::render::vulkan::open(&crate::Device::Software).expect("a renderer");
        let (done, _source) = yuna_loop::waker().expect("a ping");
        FrameWatch::start(renderer.waiter(), Duration::from_secs(1), done).expect("a task")
    }

    /// The task never closes the device, which unloads its driver: joined, it has let go of it
    /// before; left, the device stays open.
    #[test]
    fn the_task_never_closes_the_device() {
        let watch = a_watch();
        let device = Arc::downgrade(&watch.waiter);
        drop(watch);
        assert_eq!(device.strong_count(), 0, "closed with the watch");

        let mut watch = a_watch();
        let device = Arc::downgrade(&watch.waiter);
        let shared = Arc::clone(&watch.shared);
        // Held, the task cannot see that it is asked to stop.
        let mut asked = shared.lock();
        asked.stop = true;
        watch.leave_by(Instant::now());
        drop(asked);
        drop(watch);
        let end = Instant::now() + Duration::from_secs(10);
        while !shared.lock().ended && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(shared.lock().ended);
        // Its clone goes just after it said so.
        while device.strong_count() > 1 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(device.strong_count(), 1, "left open");
    }

    /// A task that panics is known to have ended: the loop leaves no frame to it.
    #[test]
    fn a_task_that_panics_says_that_it_ended() {
        let shared = Shared {
            asked: Mutex::default(),
            changed: Condvar::new(),
        };
        let (done, _source) = yuna_loop::waker().expect("a ping");
        let ended = catch_unwind(AssertUnwindSafe(|| {
            let _end = TellTheEnd {
                shared: &shared,
                done: &done,
            };
            panic!("the task panics, as this test asks");
        }));
        assert!(ended.is_err());
        assert!(shared.lock().ended);
    }
}
