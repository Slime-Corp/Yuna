//! The `capture` tool: a PNG of a seat's output, a region of it or a window
//! ([ADR-0034](../../../../docs/adr/0034-captures.md)), and the encoders that make its image on
//! threads of their own, at most [`encoder_limit`] at once.
//!
//! The seat has one capture at a time. One cancelled while its image is made leaves its encoder
//! running, with a whole output's pixels, so encoders are counted apart from captures, and a
//! capture is refused while [`encoder_limit`] of them run. The bound across seats is the front's,
//! which leaves out the captures that wait for stillness (`front/model.rs`,
//! [ADR-0179](../../../../docs/adr/0179-replies-bounded-in-bytes-reserved-at-a-calls-start.md)).
//! A capture reserves its answer's worst line when it starts, its image's base64 at its bound
//! (`tools::capture_reservation`), and counts among what Yuna holds for its client (`waits.rs`).
//!
//! Apart because a capture spans rounds: it waits until its picture is still, if asked
//! (`watching.rs`), for its frame, then for its encoder, then for its frame's boundary. Its
//! neighbours: `image.rs` makes the PNG; `input.rs` maps a point of a capture's image to its
//! output, for `pointer`; `waits.rs` ends a capture whose frame did not come, that is cancelled,
//! or whose seat closes.

use std::num::{NonZeroU32, NonZeroUsize};
use std::time::{Duration, Instant};

use calloop::RegistrationToken;
use calloop::timer::{TimeoutAction, Timer};
use serde_json::{Map, Value};
use yuna_clock::ClockMode;
use yuna_types::SeatId;

use super::Server;
use super::asker::Asker;
use super::image::{self, Encoded, MAX_IMAGE_SIDE};
use super::tools::{self, CaptureCall, CopiedCapture, MAX_WAIT, ToolResult};
use super::watching::{Stillness, stillness};
use crate::capture::WatchedFrame;
use crate::changes::Watch;
use crate::rest::{Source, Wake, insert_source};
use crate::tasks::{self, Task};
use crate::{CaptureMapping, CaptureSize, CaptureTarget, CaptureTicket, CapturedFrame};

/// How many of a seat's captures `pointer` may name: its last ones
/// ([ADR-0038](../../../../docs/adr/0038-captures-coordinates-windows-and-wayland.md)).
pub const RECENT_CAPTURES: usize = 16;

/// The most captures' images encoded at once, each on a thread of its own with its pixels, about
/// 33 MB at 4K's physical size; a machine of fewer than five cores encodes fewer
/// (`encoder_limit`). An encoder is counted from its start to its image: a capture asked while
/// the limit runs is refused.
pub const MAX_ENCODERS: usize = 4;

/// How long a capture's frame is waited for at least, however long its picture took to be still.
const LEAST_FRAME_WAIT: Duration = Duration::from_secs(1);

/// How many encoders may run at once on a machine of `cores` (unknown: none): the smaller of
/// [`MAX_ENCODERS`] and the cores less one, at least one, so that a machine of two cores keeps
/// one for the state thread (ADR-0152). Encoders run at the normal class, as their Yuna does.
pub(super) fn encoder_limit(cores: Option<NonZeroUsize>) -> usize {
    let cores = cores.map_or(1, NonZeroUsize::get);
    cores.saturating_sub(1).clamp(1, MAX_ENCODERS)
}

/// One of a seat's last captures, which `pointer` may aim at.
#[derive(Debug)]
pub(super) struct RecentCapture {
    pub(super) id: u64,
    pub(super) mapping: CaptureMapping,
    /// What was drawn again of what it shows, since its frame.
    pub(super) changes: Watch,
}

/// A `capture` call, until it is answered.
#[derive(Debug)]
pub(super) struct CaptureWait {
    pub(super) key: u64,
    pub(super) asker: Asker,
    /// The bytes reserved for its answer's line ([`tools::capture_reservation`]).
    pub(super) reserved: usize,
    pub(super) seat: SeatId,
    /// For one that waited for it, whether what it captures was still in time.
    pub(super) still: Option<bool>,
    pub(super) stage: CaptureStage,
}

