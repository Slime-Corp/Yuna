//! From a frame's drawing to its end: what a refresh keeps until the GPU is done with its frame,
//! and what Yuna does then
//! ([ADR-0226](../../../../docs/adr/0226-a-frame-is-given-to-the-gpu-and-ended-when-it-is-done.md),
//! [ADR-0237](../../../../docs/adr/0237-on-the-processor-a-frames-end-is-seen-by-the-task-that-waits-for-it.md)).
//!
//! `frames.rs` gives a frame to the GPU and the loop goes on; the frame is then *in flight*, held by
//! its output ([`Flight`]):
//!
//! - its list, so that no buffer it names is forgotten, and the dmabufs it shows, so that none goes
//!   back to its client, which would draw in it;
//! - what its refresh was armed with and found, for the record, the log and the captures;
//! - the presentation feedback taken for it.
//!
//! A task waits for the GPU ([`FrameWatch`]) and wakes the loop, which ends the frame
//! ([`State::end_frames_done`]): when it was drawn, by the GPU's own clock, or on the processor by
//! when that task saw it end, says the refresh it can be shown at and how early the output's next
//! deadline is. The frame then goes to the output's screen (`showing.rs`).
//!
//! An output has one frame in flight at most. What asks for a refresh meanwhile is noted
//! ([`OutputState::refresh_wanted`](crate::output::OutputState)), and that refresh is armed when
//! the frame ends, as if the loop had learned it at once: a loop told late loses no refresh by it.
//!
//! On the manual clock, a frame is waited for in the call that drew it, so that a test and an agent
//! see each frame end at the time it was drawn.
//!
//! A frame still not done after [`frame_bound`] is *overdue*: its refresh has failed, and the ones that
//! follow arrange the windows, call their clients back and fail to draw, so that a GPU that hangs
//! holds the picture alone. The GPU keeps what it may still use; once it is done, the output is
//! drawn again. One that fails otherwise has its output drawn again too (`recovery.rs`).
//!
//! What changes under a frame in flight:
//!
//! - **its output's size or scale**: the frame ends, is recorded and presented, but its pixels are
//!   nobody's ([`Flight::superseded`]);
//! - **its output's rate**: it is presented at the refresh it aimed at if it is done by then, as it
//!   was promised, else at one of the new rate's;
//! - **its output removed**: its feedback is discarded, and what the GPU may still use is kept aside
//!   ([`FramesOut`]) until it is done.

use std::ops::Range;
use std::time::Duration;

use yuna_clock::ClockMode;
use yuna_loop::Waker;
use yuna_output::{RefreshAt, later};
use yuna_render::{RenderError, Renderer};
use yuna_types::{FrameId, OutputId};

use crate::Error;
use crate::drawing::at_pointer::DrawnAtPointer;
use crate::drawing::capture::Failure;
use crate::drawing::frames::{Running, TakenFeedback};
use crate::drawing::recovery::CAPTURE_AGAIN;
use crate::drawing::render::Target;
use crate::drawing::render::vulkan::frame_bound;
use crate::drawing::render::watch::FrameWatch;
use crate::drawing::scene::GivenFrame;
use crate::frame_record::{FrameOutcome, FrameRecord};
use crate::output::MAX_OUTPUTS;
use crate::rest::PendingCauses;
use crate::session_lock::LockNumber;
use crate::showing::{Drawing, Presented, ToShow};
use crate::state::State;

/// The most frames the GPU is given and not done with: one an output, and as many of outputs that
/// went or drawn at the pointer. With as many, refreshes arrange the windows, call their clients back and draw nothing, until
/// one is done: a GPU that hangs while outputs come and go holds no more images.
pub(crate) const MOST_FRAMES_OUT: usize = 2 * MAX_OUTPUTS;

/// Why captures fail with a frame whose drawing failed.
pub(crate) const NOT_DRAWN: &str = "its frame could not be drawn";

