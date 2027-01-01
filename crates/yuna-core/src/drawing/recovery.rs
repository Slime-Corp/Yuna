//! What Yuna does after a frame that failed: it draws the output again, on a renderer opened anew if
//! the GPU was lost.
//!
//! A GPU is *lost* when its driver resets it, or when it goes away: whatever it held is gone, and every
//! call on it fails from then on. Yuna learns it from the call that fails, so that nothing asks at
//! rest. Then, before it reads another request ([`State::recover_from_a_loss`]):
//!
//! - the frames it was given fail, their lists and buffers given back;
//! - every capture fails, waiting or being copied, in a way that its client or its agent may ask again:
//!   what it was to be written through is gone;
//! - the same device is opened again, each output is given a new image, and is drawn whole, from what the
//!   clients' buffers hold: a window keeps its picture without its client drawing.
//!
//! What fails is tried again within a second ([`AGAIN_AFTER`]), [`MOST_TRIES`] times in a row at most, so
//! that an output neither stays as it was nor keeps a failing GPU busy: an output's drawing then waits
//! for something to change; a GPU that does not come back ends Yuna, as a crash
//! ([ADR-0080](../../../../docs/adr/0080-what-survives-a-failure-and-yunas-own-panics.md)).

use std::time::Duration;

use yuna_render::{Fault, Renderer};

use crate::Error;
use crate::clock::Deadline;
use crate::drawing::capture::Failure;
use crate::drawing::render::{Device, Target, vulkan};
use crate::rest::DrawCause;
use crate::state::State;

/// How long after a failure its output is drawn again, or the GPU opened again.
pub(crate) const AGAIN_AFTER: Duration = Duration::from_secs(1);

/// How many times in a row Yuna tries again: without a frame drawn, for an output's drawing or for the
/// GPU.
pub(crate) const MOST_TRIES: u32 = 10;

/// Why a capture failed that the GPU was lost with.
pub(crate) const CAPTURE_AGAIN: &str = "the GPU was reset: capture again";

/// What was tried since an output's last frame that did not fail.
#[derive(Debug, Default)]
pub(crate) struct Tries {
    /// How many times in a row it was drawn again.
    count: u32,
    /// Whether it is drawn again at the next [`Deadline::Again`].
    waits: bool,
    /// Whether its next frame is such a try.
    trying: bool,
    /// How many frames in a row its screen promised a refresh and never showed. A promise ends the tries, not this.
    pub lost: u32,
}

/// What a test has the renderer opened again be, in place of a sound one
/// ([`Compositor::have_renderers_open`](crate::Compositor::have_renderers_open)).
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reopened {
    Sound,
    /// None opens: the GPU does not come back.
    Refused,
    /// Lost before it draws anything.
    Lost,
}

/// What was tried since the last frame drawn.
#[derive(Debug)]
pub(crate) struct Recovery {
    /// What the renderer is opened on.
    device: Device,
    /// How many times the GPU was opened again since a frame was drawn.
    opened: u32,
    /// When it may be opened again.
    not_before: Duration,
    /// Why the GPU does not come back, once Yuna stops trying.
    given_up: Option<String>,
    reopened: Reopened,
}

impl Recovery {
    pub(crate) fn new(device: Device) -> Recovery {
        Recovery {
            device,
            opened: 0,
            not_before: Duration::ZERO,
            given_up: None,
            reopened: Reopened::Sound,
        }
    }

    /// The GPU drew a frame: it is sound.
    pub(crate) fn gpu_drew(&mut self) {
        self.opened = 0;
    }
}

impl State {
    /// Output `index`'s frame failed: it is drawn again [`AGAIN_AFTER`] later, unless something has it
    /// drawn before.
    pub(crate) fn draw_again_later(&mut self, index: usize) {
        let tries = &mut self.outputs[index].tries;
        if !std::mem::take(&mut tries.trying) {
            // Something new was to be drawn.
            tries.count = 0;
        }
        if tries.count < MOST_TRIES {
            tries.waits = true;
            let at = self.clock.now().saturating_add(AGAIN_AFTER);
            self.clock.arm(Deadline::Again, at);
        }
    }

    /// Whether output `index`'s last frame failed: it is drawn again later, or was too many times.
    pub(crate) fn is_failing(&self, index: usize) -> bool {
        let tries = &self.outputs[index].tries;
        tries.waits || tries.count == MOST_TRIES
    }

    /// Whether output `index` is drawn again already, or will be, or was too many times: what a refusal tells asks no more.
    pub(crate) fn is_tried(&self, index: usize) -> bool {
        self.outputs[index].tries.trying || self.is_failing(index)
    }

    /// Whether output `index` shows less than it should, for a frame that was refused or never showed.
    pub(crate) fn has_failed(&self, index: usize) -> bool {
        self.is_tried(index) || self.outputs[index].tries.lost > 0
    }

    /// Output `index`'s frame is shown, or nothing had changed: nothing is to try again for it.
    pub(crate) fn need_not_draw_again(&mut self, index: usize) {
        let output = &mut self.outputs[index];
        if let Some(failed) = output.failed_drawings.drew() {
            tracing::info!(output = output.id.0, failed, "frames are drawn again");
        }
        self.try_no_more(index);
    }