/// What an encoder gives back.
#[derive(Debug)]
pub(super) struct EncodedCapture {
    /// Its capture's.
    key: u64,
    image: Result<Encoded, String>,
    /// The pixels it was made from, whose memory the next capture takes.
    frame: CapturedFrame,
}

/// Why an image of `width` × `height` pixels is refused; none within [`MAX_IMAGE_SIDE`].
fn too_large((width, height): (u32, u32)) -> Option<String> {
    (width > MAX_IMAGE_SIDE || height > MAX_IMAGE_SIDE).then(|| {
        format!(
            "the capture's image is {width} × {height} pixels, over the {MAX_IMAGE_SIDE} an image \
             may have on a side: give max_size, or a region"
        )
    })
}

/// What a capture's image shows, and its size.
#[derive(Debug, Clone, Copy)]
struct Picture {
    target: CaptureTarget,
    size: CaptureSize,
    /// The most pixels a side, past which it is scaled down.
    most: Option<NonZeroU32>,
    /// Whether it has what shows at the pointer.
    cursor: bool,
}

/// A capture that waits until what it captures is still, looked at when its timer rings alone.
#[derive(Debug)]
pub(super) struct Settling {
    picture: Picture,
    /// How long it must have been still.
    still: Duration,
    /// When the call began, and when it waits no more, on the compositor's clock.
    began: Duration,
    until: Duration,
    /// Since when it is watched where it is: a window that moved changed.
    since: Duration,
    /// What is drawn again there; none while the layout waits to be arranged.
    watch: Option<Watch>,
    timer: RegistrationToken,
}

/// Where a capture is: waiting for stillness, if asked, its frame waited for, its image encoded, then held until its frame's
/// boundary ([ADR-0034](../../../../docs/adr/0034-captures.md)).
#[derive(Debug)]
pub(super) enum CaptureStage {
    /// Waiting until what it captures is still.
    Settling(Settling),
    /// Waiting for its frame, at most [`MAX_WAIT`]: the timer that fails it.
    Copying {
        ticket: CaptureTicket,
        timer: RegistrationToken,
    },
    /// Copied: its image is made on an encoder's thread, while what it shows is watched.
    Encoding {
        copied: CopiedCapture,
        changes: Watch,
    },
    /// Encoded; `woken` once a timer will wake the loop at its boundary.
    Encoded {
        copied: CopiedCapture,
        changes: Watch,
        result: Result<Encoded, String>,
        woken: bool,
    },
}

impl Server {
    /// `capture`: a failure now, or none while the capture waits for its frame; one capture of
    /// a seat at a time.
    pub(super) fn capture(
        &mut self,
        asker: &Asker,
        arguments: Map<String, Value>,
    ) -> Option<ToolResult> {
        let call: CaptureCall = match tools::arguments(arguments) {
            Ok(call) => call,
            Err(reason) => return Some(ToolResult::failed(reason)),
        };
        let seat = match self.agent_seat(call.seat) {
            Ok(seat) => seat,
            Err(failed) => return Some(failed),
        };
        // A capture cancelled while encoding leaves its encoder running, out of `captures`.
        if self.encoders_running >= self.encoder_limit {
            let refusal = match self.encoder_limit {
                1 => "a capture is being encoded, the one this machine encodes at a time: wait \
                      for it"
                    .to_owned(),
                limit => format!(
                    "{limit} captures are being encoded, as many as this machine encodes at \
                     once: wait for them"
                ),
            };
            return Some(ToolResult::failed(refusal));
        }
        if self.captures.iter().any(|capture| capture.seat == seat) {
            return Some(ToolResult::failed(format!(
                "a capture of seat {} is in flight: wait for its answer",
                seat.0
            )));
        }
        let target = match call.target() {
            Ok(target) => target,
            Err(reason) => return Some(ToolResult::failed(reason)),
        };
        let reserved = match self.reserve(tools::capture_reservation(asker.id())) {
            Ok(reserved) => reserved,
            Err(refused) => return Some(refused),
        };
        let stillness = match call.stillness() {
            Ok(Some(_)) if self.compositor.clock_mode() == ClockMode::Manual => {
                return Some(ToolResult::failed(
                    "still_ms needs the real clock: nothing is drawn on a manual one until \
                     `clock advance`",
                ));
            }
            Ok(stillness) => stillness,
            Err(reason) => return Some(ToolResult::failed(reason)),
        };
        let key = self.next_wait;
        self.next_wait += 1;
        let picture = Picture {
            target,
            size: call.size(),
            most: call.max_size,
            cursor: call.cursor,
        };
        let stage = match stillness {
            Some(stillness) => self.start_settling(key, picture, stillness),
            None => self.ask_frame(key, picture, MAX_WAIT),
        };
        match stage {
            Ok(stage) => {
                self.captures.push(CaptureWait {
                    key,
                    asker: asker.clone(),
                    reserved,
                    seat,
                    still: None,
                    stage,
                });
                None
            }
            Err(why) => Some(ToolResult::failed(why)),
        }
    }