/// What a refresh found, kept until it ends.
#[derive(Debug)]
pub(crate) struct Refreshed {
    pub running: Running,
    /// Why its frame is drawn, and whose commits it shows.
    pub causes: PendingCauses,
    /// The inputs and the commits its seat recorded since the output's frame before.
    pub inputs: Range<u64>,
    pub commits: Range<u64>,
    /// How many windows it shows.
    pub elements: usize,
    /// When its drawing began, on real time.
    pub began: Duration,
    /// How long it held the loop.
    pub on_the_loop: Duration,
    /// The presentation feedback of what it shows; none when nobody asked any.
    pub feedback: Option<TakenFeedback>,
    /// The session's lock it was drawn under; none while unlocked.
    pub lock: Option<LockNumber>,
}

/// What a test has become of the frames given to the GPU, in place of their own end
/// ([`Compositor::hold_frames`](crate::Compositor::hold_frames)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldFrames {
    /// Each ends when the GPU is done with it.
    Free,
    /// Each stays in flight.
    InFlight,
    /// Each is overdue at once, and stays so.
    Overdue,
}

/// A frame the GPU draws, of an output that has none other.
#[derive(Debug)]
pub(crate) struct Flight {
    /// What its refresh found; none once it is overdue, its refresh having failed.
    refreshed: Option<Refreshed>,
    given: GivenFrame,
    /// Whether its output was given another size or scale since, or the session locked: what it holds
    /// is no longer what its output shows.
    superseded: bool,
    /// The image it is drawn into, once its output has another.
    target: Option<Target>,
}

impl Flight {
    /// The frame's id, if its output's image will hold it: it is neither overdue nor superseded.
    pub(crate) fn frame_to_show(&self) -> Option<FrameId> {
        let refreshed = self.refreshed.as_ref().filter(|_| !self.superseded)?;
        Some(refreshed.running.frame)
    }

    /// Whether it is overdue, its refresh having failed.
    pub(crate) fn is_overdue(&self) -> bool {
        self.refreshed.is_none()
    }
}

/// Why output `id` has no new frame: its last one is overdue.
pub(crate) fn overdue_frame(id: OutputId) -> Error {
    crate::drawing::scene::not_drawn(id, RenderError::TimedOut)
}

/// Why output `id` has no new frame: the GPU has [`MOST_FRAMES_OUT`] already.
pub(crate) fn no_room_for_a_frame(id: OutputId) -> Error {
    Error::Renderer(format!(
        "output {} is not drawn: the GPU is not done with {MOST_FRAMES_OUT} frames before it",
        id.0
    ))
}

/// When a drawing ended.
#[derive(Debug)]
pub(crate) struct Ended {
    /// On Yuna's clock.
    pub at: Duration,
    /// On real time.
    pub real: Duration,
    /// When the GPU began and ended it, on real time, where it tells.
    pub gpu: Option<Range<Duration>>,
}

/// The frames given to the GPU, beside those their outputs hold.
#[derive(Debug)]
pub(crate) struct FramesOut {
    /// What waits for them; none before [`State::watch_frames`].
    watch: Option<FrameWatch>,
    /// Wakes the loop at each frame's end.
    done: Option<Waker>,
    held: HeldFrames,
    /// How long a frame may be drawn, in place of [`frame_bound`]: a test's.
    bound: Option<Duration>,
    /// Those of outputs that went, each with the image it is drawn into, and those drawn at the
    /// pointer that their outputs hold no more.
    aside: Vec<(GivenFrame, Target)>,
    /// The images that no output holds any more and no frame is drawn into: freed once no copy reads
    /// them, which the loop would else wait for. As many as copies out at most.
    let_go: Vec<Target>,
}

impl FramesOut {
    pub(crate) fn new() -> FramesOut {
        FramesOut {
            watch: None,
            done: None,
            held: HeldFrames::Free,
            bound: None,
            aside: Vec::new(),
            let_go: Vec::new(),
        }
    }

    fn bound(&self, renderer: &Renderer) -> Duration {
        self.bound.unwrap_or_else(|| frame_bound(renderer))
    }

    /// What waits for the frames of `renderer`; none before [`State::watch_frames`].
    pub(crate) fn watch_of(&self, renderer: &Renderer) -> Result<Option<FrameWatch>, Error> {
        let start =
            |done: &Waker| FrameWatch::start(renderer.waiter(), self.bound(renderer), done.clone());
        self.done.as_ref().map(start).transpose()
    }

