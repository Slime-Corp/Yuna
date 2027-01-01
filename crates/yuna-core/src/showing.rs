//! From a frame drawn to its refresh: what Yuna does with an output's screen
//! ([the rules](../../../docs/rules/outputs.md)).
//!
//! A frame the GPU is done with is given to its output's screen ([`State::show_frame`]), which:
//!
//! - **promises a refresh**: the refresh ends there, recorded, its captures copied, and its
//!   presentation feedback held until the screen tells that the frame showed;
//! - **is busy**, a frame before still waiting for its refresh: the frame is kept
//!   ([`OutputState::to_show`]) and given again at the next refresh, for [`BUSY_AT_MOST`]. The output
//!   draws no other meanwhile, its image holding that one;
//! - **refuses it**: the refresh failed, as if the GPU had, and the output is drawn again, whole, a
//!   second later (`recovery.rs`);
//! - **is away**, another program having the display: the frame is lost, and nothing is tried again before the screen is
//!   back.
//!
//! What a screen tells is heard at the time it gave ([`Deadline::Presentation`]), or when it wakes the
//! loop: that a frame showed, at the refresh promised or at a later one, which the record of frames and
//! the output's count then follow; that one never did, which then failed as if it had been refused; that it is back, and is
//! drawn whole; and that it is gone, which removes its output, the seat's last one too, as nothing shows it any more.

use std::time::Duration;

use yuna_output::{News, NotShown, RefreshAt, Show, Timing, later};
use yuna_types::{FrameId, OutputId};

use crate::clock::Deadline;
use crate::drawing::flights::{Ended, NOT_DRAWN, Refreshed};
use crate::drawing::recovery::MOST_TRIES;
use crate::output::OutputState;
use crate::presentation::TakenFeedback;
use crate::rest::DrawCause;
use crate::session_lock::LockNumber;
use crate::state::{State, live_wl_surface};

/// How long a frame waits for a busy screen before it counts as refused: far beyond the refresh or two
/// that a sound one takes.
const BUSY_AT_MOST: Duration = Duration::from_secs(1);

/// A frame the GPU is done with, to be shown.
#[derive(Debug)]
pub(crate) struct ToShow {
    pub refreshed: Refreshed,
    /// None for a refresh that found nothing to draw: the image shown before is shown again.
    pub drawing: Option<Drawing>,
    /// When it could first be shown: once drawn, or when it is given again.
    pub ready: Duration,
    /// When it was first given to its screen.
    pub since: Duration,
}

/// What drawing a frame took.
#[derive(Debug)]
pub(crate) struct Drawing {
    /// How many rectangles of the output it drew.
    pub damaged: usize,
    pub ended: Ended,
}

impl ToShow {
    /// When it was drawn; none when it was not.
    fn drawn_at(&self) -> Option<Duration> {
        self.drawing.as_ref().map(|drawing| drawing.ended.at)
    }
}

/// Which refresh a frame is presented at.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Presented {
    /// The one it aimed at, which shows the frame before again: the screen was given nothing, and the
    /// clock tells when it comes.
    AsAimed,
    /// The one its screen promised, and will tell.
    Promised(RefreshAt),
}

/// What a frame that shows is to tell, held until its refresh.
#[derive(Debug)]
pub(crate) struct HeldFeedback {
    pub feedback: Option<TakenFeedback>,
    /// The session's lock, if it is the first frame of it that its output shows (`locking.rs`).
    pub lock: Option<LockNumber>,
    pub at: RefreshAt,
    /// The frame, while its screen has not told that it showed; none when the clock alone tells.
    pub awaited: Option<FrameId>,
}

impl OutputState {
    /// The frame it will show, drawn or being drawn, whose pixels its image holds or will.
    pub(crate) fn frame_to_show(&self) -> Option<FrameId> {
        let in_flight = self
            .flight
            .as_ref()
            .and_then(|flight| flight.frame_to_show());
        // One of another size or scale than its own now is held by no image.
        let drawn = self
            .to_show
            .as_ref()
            .filter(|_| self.target.holds_a_frame());
        in_flight.or(drawn.map(|to_show| to_show.refreshed.running.frame))
    }
}

