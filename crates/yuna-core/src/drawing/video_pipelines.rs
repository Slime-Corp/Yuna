//! The pipelines that draw videos: compiled once a client makes a first video's buffer, since they take
//! megabytes and most Yunas never show one.
//!
//! They take tens of milliseconds: on the real clock a task compiles them ([`Task::Pipelines`]), and the
//! commits that show a video wait for its end as for their own drawing (`waits.rs`), so that no frame of
//! any window does. A commit let go before then has its frame wait for the task. On the manual clock the
//! loop compiles in its place.

use std::io;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::time::Instant;

use rustix::event::{EventfdFlags, eventfd};
use yuna_clock::ClockMode;
use yuna_render::{GpuWaiter, PipelineCompiler, RenderError, Renderer};

use crate::drawing::fences::is_done;
use crate::tasks::{Joined, Task, TaskThread, spawn};

/// Test seam: run on the task before it compiles.
pub(crate) type CompileHook = Box<dyn FnOnce() + Send>;

#[derive(Default)]
pub(crate) struct VideoPipelines {
    /// Whether a client made a video's buffer, once.
    are_needed: bool,
    /// The task, until a commit finds that it ended.
    compiling: Option<Compiling>,
    pub(crate) hook: Option<CompileHook>,
}

impl VideoPipelines {
    /// A client made a video's buffer: has `renderer`'s pipelines compiled, unless they were asked before.
    pub(crate) fn need(&mut self, renderer: &Renderer, clock: ClockMode) {
        if !std::mem::replace(&mut self.are_needed, true) {
            self.compile(renderer, clock);
        }
    }

    /// Yuna draws through `renderer` from now on, in place of a lost one.
    pub(crate) fn renderer_replaced(&mut self, renderer: &Renderer, clock: ClockMode) {
        self.compiling = None;
        if self.are_needed {
            self.compile(renderer, clock);
        }
    }

    fn compile(&mut self, renderer: &Renderer, clock: ClockMode) {
        // None for a renderer that is lost: the next one is asked in its turn.
        let Some(compiler) = renderer.video_compiler() else {
            return;
        };
        if clock == ClockMode::Manual {
            log_failure(compiler.run());
            return;
        }
        match Compiling::start(compiler, renderer.waiter(), self.hook.take()) {
            Ok(compiling) => self.compiling = Some(compiling),
            Err(error) => {
                tracing::warn!(%error, "no thread to compile the videos' pipelines on: a frame will");
            }
        }
    }

    /// What becomes readable once they are compiled, or failed to be; none if nothing compiles them.
    pub(crate) fn pending(&mut self) -> Option<OwnedFd> {
        let done = &self.compiling.as_ref()?.done;
        if is_done(done) != Ok(false) {
            self.compiling = None;
            return None;
        }
        done.try_clone()
            .inspect_err(|error| tracing::warn!(%error, "a video does not wait for its pipelines"))
            .ok()
    }
}

fn log_failure(compiled: Result<(), RenderError>) {
    if let Err(error) = compiled {
        tracing::error!(%error, "the videos' pipelines do not compile: videos are not drawn");
    }
}

/// The task that compiles.
struct Compiling {
    /// None once joined.
    thread: Option<TaskThread>,
    /// An eventfd, written as the task ends.
    done: Arc<OwnedFd>,
    /// Keeps the device open: the last to let it go unloads its driver, which only the loop's thread may do.
    device: GpuWaiter,
}

impl Compiling {
    fn start(
        compiler: PipelineCompiler,
        device: GpuWaiter,
        hook: Option<CompileHook>,
    ) -> io::Result<Compiling> {
        let done = Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?);
        let end = TellTheEnd(Arc::clone(&done));
        let thread = spawn(Task::Pipelines, move || {
            let _end = end;
            if let Some(hook) = hook {
                hook();
            }
            log_failure(compiler.run());
        })?;
        Ok(Compiling {
            thread: Some(thread),
            done,
            device,
        })
    }
}

impl Drop for Compiling {
    fn drop(&mut self) {
        let deadline = Instant::now() + Task::Pipelines.join_bound();
        if let Some(thread) = self.thread.take()
            && thread.join_by(deadline) == Joined::Detached
        {
            // It may end while the process exits, whose exit handlers run the driver's code: the device is
            // then never closed.
            std::mem::forget(self.device.clone());
        }
    }
}

/// However the task ends, a panic included, says so: a video's commit waits for nothing else.
struct TellTheEnd(Arc<OwnedFd>);

impl Drop for TellTheEnd {
    fn drop(&mut self) {
        if let Err(error) = rustix::io::write(&*self.0, &1u64.to_ne_bytes()) {
            tracing::error!(%error, "the end of the videos' pipelines cannot be told");
        }
    }
}