    /// Has `watch` wait for the frames given from now on; none is out.
    pub(crate) fn replace_watch(&mut self, watch: Option<FrameWatch>) {
        self.watch = watch;
    }
}

impl State {
    /// Has frames waited for off the loop, which `done` wakes.
    pub(crate) fn watch_frames(&mut self, done: Waker) -> Result<(), Error> {
        self.drawing.frames_out.done = Some(done);
        self.drawing.frames_out.watch = self.drawing.frames_out.watch_of(&self.drawing.renderer)?;
        Ok(())
    }

    /// Has a frame be overdue once it is drawn for longer than `bound`: a test's, before any is given.
    pub(crate) fn bound_frames(&mut self, bound: Duration) -> Result<(), Error> {
        self.drawing.frames_out.bound = Some(bound);
        self.drawing.frames_out.watch = self.drawing.frames_out.watch_of(&self.drawing.renderer)?;
        Ok(())
    }

    /// Ends every frame given to the GPU, which was lost with them: each fails.
    pub(crate) fn end_lost_frames(&mut self) {
        for (given, image) in std::mem::take(&mut self.drawing.frames_out.aside) {
            self.take_back(given);
            self.drawing.frames_out.let_go.push(image);
        }
        self.end_drawn_at_pointer();
        for index in 0..self.outputs.len() {
            self.end_flight(index);
            self.lose_frame_to_show(index);
        }
        self.free_images_let_go();
    }

    /// Whether output `index` is to refresh only once its last frame has ended: the GPU draws it,
    /// and it is not overdue, or its screen has not taken it yet.
    pub(crate) fn must_wait_to_draw(&self, index: usize) -> bool {
        let output = &self.outputs[index];
        let flight = output.flight.as_ref();
        output.to_show.is_some() || flight.is_some_and(|flight| !flight.is_overdue())
    }

    /// Whether the GPU has as many frames as it may be given: see [`MOST_FRAMES_OUT`].
    pub(crate) fn too_many_frames_out(&self) -> bool {
        self.frames_out() >= MOST_FRAMES_OUT
    }

    /// How many frames given to the GPU have not ended, those drawn at the pointer included.
    pub(crate) fn frames_out(&self) -> usize {
        let flights = self.outputs.iter().filter(|o| o.flight.is_some()).count();
        let is_drawn = |drawn: &DrawnAtPointer| drawn.given.is_some();
        let at_pointer = self.outputs.iter().filter_map(|o| o.at_pointer.as_ref());
        flights
            + at_pointer.filter(|drawn| is_drawn(drawn)).count()
            + self.drawing.frames_out.aside.len()
    }

    /// Whether a task waits for the frames given to the GPU: none does once it ended.
    fn frames_are_watched(&self) -> bool {
        let watch = self.drawing.frames_out.watch.as_ref();
        watch.is_some_and(FrameWatch::runs)
    }

    /// Ends the frames the GPU is done with when no task says so.
    pub(crate) fn look_at_unwatched_frames(&mut self) {
        if self.has_frames_out() && !self.frames_are_watched() {
            self.end_frames_done();
        }
    }

    /// Output `index`'s frame, `given`, is the GPU's: it ends when the GPU is done.
    pub(crate) fn frame_given(&mut self, index: usize, refreshed: Refreshed, given: GivenFrame) {
        let frame = given.frame;
        self.outputs[index].flight = Some(Flight {
            refreshed: Some(refreshed),
            given,
            superseded: false,
            target: None,
        });
        let watched = self
            .drawing
            .frames_out
            .watch
            .as_ref()
            .filter(|watch| watch.runs());
        match self.drawing.frames_out.held {
            HeldFrames::Free => {}
            HeldFrames::InFlight => {
                // The loop alone learns its end late: the task sees it when it comes.
                if let Some(watch) = watched {
                    watch.add(frame);
                }
                return;
            }
            HeldFrames::Overdue => return self.flight_overdue(index),
        }
        if watched.is_none() || self.clock.mode() == ClockMode::Manual {
            let renderer = &self.drawing.renderer;
            // Whether it was done in time is asked below, a wait that failed being no answer.
            let _ = renderer.wait(&frame, self.drawing.frames_out.bound(renderer));
            if renderer.is_done(&frame) != Ok(false) {
                self.end_flight(index);
                return;
            }
            if let Some(watch) = watched {
                watch.add(frame);
            }
            self.flight_overdue(index);
        } else if let Some(watch) = watched {
            watch.add(frame);
        }
    }