impl State {
    /// Gives `to_show` to output `index`'s screen. See the module's documentation. One drawn before
    /// the session was locked or unlocked is given to none: the next one, already wanted, is drawn
    /// whole.
    pub(crate) fn show_frame(&mut self, index: usize, to_show: ToShow) {
        if to_show.refreshed.lock != self.session_lock.number() {
            let drawn = to_show.drawn_at();
            let refreshed = to_show.refreshed;
            let causes = refreshed.causes.clone();
            self.outputs[index].draw_causes.put_back(causes);
            return self.withhold_refresh(index, refreshed, drawn);
        }
        let now = self.clock.now();
        let shows_the_lock = self.lock_to_show(index).is_some();
        let output = &mut self.outputs[index];
        // The screen lost the frame before: whether this one shows decides if it is tried again.
        let lost_one = output.tries.lost > 0;
        let running = &to_show.refreshed.running;
        let shown = output.screen.show(Show {
            frame: running.frame,
            now,
            ready: to_show.ready,
            aimed: running.aimed,
            last: output.last_refresh,
            tell: to_show.refreshed.feedback.is_some() || shows_the_lock || lost_one,
        });
        match shown {
            Ok(promised) => {
                let (id, due) = (output.id, output.screen.next_news());
                self.frame_shown(index, to_show, promised);
                if let Some(due) = due.filter(|_| lost_one) {
                    self.clock.arm(Deadline::Presentation(id), due);
                }
            }
            Err(NotShown::Busy) if now.saturating_sub(to_show.since) < BUSY_AT_MOST => {
                let at = when_free(output.screen.timing(), now, output.last_refresh);
                output.to_show = Some(to_show);
                self.clock.arm(Deadline::ShowAgain(output.id), at);
            }
            Err(NotShown::Busy) => self.frame_refused(index, to_show, "it stays busy"),
            Err(NotShown::Refused(why)) => self.frame_refused(index, to_show, &why.0),
            Err(NotShown::Away) => self.frame_not_wanted(index, to_show),
        }
    }

    /// [`Deadline::ShowAgain`]: gives output `id`'s screen the frame it was busy for, and arms the
    /// refresh that waited for it.
    pub(crate) fn show_again(&mut self, id: OutputId) {
        let Some(index) = self.output_index(id) else {
            return;
        };
        let Some(mut to_show) = self.outputs[index].to_show.take() else {
            return;
        };
        let now = self.clock.now();
        // The refreshes gone by since it was drawn are past.
        to_show.ready = now;
        self.show_frame(index, to_show);
        self.arm_refresh_if_wanted(id, now);
    }

    /// Output `index`'s frame `to_show` is to be shown at the refresh `promised`.
    fn frame_shown(&mut self, index: usize, to_show: ToShow, promised: RefreshAt) {
        let drawn = to_show.drawn_at();
        let refreshed = to_show.refreshed;
        if let Some(Drawing { damaged, ended }) = to_show.drawing {
            let running = &refreshed.running;
            let micros = |time: Duration| u64::try_from(time.as_micros()).unwrap_or(u64::MAX);
            tracing::debug!(
                output = self.outputs[index].id.0,
                elements = refreshed.elements,
                damaged_rectangles = damaged,
                took_us = micros(ended.real.saturating_sub(refreshed.began)),
                on_the_loop_us = micros(refreshed.on_the_loop),
                gpu_started_at_us = ended.gpu.as_ref().map(|gpu| micros(gpu.start)),
                gpu_ended_at_us = ended.gpu.as_ref().map(|gpu| micros(gpu.end)),
                lead_us = micros(running.aimed.at.saturating_sub(running.ran)),
                at_once = running.at_once,
                frame = running.frame.0,
                causes = %refreshed.causes.causes(),
                boundary = running.aimed.seq,
                presented = promised.seq,
                presented_at_us = micros(promised.at),
                "frame drawn"
            );
        }
        self.need_not_draw_again(index);
        self.end_refresh(index, refreshed, drawn, Presented::Promised(promised));
    }