    /// Asks the compositor the frame of capture `key`, waited for `wait` at most.
    fn ask_frame(
        &mut self,
        key: u64,
        picture: Picture,
        wait: Duration,
    ) -> Result<CaptureStage, String> {
        let Picture {
            target,
            size,
            most,
            cursor,
        } = picture;
        let image = self.compositor.image_size(target, size, most);
        if let Some(refusal) = image.and_then(too_large) {
            return Err(refusal);
        }
        let compositor = &mut self.compositor;
        let ticket = if cursor {
            compositor.capture_with_pointer(target, size, most)
        } else {
            compositor.capture(target, size, most)
        };
        let ticket = ticket.map_err(|error| error.to_string())?;
        match self.arm_wait_timer(key, wait, Source::CaptureTimeout) {
            Ok(timer) => Ok(CaptureStage::Copying { ticket, timer }),
            Err(error) => {
                self.compositor.cancel_capture(ticket);
                Err(error.to_string())
            }
        }
    }

    /// Has capture `key` wait until what it captures is `still`, for `wait` at most.
    fn start_settling(
        &mut self,
        key: u64,
        picture: Picture,
        (still, wait): (Duration, Duration),
    ) -> Result<CaptureStage, String> {
        let shown = self.compositor.shown_at(picture.target);
        if shown.is_none() && !self.compositor.arrangement_pending() {
            // It cannot be captured: the compositor says why.
            return self.ask_frame(key, picture, MAX_WAIT);
        }
        let timer = self
            .arm_wait_timer(key, still, Source::WaitingCall)
            .map_err(|error| error.to_string())?;
        let began = self.compositor.now();
        Ok(CaptureStage::Settling(Settling {
            picture,
            still,
            began,
            until: began + wait,
            since: began,
            watch: shown.map(|(output, part)| self.compositor.watch_output(output, Some(part))),
            timer,
        }))
    }

    /// Looks at the capture at `index`, which waits for stillness and whose timer rang: asks its
    /// frame once what it captures is still, or its time is up; else has its timer ring when that
    /// may be.
    pub(super) fn look_at_capture(&mut self, index: usize) {
        let now = self.compositor.now();
        let arranging = self.compositor.arrangement_pending();
        let key = self.captures[index].key;
        let CaptureStage::Settling(settling) = &mut self.captures[index].stage else {
            return;
        };
        let shown = self.compositor.shown_at(settling.picture.target);
        let watched = settling.watch.as_ref();
        let moved = shown != watched.and_then(|watch| Some((watch.output(), watch.part()?)));
        if moved || arranging {
            settling.since = now;
            settling.watch =
                shown.map(|(output, part)| self.compositor.watch_output(output, Some(part)));
        }
        let last = settling.watch.as_ref().and_then(Watch::last_drawn);
        let last = last.map_or(settling.since, |last| last.max(settling.since));
        let gone = shown.is_none() && !arranging;
        let still = match stillness(last, settling.still, settling.until, now) {
            // Gone: the compositor says why it cannot be captured.
            _ if gone => false,
            Stillness::Still => true,
            Stillness::NotStill => false,
            Stillness::LookAgainIn(after) => {
                match self.arm_wait_timer(key, after, Source::WaitingCall) {
                    Ok(timer) => {
                        if let CaptureStage::Settling(settling) = &mut self.captures[index].stage {
                            settling.timer = timer;
                        }
                        return;
                    }
                    Err(error) => {
                        self.answer_capture(index, ToolResult::failed(error.to_string()));
                        return;
                    }
                }
            }
        };
        let picture = settling.picture;
        // The whole call within [`MAX_WAIT`], or little more.
        let waited = now.saturating_sub(settling.began);
        let left = MAX_WAIT.saturating_sub(waited).max(LEAST_FRAME_WAIT);
        match self.ask_frame(key, picture, left) {
            Ok(stage) => {
                let capture = &mut self.captures[index];
                capture.still = Some(still);
                capture.stage = stage;
            }
            Err(why) => self.answer_capture(index, ToolResult::failed(why)),
        }
    }

