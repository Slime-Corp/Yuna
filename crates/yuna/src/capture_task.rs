//! What a capture takes that would hold the loop, on a task of its own
//! ([`Task::Captures`](crate::tasks::Task)): the memory its pixels are copied to, which the system
//! clears first, milliseconds at 4K; the wait for the GPU, which copies them; their writing into the
//! clients' `wl_shm` buffers. `captures_out.rs` gives it its jobs and takes its answers.
//!
//! On the manual clock, or once its thread ended, the loop does each job itself, in its place
//! ([`CaptureTask::Inline`]).

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use calloop::ping::Ping;
use wayland_server::protocol::wl_buffer::WlBuffer;
use yuna_render::{DmabufTarget, GpuWaiter, Readback, RenderError, Submission};

use crate::screencopy::copy_into_shm;
use crate::tasks::{Joined, Task, TaskThread, spawn};

/// How long the task waits for the GPU before it looks whether it is asked to stop.
const SLICE: Duration = Duration::from_millis(100);

/// The memory kept for the captures to come, of the clients that copy frame after frame: a recorder
/// then has none made at each. A capture made once gives its own back to the system: nothing wakes later
/// for it.
const MOST_SPARES: usize = 2;

/// How long each is kept unused.
const SPARES_KEPT: Duration = Duration::from_secs(1);

/// Whether a client stopped waiting for what is written into its buffer, which is its own again from
/// then on.
#[derive(Debug, Default)]
pub(crate) struct Abandoned(Mutex<bool>);

impl Abandoned {
    /// Nothing more is written once this returns: it waits for the band being written, if any.
    pub(crate) fn abandon(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
    }

    /// Does `write`, unless the client stopped waiting.
    pub(crate) fn unless<T>(&self, write: impl FnOnce() -> T) -> Option<T> {
        let abandoned = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        (!*abandoned).then(write)
    }
}

/// A client's `wl_shm` buffer to write a copy's pixels into.
#[derive(Debug)]
pub(crate) struct ShmWrite {
    pub buffer: WlBuffer,
    pub abandoned: Arc<Abandoned>,
    /// Whether it was written whole.
    pub made: bool,
}

/// A copy given to the GPU, to wait for and write.
#[derive(Debug)]
pub(crate) struct GivenCopy {
    /// What `captures_out.rs` knows it by.
    pub copy: u64,
    pub submission: Submission,
    pub into: CopiedInto,
    /// The width and height of what it copies.
    pub size: (u32, u32),
    pub writes: Vec<ShmWrite>,
}

/// Where the GPU writes a copy, kept until it did.
#[derive(Debug)]
pub(crate) enum CopiedInto {
    Memory(Readback),
    /// A client's dmabuf: nothing more is to write.
    Dmabuf(DmabufTarget),
}

/// What the loop asks.
#[derive(Debug)]
pub(crate) enum Job {
    /// Make memory for capture `capture`, `bytes` of it.
    MakeMemory { capture: u64, bytes: usize },
    /// Wait for a copy, then write it.
    Finish(GivenCopy),
    /// Memory nobody reads any more, kept a while for the next capture, or let go.
    TakeBack { memory: Readback, keep: bool },
}

/// What the task answers to the first two.
#[derive(Debug)]
pub(crate) enum Answer {
    Memory {
        capture: u64,
        made: Result<Readback, RenderError>,
    },
    Copied(EndedCopy),
}

/// A copy the GPU is done with, or lost.
#[derive(Debug)]
pub(crate) struct EndedCopy {
    pub copy: u64,
    /// Its writes, none of a copy into a dmabuf, each told whether it was made; and its pixels, to
    /// read or give back, none of such a copy either; or why it failed.
    pub ended: Result<(Vec<ShmWrite>, Option<Readback>), RenderError>,
}

/// What does the jobs, on whichever thread.
pub(crate) struct Worker {
    waiter: Arc<GpuWaiter>,
    /// How long a copy may take before it has failed.
    bound: Duration,
    stop: Arc<AtomicBool>,
    spares: Vec<Spare>,
    most_spares: usize,
}

/// Memory kept for a capture to come.
struct Spare {
    memory: Readback,
    /// When it was last used.
    since: Instant,
}

impl Worker {
    /// Memory for `bytes`: the smallest spare that holds them, or new.
    pub(crate) fn make(&mut self, bytes: usize) -> Result<Readback, RenderError> {
        match self.smallest_spare(|spare| spare.holds(bytes)) {
            Some(at) => Ok(self.spares.swap_remove(at).memory),
            None => self.waiter.readback(bytes),
        }
    }

    /// Keeps `memory`, in the place of the smallest when there are enough: the largest cost most to
    /// make.
    fn keep(&mut self, memory: Readback) {
        self.spares.push(Spare {
            memory,
            since: Instant::now(),
        });
        if self.spares.len() > self.most_spares
            && let Some(at) = self.smallest_spare(|_| true)
        {
            self.spares.swap_remove(at);
        }
    }

    fn smallest_spare(&self, fits: impl Fn(&Readback) -> bool) -> Option<usize> {
        let fit = |at: &usize| fits(&self.spares[*at].memory);
        let spares = (0..self.spares.len()).filter(fit);
        spares.min_by_key(|at| self.spares[*at].memory.size())
    }