    /// `frame`, drawn at the pointer, is the GPU's: it ends when the GPU is done, as an output's does,
    /// which its captures do not wait for.
    pub(crate) fn watch_drawn_at_pointer(&mut self, frame: &yuna_render::Frame) {
        let watched = self
            .drawing
            .frames_out
            .watch
            .as_ref()
            .filter(|watch| watch.runs());
        if let Some(watch) = watched {
            watch.add(*frame);
        }
        if watched.is_none() || self.clock.mode() == ClockMode::Manual {
            // One that is not done by then is asked again at the next frame's end.
            let bound = self.drawing.frames_out.bound(&self.drawing.renderer);
            let _ = self.drawing.renderer.wait(frame, bound);
            self.end_drawn_at_pointer();
        }
    }

    /// Has the frames given to the GPU from now on held as `held` says, and ends those no longer
    /// held, waiting for the GPU: a test's.
    pub(crate) fn hold_frames(&mut self, held: HeldFrames) {
        self.drawing.frames_out.held = held;
        if held == HeldFrames::Free {
            let bound = self.drawing.frames_out.bound(&self.drawing.renderer);
            let flights = self
                .outputs
                .iter()
                .filter_map(|output| output.flight.as_ref());
            let given = flights.map(|flight| &flight.given);
            let aside = self.drawing.frames_out.aside.iter().map(|(given, _)| given);
            for given in given.chain(aside) {
                // One that fails is ended below as the renderer says.
                let _ = self.drawing.renderer.wait(&given.frame, bound);
            }
            self.end_frames_done();
        }
    }

    /// Whether a frame given to the GPU has not ended.
    pub(crate) fn has_frames_out(&self) -> bool {
        self.frames_out() > 0
    }

    /// Ends every frame the GPU is done with, arms the refreshes that waited for it, and finds the
    /// frames that are overdue.
    pub(crate) fn end_frames_done(&mut self) {
        if self.drawing.frames_out.held != HeldFrames::Free || !self.has_frames_out() {
            return;
        }
        let watched = self.frames_are_watched();
        let renderer = &self.drawing.renderer;
        let bound = self.drawing.frames_out.bound(renderer);
        if !watched {
            // The task ended with frames in flight, which nothing will tell done.
            let flights = self.outputs.iter().filter_map(|o| o.flight.as_ref());
            for flight in flights.filter(|flight| !flight.is_overdue()) {
                let _ = renderer.wait(&flight.given.frame, bound);
            }
        }
        // A device lost is done too: it draws nothing more.
        let is_done = |given: &GivenFrame| renderer.is_done(&given.frame) != Ok(false);
        let aside = self
            .drawing
            .frames_out
            .aside
            .extract_if(.., |(given, _)| is_done(given));
        let aside: Vec<_> = aside.collect();
        let mut room = !aside.is_empty();
        for (given, image) in aside {
            self.take_back(given);
            // A copy given after it may read it still.
            self.let_go_of_image(image);
        }
        self.end_drawn_at_pointer();
        for index in 0..self.outputs.len() {
            if self.is_flight_done(index) {
                room = true;
                self.end_flight(index);
            }
        }
        let now = self.clock.now();
        if room {
            // Those that found the GPU with too many frames; one that waits for its own goes on.
            for index in 0..self.outputs.len() {
                if !self.must_wait_to_draw(index) {
                    self.arm_refresh_if_wanted(self.outputs[index].id, now);
                }
            }
        }
        let real = self.clock.real_now();
        for index in 0..self.outputs.len() {
            let flight = self.outputs[index].flight.as_ref();
            if flight
                .and_then(|flight| flight.refreshed.as_ref())
                .is_some_and(|refreshed| real.saturating_sub(refreshed.began) >= bound)
            {
                self.flight_overdue(index);
            }
        }
    }