    /// Forgets that output `index`'s last frame failed. A GPU lost waits for the same deadline.
    pub(crate) fn try_no_more(&mut self, index: usize) {
        let tries = &mut self.outputs[index].tries;
        let lost = tries.lost;
        let tries = std::mem::replace(
            tries,
            Tries {
                lost,
                ..Tries::default()
            },
        );
        let others_wait = || self.outputs.iter().any(|output| output.tries.waits);
        if tries.waits && !others_wait() && !self.drawing.renderer.is_lost() {
            self.clock.disarm(Deadline::Again);
        }
    }

    /// [`Deadline::Again`]: draws again the outputs whose frame failed. The GPU, if lost, is opened
    /// again after this ([`State::fire`]).
    pub(crate) fn try_again(&mut self) {
        for index in 0..self.outputs.len() {
            let output = &mut self.outputs[index];
            let tries = &mut output.tries;
            if std::mem::take(&mut tries.waits) {
                tries.count += 1;
                tries.trying = true;
                let id = output.id;
                self.arm_refresh(id);
            }
        }
        self.look_for_a_monitor();
    }

    /// Opens the GPU again if it was lost: see the module's documentation.
    pub(crate) fn recover_from_a_loss(&mut self) {
        if !self.drawing.renderer.is_lost() || self.drawing.recovery.given_up.is_some() {
            return;
        }
        self.end_what_was_lost();
        let now = self.clock.now();
        let recovery = &mut self.drawing.recovery;
        if now < recovery.not_before {
            self.clock.arm(Deadline::Again, recovery.not_before);
            return;
        }
        if recovery.opened == MOST_TRIES {
            recovery.given_up = Some(format!(
                "the GPU was lost, and drew nothing after it was opened again {MOST_TRIES} times"
            ));
            return;
        }
        recovery.opened += 1;
        recovery.not_before = now.saturating_add(AGAIN_AFTER);
        match self.open_again() {
            Ok(()) => {
                tracing::warn!("the GPU was lost: it is opened again, and all is drawn again")
            }
            Err(error) => {
                tracing::error!(%error, "the GPU was lost, and does not open again yet");
                self.clock
                    .arm(Deadline::Again, self.drawing.recovery.not_before);
            }
        }
    }

    /// Why Yuna cannot go on, once it stopped trying to open the GPU again.
    pub(crate) fn check_the_gpu_came_back(&self) -> Result<(), Error> {
        match &self.drawing.recovery.given_up {
            None => Ok(()),
            Some(why) => Err(Error::Renderer(why.clone())),
        }
    }

    /// Ends what the lost GPU was given: its frames, and every capture.
    fn end_what_was_lost(&mut self) {
        self.end_lost_frames();
        self.fail_lost_copies(CAPTURE_AGAIN);
        self.fail_all_captures(CAPTURE_AGAIN, Failure::ForNow);
    }

    /// Opens the renderer again, on the same device, and has every output drawn again.
    fn open_again(&mut self) -> Result<(), Error> {
        if self.drawing.recovery.reopened == Reopened::Refused {
            return Err(Error::Renderer("a test has none open".to_owned()));
        }
        let renderer = vulkan::open(&self.drawing.recovery.device)?;
        // Another one could not read the buffers its clients made for the first.
        if renderer.device() != self.drawing.renderer.device() {
            return Err(Error::Renderer(
                "another GPU is there in its place".to_owned(),
            ));
        }
        let outputs = self.outputs.iter();
        let images = outputs
            .map(|output| Target::new(&renderer, output.mode))
            .collect::<Result<Vec<_>, _>>()?;
        self.draw_through(renderer, images)
    }

    /// Draws through `renderer` from now on, each output into its one of `images`.
    fn draw_through(&mut self, renderer: Renderer, images: Vec<Target>) -> Result<(), Error> {
        // Both made before either takes its place: each waits for its own renderer's work alone.
        let watch = self.drawing.frames_out.watch_of(&renderer)?;
        let task = self.captures.out.task_of(&renderer, self.clock.mode())?;
        self.drawing.frames_out.replace_watch(watch);
        self.captures.out.replace_task(task);
        // Those left waited for memory of the lost GPU's, for nobody any more.
        self.captures.pending.clear();
        *self.drawing.renderer = renderer;
        let drawing = &mut self.drawing;
        drawing.video_pipelines.renderer_replaced(&drawing.renderer);
        for (output, image) in self.outputs.iter_mut().zip(images) {
            output.target = image;
            output.at_pointer = None;
        }
        self.drawing.named_cursor_hidden();
        if self.drawing.recovery.reopened == Reopened::Lost {
            self.fail_renderer(Fault::DeviceLost);
        }
        for index in 0..self.outputs.len() {
            let id = self.outputs[index].id;
            self.schedule_refresh_for_content(id, DrawCause::OutputChange);
        }
        Ok(())
    }

    /// Has the renderer fail as `fault` says: a test's, and [`Compositor::lose_gpu`](crate::Compositor)'s.
    pub(crate) fn fail_renderer(&mut self, fault: Fault) {
        self.drawing.renderer.fail(fault);
    }

    /// What the renderers opened again from now on are: a test's.
    pub(crate) fn have_renderers_open(&mut self, reopened: Reopened) {
        self.drawing.recovery.reopened = reopened;
    }
}