    /// Lets go of the spares unused for [`SPARES_KEPT`] at `now`: how long until the next goes, none
    /// when none is left.
    fn let_go_unused(&mut self, now: Instant) -> Option<Duration> {
        let left = |spare: &Spare| SPARES_KEPT.saturating_sub(now.duration_since(spare.since));
        self.spares.retain(|spare| !left(spare).is_zero());
        self.spares.iter().map(left).min()
    }

    /// Does `job`; none for one without an answer.
    fn answer(&mut self, job: Job) -> Option<Answer> {
        match job {
            Job::MakeMemory { capture, bytes } => Some(Answer::Memory {
                capture,
                made: self.make(bytes),
            }),
            Job::Finish(given) => Some(Answer::Copied(self.finish(given))),
            Job::TakeBack { memory, keep } => {
                debug_assert!(
                    self.waiter.made(&memory),
                    "only the loop closes a lost device"
                );
                if keep {
                    self.keep(memory);
                }
                None
            }
        }
    }

    fn finish(&self, given: GivenCopy) -> EndedCopy {
        let GivenCopy {
            copy,
            submission,
            into,
            size,
            mut writes,
        } = given;
        let ended = self.wait(submission).and_then(|()| match into {
            CopiedInto::Memory(memory) => {
                let pixels = memory.pixels()?;
                for write in &mut writes {
                    write.made = copy_into_shm(&write.buffer, pixels, size, &write.abandoned);
                }
                Ok((writes, Some(memory)))
            }
            CopiedInto::Dmabuf(target) => {
                // Its client's again.
                drop(target);
                Ok((writes, None))
            }
        });
        EndedCopy { copy, ended }
    }

    fn wait(&self, submission: Submission) -> Result<(), RenderError> {
        let began = Instant::now();
        loop {
            match self.waiter.wait(submission, SLICE) {
                Err(RenderError::TimedOut)
                    if began.elapsed() < self.bound && !self.stop.load(Ordering::Relaxed) => {}
                ended => return ended,
            }
        }
    }
}

/// The task, or the loop in its place.
pub(crate) enum CaptureTask {
    Inline(Worker),
    Thread(CaptureThread),
}

pub(crate) struct CaptureThread {
    /// None once stopped.
    jobs: Option<Sender<Job>>,
    answers: Receiver<Answer>,
    stop: Arc<AtomicBool>,
    /// What the task waits with, held here too: it keeps the device open, and the last to let it go
    /// unloads its driver, which only the loop's thread may do.
    waiter: Arc<GpuWaiter>,
    /// None once stopped.
    thread: Option<TaskThread>,
}

impl fmt::Debug for CaptureTask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CaptureTask::Inline(_) => "CaptureTask::Inline",
            CaptureTask::Thread(_) => "CaptureTask::Thread",
        })
    }
}

impl CaptureTask {
    /// The loop, which waits `bound` at most for each copy.
    pub(crate) fn inline(waiter: GpuWaiter, bound: Duration) -> CaptureTask {
        CaptureTask::Inline(Worker {
            waiter: Arc::new(waiter),
            bound,
            stop: Arc::default(),
            spares: Vec::new(),
            most_spares: 0,
        })
    }

    /// Starts the task, which pings `answered` after each of its answers, and once it ended.
    pub(crate) fn start(
        waiter: GpuWaiter,
        bound: Duration,
        answered: Ping,
    ) -> std::io::Result<CaptureTask> {
        let waiter = Arc::new(waiter);
        let stop = Arc::<AtomicBool>::default();
        let (jobs, inbox) = mpsc::channel();
        let (answer, answers) = mpsc::channel();
        let worker = Worker {
            waiter: Arc::clone(&waiter),
            bound,
            stop: Arc::clone(&stop),
            spares: Vec::new(),
            most_spares: MOST_SPARES,
        };
        let thread = spawn(Task::Captures, move || {
            // Dropped last, a panic included: the loop then finds the answers' channel closed.
            let answered = PingedAtTheEnd(answered);
            serve(worker, &inbox, answer, &answered.0);
        })?;
        Ok(CaptureTask::Thread(CaptureThread {
            jobs: Some(jobs),
            answers,
            stop,
            waiter,
            thread: Some(thread),
        }))
    }

    /// Has `job` done: gives its answer when the loop does it, or gives the job back when the task
    /// ended.
    pub(crate) fn ask(&mut self, job: Job) -> Result<Option<Answer>, Box<Job>> {
        match self {
            CaptureTask::Inline(worker) => Ok(worker.answer(job)),
            CaptureTask::Thread(thread) => match &thread.jobs {
                Some(jobs) => jobs
                    .send(job)
                    .map(|()| None)
                    .map_err(|unsent| Box::new(unsent.0)),
                None => Err(Box::new(job)),
            },
        }
    }