    /// Whether output `index` has a frame in flight that the GPU is done with, or lost.
    fn is_flight_done(&self, index: usize) -> bool {
        let flight = self.outputs[index].flight.as_ref();
        flight.is_some_and(|flight| self.drawing.renderer.is_done(&flight.given.frame) != Ok(false))
    }

    /// Output `index`'s frame is overdue: its refresh has failed, and its next ones wait for it no
    /// more. Its causes are the next frame's too.
    fn flight_overdue(&mut self, index: usize) {
        let output = &mut self.outputs[index];
        let id = output.id;
        let flight = output.flight.as_mut();
        let Some(refreshed) = flight.and_then(|flight| flight.refreshed.take()) else {
            return;
        };
        output.draw_causes.put_back(refreshed.causes.clone());
        self.log_failed_drawing(index, &overdue_frame(id));
        self.fail_refresh(index, refreshed, None, NOT_DRAWN);
        self.arm_refresh_if_wanted(id, self.clock.now());
    }

    /// Waits for output `index`'s frame in flight, if any, and ends it: for a caller of the
    /// library's that reads its pixels.
    pub(crate) fn wait_for_flight(&mut self, index: usize) {
        if let Some(flight) = &self.outputs[index].flight {
            let bound = self.drawing.frames_out.bound(&self.drawing.renderer);
            let _ = self.drawing.renderer.wait(&flight.given.frame, bound);
            self.end_frames_done();
        }
    }

    /// Output `index`, about to be given another size, has `old` no more, the image its frame in
    /// flight is drawn into.
    pub(crate) fn flight_resized(&mut self, index: usize, old: Target) {
        if let Some(flight) = &mut self.outputs[index].flight {
            flight.superseded = true;
            if flight.target.is_none() {
                flight.target = Some(old);
                return;
            }
        }
        self.let_go_of_image(old);
    }

    /// What output `index`'s frame in flight holds is no longer what the output shows: it was given
    /// another scale, or the session locked.
    pub(crate) fn supersede_flight(&mut self, index: usize) {
        if let Some(flight) = &mut self.outputs[index].flight {
            flight.superseded = true;
        }
    }

    /// Output `index` is about to be given another rate: the refresh its frame in flight aims at,
    /// which it keeps if it is done by then, is its last of the old one. If the frame before showed
    /// there, late, its screen promises this one a later refresh.
    pub(crate) fn flight_retimed(&mut self, index: usize) {
        let output = &mut self.outputs[index];
        let in_flight = output.flight.as_ref();
        let refreshed = in_flight
            .and_then(|flight| flight.refreshed.as_ref())
            .or(output.to_show.as_ref().map(|to_show| &to_show.refreshed));
        if let Some(refreshed) = refreshed {
            output.last_refresh = later(output.last_refresh, refreshed.running.aimed);
        }
    }

    /// Keeps aside what the GPU may still use of `flight`, whose output is gone, `target` with it.
    pub(crate) fn keep_flight_aside(&mut self, flight: Flight, target: Target) {
        let Flight {
            refreshed,
            given,
            target: old,
            ..
        } = flight;
        if let Some(mut feedback) = refreshed.and_then(|refreshed| refreshed.feedback) {
            feedback.discarded();
        }
        self.drawing
            .frames_out
            .aside
            .push((given, old.unwrap_or(target)));
    }

    /// Lets `drawn` go, which its output no longer holds, once the GPU uses nothing of it.
    pub(crate) fn let_go_of_drawn_at_pointer(&mut self, drawn: DrawnAtPointer) {
        if drawn.shown.named.is_some() {
            self.drawing.named_cursor_hidden();
        }
        match drawn.given {
            Some(given) => self.drawing.frames_out.aside.push((given, drawn.target)),
            None => self.let_go_of_image(drawn.target),
        }
    }

    /// Lets `image` go, which no frame is drawn into, once no copy reads it.
    pub(crate) fn let_go_of_image(&mut self, image: Target) {
        self.drawing.frames_out.let_go.push(image);
        self.free_images_let_go();
    }