    /// Starts encoding each capture whose pixels the compositor copied, on a thread of its own;
    /// answers those it failed. Never more than [`encoder_limit`] run: `capture` saw fewer when
    /// the seat's one capture was asked, and no other has started an encoder since.
    pub(super) fn encode_copied_captures(&mut self) {
        for (ticket, copied) in self.compositor.take_watched_captures() {
            let Some(index) = self.captures.iter().position(|capture| {
                matches!(capture.stage, CaptureStage::Copying { ticket: asked, .. } if asked == ticket)
            }) else {
                // Cancelled as it was copied.
                if let Ok(WatchedFrame { frame, .. }) = copied {
                    self.compositor.take_back_capture(frame);
                }
                continue;
            };
            if let CaptureStage::Copying { timer, .. } = self.captures[index].stage {
                self.compositor.loop_handle().remove(timer);
            }
            let WatchedFrame { frame, changes } = match copied {
                Ok(watched) => watched,
                Err(why) => {
                    self.answer_capture(
                        index,
                        ToolResult::failed(format!("the capture failed: {why}")),
                    );
                    continue;
                }
            };
            // It may have grown since it was asked.
            if let Some(refusal) = too_large((frame.mapping.width, frame.mapping.height)) {
                self.compositor.take_back_capture(frame);
                self.answer_capture(index, ToolResult::failed(refusal));
                continue;
            }
            self.captures[index].stage = CaptureStage::Encoding {
                copied: CopiedCapture::of(&frame),
                changes,
            };
            self.start_encoder(index, frame);
        }
    }

    /// Starts the encoder of the capture at `index`, whose pixels are `frame`; answers the capture
    /// if its thread cannot start.
    fn start_encoder(&mut self, index: usize, frame: CapturedFrame) {
        // The threads that have ended are let go, never waited for here: those kept are at most
        // the limit running, and the limit whose image came as they end.
        self.encoders.retain(|encoder| !encoder.is_finished());
        let key = self.captures[index].key;
        let results = self.encoder_results.clone();
        let panic_asked = self.encoder_panic_asked();
        let started = tasks::spawn(Task::Encoder, move || {
            let began = Instant::now();
            // A panic here is a bug of Yuna's; it fails this capture, not the seat's
            // next ones, which would wait on it for ever.
            // It only reads the frame, which a panic leaves whole.
            let encoding = std::panic::AssertUnwindSafe(|| {
                if panic_asked {
                    panic!("a test asks this capture's encoder to panic");
                }
                image::encode(&frame)
            });
            let image = std::panic::catch_unwind(encoding)
                .unwrap_or_else(|_| Err("the capture's encoder failed".to_owned()));
            tracing::debug!(
                width = frame.mapping.width,
                height = frame.mapping.height,
                took_us = began.elapsed().as_micros(),
                "capture encoded"
            );
            if let Err(unsent) = results.send(EncodedCapture { key, image, frame }) {
                // The server is gone: the memory keeps the device open, and the last to let it go
                // closes it, which only the loop's thread may do (`render/watch.rs`).
                std::mem::forget(unsent);
            }
        });
        match started {
            Ok(encoder) => {
                self.encoders_running += 1;
                self.encoders.push(encoder);
            }
            Err(error) => self.answer_capture(
                index,
                ToolResult::failed(format!("the capture could not be encoded: {error}")),
            ),
        }
    }

    /// Whether the encoder about to start is to panic: one of the first ones
    /// [`PANIC_IN_ENCODERS`](super::PANIC_IN_ENCODERS) names, in a debug build alone.
    #[cfg(debug_assertions)]
    fn encoder_panic_asked(&mut self) -> bool {
        let asked = self.encoder_panics > 0;
        self.encoder_panics = self.encoder_panics.saturating_sub(1);
        asked
    }