    /// Output `index`'s screen does not show `to_show`, for `why`: its refresh failed. The next frame
    /// has its causes too, and is drawn whole, or nothing would be found to draw.
    fn frame_refused(&mut self, index: usize, to_show: ToShow, why: &str) {
        self.outputs[index].target.draw_whole();
        self.log_failed_drawing(index, &format_args!("its screen refuses it: {why}"));
        self.fail_to_show(index, to_show, "its screen refused its frame");
        self.draw_again_later(index);
    }

    /// Output `index`'s screen is another program's for now: its refresh shows nothing, which is no failure to log nor to
    /// try again. The first frame once it is back is whole.
    fn frame_not_wanted(&mut self, index: usize, to_show: ToShow) {
        self.outputs[index].target.draw_whole();
        self.try_no_more(index);
        self.fail_to_show(index, to_show, "another program has the display");
    }

    /// Output `index`'s screen promised `frame` a refresh and never showed it: it failed after all.
    fn frame_never_showed(&mut self, index: usize, frame: FrameId) {
        let output = &mut self.outputs[index];
        // Whoever asked is told so as the feedback is dropped.
        output
            .held_feedback
            .retain(|held| held.awaited != Some(frame));
        output.target.draw_whole();
        if let Some(seat) = &mut self.serving.seat {
            seat.record.never_shown(frame);
        }
        // What the frame showed is the next one's to show.
        output.draw_causes.note(DrawCause::OutputChange);
        output.tries.lost += 1;
        let lost = output.tries.lost;
        self.log_failed_drawing(index, &"its screen never showed it");
        if lost <= MOST_TRIES {
            self.draw_again_later(index);
        }
    }

    /// Output `index`'s screen shows nothing of what it did, and takes frames again: it is drawn whole, at once.
    fn screen_is_back(&mut self, index: usize) {
        let output = &mut self.outputs[index];
        output.target.draw_whole();
        let id = output.id;
        self.try_no_more(index);
        self.schedule_refresh_for_content(id, DrawCause::OutputChange);
    }

    /// Ends output `index`'s refresh, whose frame `to_show` will not be shown: its causes are the next
    /// one's.
    fn fail_to_show(&mut self, index: usize, to_show: ToShow, why: &str) {
        let drawn = to_show.drawn_at();
        let refreshed = to_show.refreshed;
        let causes = refreshed.causes.clone();
        self.outputs[index].draw_causes.put_back(causes);
        self.fail_refresh(index, refreshed, drawn, why);
    }

    /// Output `index`'s frame that waits for its screen went with the GPU that drew it.
    pub(crate) fn lose_frame_to_show(&mut self, index: usize) {
        if let Some(to_show) = self.outputs[index].to_show.take() {
            let id = self.outputs[index].id;
            self.clock.disarm(Deadline::ShowAgain(id));
            self.fail_to_show(index, to_show, NOT_DRAWN);
        }
    }

    /// Output `index`'s refresh found nothing to draw while a motion runs under VRR: its screen is
    /// given the image it shows already, so that it refreshes there.
    pub(crate) fn show_unchanged(&mut self, index: usize, refreshed: Refreshed) {
        let now = self.clock.now();
        let to_show = ToShow {
            refreshed,
            drawing: None,
            ready: now,
            since: now,
        };
        self.show_frame(index, to_show);
    }