    /// Frees the images let go that the GPU is done with.
    pub(crate) fn free_images_let_go(&mut self) {
        let FramesOut { let_go, .. } = &mut self.drawing.frames_out;
        let_go.retain(|target| !target.canvas.is_unused());
    }

    /// Gives back what `given`, done, held: its list to the scene, its dmabufs to their clients.
    pub(crate) fn take_back(&mut self, given: GivenFrame) {
        if let Some(feed) = &mut self.drawing.scene_feed {
            feed.take_back(given);
        }
        // The buffers it alone kept named may go, and be told released.
        self.drawing.buffers_changed = true;
    }

    /// Ends output `index`'s frame in flight, which the GPU is done with, and arms the refresh that
    /// waited for it.
    fn end_flight(&mut self, index: usize) {
        let Some(flight) = self.outputs[index].flight.take() else {
            return;
        };
        let Flight {
            refreshed,
            given,
            superseded,
            target,
        } = flight;
        let id = self.outputs[index].id;
        let (frame, damaged) = (given.frame, given.damaged);
        let Some(refreshed) = refreshed else {
            // Overdue: whatever changed since, the output is drawn again, whole.
            self.take_back(given);
            self.arm_refresh(id);
            return;
        };
        let ended = self.when_ended(index, &refreshed, &frame, target.as_ref());
        self.take_back(given);
        let since = match &ended {
            Ok(ended) => ended.at,
            Err(_) => self.clock.now(),
        };
        match ended {
            Ok(ended) => {
                if !superseded {
                    self.outputs[index].target.holds(frame);
                }
                self.frame_drawn(index, refreshed, damaged, ended);
            }
            Err(error) => {
                let causes = refreshed.causes.clone();
                self.outputs[index].draw_causes.put_back(causes);
                self.log_failed_drawing(index, &crate::drawing::scene::not_drawn(id, error));
                self.fail_refresh(index, refreshed, None, NOT_DRAWN);
                self.draw_again_later(index);
            }
        }
        self.arm_refresh_if_wanted(id, since);
    }

    /// When `frame`, of output `index` and done, was drawn: by the GPU's clock on the real clock, or
    /// where it tells none, as on the processor, when the task that waits for it saw it end, so that
    /// the loop's own delays count for nothing; else now. Fails if the GPU was lost.
    fn when_ended(
        &mut self,
        index: usize,
        refreshed: &Refreshed,
        frame: &yuna_render::Frame,
        target: Option<&Target>,
    ) -> Result<Ended, RenderError> {
        let real = self.clock.real_now();
        let target = target.unwrap_or(&self.outputs[index].target);
        self.drawing.renderer.is_done(frame)?;
        // A clock that cannot be read costs the frame nothing but its times.
        let times = self
            .drawing
            .renderer
            .gpu_times(&target.canvas, frame)
            .unwrap_or(None);
        let gpu = times.and_then(|times| times.span);
        let given = refreshed.began.saturating_add(refreshed.on_the_loop);
        let seen = || {
            let at = self.drawing.frames_out.watch.as_ref()?.ended_at(frame)?;
            Some(real.saturating_sub(at.elapsed()))
        };
        let end = gpu.as_ref().map(|span| span.end).or_else(seen);
        let real = end.map_or(real, |end| end.clamp(given.min(real), real));
        Ok(Ended {
            at: match self.clock.mode() {
                ClockMode::Real => real,
                ClockMode::Manual => self.clock.now(),
            },
            real,
            gpu,
        })
    }

    /// Output `index`'s frame was drawn, `ended` saying when: it is counted, its lead learns from
    /// it, and it goes to the output's screen.
    fn frame_drawn(&mut self, index: usize, refreshed: Refreshed, damaged: usize, ended: Ended) {
        self.counters.frames_drawn += 1;
        self.drawing.recovery.gpu_drew();
        let output = &mut self.outputs[index];
        output.drawn_frames += 1;
        self.rest.frame_drawn(output.seat, &refreshed.causes);
        let took = ended.at.saturating_sub(refreshed.running.ran);
        output.drawings.record(ended.at, took);
        let to_show = ToShow {
            refreshed,
            ready: ended.at,
            drawing: Some(Drawing { damaged, ended }),
            since: self.clock.now(),
        };
        self.show_frame(index, to_show);
    }