    /// Never, in a release build.
    #[cfg(not(debug_assertions))]
    fn encoder_panic_asked(&mut self) -> bool {
        false
    }

    /// Records the images the encoders finished.
    pub(super) fn note_encoded(&mut self, encoded: Vec<EncodedCapture>) {
        for EncodedCapture { key, image, frame } in encoded {
            self.compositor.take_back_capture(frame);
            self.encoders_running = self.encoders_running.saturating_sub(1);
            // One cancelled takes nothing.
            let Some(index) = self.captures.iter().position(|capture| capture.key == key) else {
                continue;
            };
            let capture = self.captures.remove(index);
            let stage = match capture.stage {
                CaptureStage::Encoding { copied, changes } => CaptureStage::Encoded {
                    copied,
                    changes,
                    result: image,
                    woken: false,
                },
                stage => stage,
            };
            self.captures
                .insert(index, CaptureWait { stage, ..capture });
        }
    }

    /// Answers each capture encoded whose frame's boundary has come; on the real clock, arms a
    /// timer to wake the loop at the boundary of one encoded before it.
    pub(super) fn answer_captures_due(&mut self) {
        let now = self.compositor.now();
        let real = self.compositor.clock_mode() == ClockMode::Real;
        let mut index = 0;
        while index < self.captures.len() {
            let CaptureStage::Encoded { copied, woken, .. } = &mut self.captures[index].stage
            else {
                index += 1;
                continue;
            };
            if copied.presented_at > now {
                if real && !*woken {
                    let wait = copied.presented_at.saturating_sub(now);
                    *woken = insert_source(
                        &self.compositor.loop_handle(),
                        Wake::of(Source::CaptureBoundary),
                        Timer::from_duration(wait),
                        |_, _, _| TimeoutAction::Drop,
                    )
                    .is_ok();
                }
                index += 1;
                continue;
            }
            let wait = self.captures.remove(index);
            let CaptureStage::Encoded {
                copied,
                changes,
                result,
                ..
            } = wait.stage
            else {
                continue;
            };
            let result = match result {
                Ok(encoded) => {
                    let id = self.next_capture;
                    self.next_capture += 1;
                    let recent = self.recent_captures.entry(wait.seat).or_default();
                    if recent.len() >= RECENT_CAPTURES {
                        recent.pop_front();
                    }
                    recent.push_back(RecentCapture {
                        id,
                        mapping: copied.mapping,
                        changes,
                    });
                    ToolResult::done_with_image(
                        tools::capture_json(id, &copied, encoded.png_bytes, wait.still),
                        encoded.base64,
                    )
                }
                Err(why) => ToolResult::failed(why),
            };
            self.answer_waited(wait.asker, wait.reserved, result);
        }
    }

    /// Answers the capture at `index` with `result`, now.
    fn answer_capture(&mut self, index: usize, result: ToolResult) {
        let capture = self.captures.remove(index);
        self.answer_waited(capture.asker, capture.reserved, result);
    }

    /// Drops the capture at `index`, unanswered: its frame no longer waited for, or its image
    /// discarded when it comes.
    pub(super) fn drop_capture(&mut self, index: usize) -> CaptureWait {
        let capture = self.captures.remove(index);
        match &capture.stage {
            CaptureStage::Settling(settling) => {
                self.compositor.loop_handle().remove(settling.timer);
            }
            CaptureStage::Copying { ticket, timer } => {
                self.compositor.loop_handle().remove(*timer);
                self.compositor.cancel_capture(*ticket);
            }
            CaptureStage::Encoding { .. } | CaptureStage::Encoded { .. } => {}
        }
        capture
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoders_leave_a_core_to_the_state_thread_up_to_four() {
        let on = |cores: usize| encoder_limit(NonZeroUsize::new(cores));
        assert_eq!(encoder_limit(None), 1, "unknown: one");
        assert_eq!(on(1), 1, "one core: one all the same");
        assert_eq!(on(2), 1);
        assert_eq!(on(3), 2);
        assert_eq!(on(4), 3);
        assert_eq!(on(5), MAX_ENCODERS);
        assert_eq!(on(64), MAX_ENCODERS);
    }
}