    /// The task's next answer, if it has one; an error once it ended and gave them all.
    pub(crate) fn next_answer(&self) -> Result<Option<Answer>, Ended> {
        match self {
            CaptureTask::Inline(_) => Ok(None),
            CaptureTask::Thread(thread) => match thread.answers.try_recv() {
                Ok(answer) => Ok(Some(answer)),
                Err(TryRecvError::Empty) => Ok(None),
                Err(TryRecvError::Disconnected) => Err(Ended),
            },
        }
    }
}

/// The task's thread ended before it was asked to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ended;

struct PingedAtTheEnd(Ping);

impl Drop for PingedAtTheEnd {
    fn drop(&mut self) {
        self.0.ping();
    }
}

/// The task: each job in turn, until its sender goes.
fn serve(mut worker: Worker, inbox: &Receiver<Job>, answers: Sender<Answer>, answered: &Ping) {
    loop {
        let job = match worker.let_go_unused(Instant::now()) {
            None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(left) => inbox.recv_timeout(left),
        };
        match job {
            Ok(_) if worker.stop.load(Ordering::Relaxed) => return,
            Ok(job) => {
                if let Some(answer) = worker.answer(job) {
                    // Read unless Yuna stops.
                    let _ = answers.send(answer);
                    answered.ping();
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

impl Drop for CaptureThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.jobs = None;
        if let Some(thread) = self.thread.take()
            && thread.join_by(Instant::now() + Task::Captures.join_bound()) == Joined::Detached
        {
            // Left past its bound, it may end while the process exits: the device is then never
            // closed, as for the task that waits for frames (`render/watch.rs`).
            std::mem::forget(Arc::clone(&self.waiter));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_waiter() -> GpuWaiter {
        crate::render::vulkan::open(&crate::Device::Software)
            .expect("a renderer")
            .waiter()
    }

    fn answer_of(task: &CaptureTask) -> Result<Answer, Ended> {
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            if let Some(answer) = task.next_answer()? {
                return Ok(answer);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("no answer");
    }

    fn a_worker(most_spares: usize) -> Worker {
        Worker {
            waiter: Arc::new(a_waiter()),
            bound: Duration::from_secs(1),
            stop: Arc::default(),
            spares: Vec::new(),
            most_spares,
        }
    }

    /// Two small recorders beside a large one: the largest memory stays, and it alone, once they stop.
    #[test]
    fn the_largest_memory_is_kept_and_each_goes_unused() {
        let mut worker = a_worker(MOST_SPARES);
        let kept = |worker: &Worker| {
            let mut sizes: Vec<usize> = worker.spares.iter().map(|it| it.memory.size()).collect();
            sizes.sort_unstable();
            sizes
        };
        for bytes in [4_096, 8_192, 1 << 20] {
            let memory = worker.waiter.readback(bytes).expect("memory");
            worker.answer(Job::TakeBack { memory, keep: true });
        }
        assert_eq!(kept(&worker), [8_192, 1 << 20]);
        let small = worker.make(4_096).expect("a spare");
        assert_eq!(small.size(), 8_192, "the smallest that holds it");
        let past = Instant::now() + SPARES_KEPT;
        worker.answer(Job::TakeBack {
            memory: small,
            keep: true,
        });
        worker.spares[1].since = past;
        assert_eq!(worker.let_go_unused(past), Some(SPARES_KEPT));
        assert_eq!(kept(&worker), [8_192], "a capture goes on");
        assert_eq!(worker.let_go_unused(past + SPARES_KEPT), None);
    }

    /// Memory given back serves the next capture it holds, then goes once none asks for any.
    #[test]
    fn memory_given_back_is_kept_a_second_for_the_next_capture() {
        let mut worker = a_worker(1);
        for keep in [false, true, true] {
            assert!(worker.spares.len() < 2, "no more than asked");
            let memory = worker.waiter.readback(4_096).expect("memory");
            assert!(worker.answer(Job::TakeBack { memory, keep }).is_none());
            assert_eq!(worker.spares.len(), usize::from(keep));
        }
        assert!(worker.make(1 << 20).expect("memory").holds(1 << 20));
        assert_eq!(worker.spares.len(), 1, "too small, it stays");
        assert!(worker.make(1_024).expect("the spare").holds(4_096));
        assert!(worker.spares.is_empty());
    }

    #[test]
    fn the_task_answers_and_its_end_is_known() {
        let (ping, _source) = calloop::ping::make_ping().expect("a ping");
        let waiter = a_waiter();
        let mut task = CaptureTask::start(waiter, Duration::from_secs(1), ping).expect("a task");
        let job = Job::MakeMemory {
            capture: 7,
            bytes: 64,
        };
        assert!(matches!(task.ask(job), Ok(None)));
        let answer = answer_of(&task).expect("the task runs");
        let Answer::Memory { capture: 7, made } = answer else {
            panic!("another answer: {answer:?}");
        };
        let memory = made.expect("memory");
        let CaptureTask::Thread(thread) = &mut task else {
            panic!("a thread");
        };
        thread.jobs = None;
        assert_eq!(answer_of(&task).err(), Some(Ended));
        let back = task.ask(Job::TakeBack {
            memory,
            keep: false,
        });
        let back = back.map_err(|job| *job);
        assert!(matches!(back, Err(Job::TakeBack { .. })), "given back");
    }
}