    /// Ends output `index`'s refresh, shown as `presented` says: records it, copies the captures its
    /// frame was to serve, and holds its presentation feedback until then. `drawn` is when its
    /// frame was drawn; none when nothing had changed.
    pub(crate) fn end_refresh(
        &mut self,
        index: usize,
        mut refreshed: Refreshed,
        drawn: Option<Duration>,
        presented: Presented,
    ) {
        let at = match presented {
            Presented::AsAimed => refreshed.running.aimed,
            Presented::Promised(at) => at,
        };
        let outcome = match drawn {
            Some(_) => FrameOutcome::Drawn,
            None => FrameOutcome::Unchanged,
        };
        let feedback = refreshed.feedback.take();
        // A frame that was not drawn may show one from before the lock.
        let lock = drawn.and_then(|_| self.lock_to_show(index));
        let (frame, is_late) = (refreshed.running.frame, refreshed.running.late);
        self.record_frame(index, refreshed, outcome, drawn, Some(at));
        let output = &mut self.outputs[index];
        if is_late && drawn.is_none() {
            // Always after the one before, though a panel at rest may give both one number.
            output.last_late = at;
        } else {
            output.last_refresh = later(output.last_refresh, at);
        }
        let id = output.id;
        self.copy_captures(id, frame, at);
        // Nothing to tell: no deadline, so that a frame nobody asked feedback for wakes nothing.
        if feedback.is_some() || lock.is_some() {
            self.hold_feedback(index, (feedback, lock), frame, (at, presented));
        }
    }

    /// Output `index`'s refresh has no frame to show, for `why`, unless the GPU was lost: its drawing
    /// failed, or its screen refused what was `drawn` then.
    pub(crate) fn fail_refresh(
        &mut self,
        index: usize,
        mut refreshed: Refreshed,
        drawn: Option<Duration>,
        why: &str,
    ) {
        let output = &mut self.outputs[index];
        let id = output.id;
        output.last_refresh = later(output.last_refresh, refreshed.running.aimed);
        if let Some(mut feedback) = refreshed.feedback.take() {
            feedback.discarded();
        }
        let why = if self.drawing.renderer.is_lost() {
            CAPTURE_AGAIN
        } else {
            why
        };
        self.fail_captures(id, why, Failure::ForNow);
        self.record_frame(index, refreshed, FrameOutcome::Failed, drawn, None);
    }

    /// Output `index`'s refresh drew a frame that its screen is not to be given: the session was
    /// locked or unlocked since. The captures that waited for it take the next one already.
    pub(crate) fn withhold_refresh(
        &mut self,
        index: usize,
        mut refreshed: Refreshed,
        drawn: Option<Duration>,
    ) {
        if let Some(mut feedback) = refreshed.feedback.take() {
            feedback.discarded();
        }
        self.record_frame(index, refreshed, FrameOutcome::Failed, drawn, None);
    }

    /// Records output `index`'s frame in its seat's record (`frame_record.rs`), its refresh having
    /// ended with `outcome`. A constant cost, written in place.
    fn record_frame(
        &mut self,
        index: usize,
        refreshed: Refreshed,
        outcome: FrameOutcome,
        drawn: Option<Duration>,
        presented: Option<RefreshAt>,
    ) {
        let Refreshed {
            running,
            causes,
            inputs,
            commits,
            ..
        } = refreshed;
        let output = &mut self.outputs[index];
        if let Some(seat) = &mut self.serving.seat {
            output.frames_recorded += 1;
            seat.record.frame(FrameRecord {
                id: running.frame,
                output: output.id,
                number: output.frames_recorded,
                outcome,
                causes: causes.causes(),
                inputs,
                commits,
                armed: running.armed,
                ran: running.ran,
                sampled: running.sample_at,
                drawn,
                aimed: running.aimed,
                presented,
            });
        }
        output.draw_causes.recycle(causes);
    }
}