    /// Holds `feedback` and `lock`, one of them at least, until output `index` shows `frame`,
    /// `presented` saying when it is to.
    pub(crate) fn hold_feedback(
        &mut self,
        index: usize,
        (feedback, lock): (Option<TakenFeedback>, Option<LockNumber>),
        frame: FrameId,
        (at, presented): (RefreshAt, Presented),
    ) {
        let output = &mut self.outputs[index];
        let (awaited, wake) = match presented {
            Presented::AsAimed => (None, Some(at.at)),
            Presented::Promised(_) => (Some(frame), output.screen.next_news()),
        };
        output.held_feedback.push(HeldFeedback {
            feedback,
            lock,
            at,
            awaited,
        });
        if let Some(wake) = wake {
            self.clock.arm(Deadline::Presentation(output.id), wake);
        }
    }

    /// Hears every screen: one of them woke the loop.
    pub(crate) fn hear_screens(&mut self) {
        let ids: Vec<OutputId> = self.outputs.iter().map(|output| output.id).collect();
        for id in ids {
            self.hear_screen(id);
        }
    }

    /// Hears what output `id`'s screen has to tell, then sends the presentation feedback whose refresh
    /// has come, and has the locker told once every output showed the lock.
    pub(crate) fn hear_screen(&mut self, id: OutputId) {
        let now = self.clock.now();
        let Some(index) = self.output_index(id) else {
            return;
        };
        while let Some(news) = self.outputs[index].screen.news(now) {
            match news {
                News::Shown { frame, at } => self.screen_showed(index, frame, at),
                News::Failed { frame } => self.frame_never_showed(index, frame),
                News::Back => self.screen_is_back(index),
                News::Lost => {
                    tracing::warn!(output = id.0, "an output's screen is gone: it is removed");
                    self.drop_output(index);
                    return;
                }
            }
        }
        self.send_presentations(index, now);
    }

    /// Output `index`'s screen showed `frame` at refresh `at`.
    fn screen_showed(&mut self, index: usize, frame: FrameId, at: RefreshAt) {
        let output = &mut self.outputs[index];
        output.last_refresh = later(output.last_refresh, at);
        output.tries.lost = 0;
        let mut held = output.held_feedback.iter_mut();
        let Some(held) = held.find(|held| held.awaited == Some(frame)) else {
            return;
        };
        held.awaited = None;
        if at != std::mem::replace(&mut held.at, at)
            && let Some(seat) = &mut self.serving.seat
        {
            seat.record.shown_later(frame, at);
        }
    }

    /// Sends the feedback that output `index` holds of each refresh come at `now`, in the order it was
    /// held; the deadline is armed for the next one.
    fn send_presentations(&mut self, index: usize, now: Duration) {
        let output = &mut self.outputs[index];
        let length = output.screen.timing().refresh_length();
        let mut next = output.screen.next_news();
        let mut showed_lock = None;
        output.held_feedback.retain_mut(|held| {
            if held.awaited.is_some() {
                return true;
            }
            let at = held.at.at;
            if at > now {
                next = Some(next.map_or(at, |next: Duration| next.min(at)));
                return true;
            }
            if let Some(feedback) = held.feedback.take() {
                let (display, objects) = (&self.display_handle, &self.output_objects);
                feedback.presented(held.at, length, |surface| {
                    live_wl_surface(display, surface)?;
                    Some(objects.of_client(output.id, surface).cloned().collect())
                });
            }
            showed_lock = held.lock.or(showed_lock);
            false
        });
        // Armed for what may have come sooner than it could.
        self.clock.disarm(Deadline::Presentation(output.id));
        if let Some(at) = next {
            self.clock.arm(Deadline::Presentation(output.id), at);
        }
        if let Some(lock) = showed_lock {
            self.output_showed_lock(index, lock);
        }
    }
}

/// When a screen busy at `now` may take a frame: at the refresh `last`, which the frame it has was
/// promised, or once that has passed at the next one, a shortest refresh later under VRR.
fn when_free(timing: &Timing, now: Duration, last: RefreshAt) -> Duration {
    if last.at > now {
        return last.at;
    }
    if timing.is_variable() {
        return now.saturating_add(timing.period());
    }
    let after_now = now.saturating_add(Duration::from_nanos(1));
    timing.reachable(after_now, last, false).at
}
