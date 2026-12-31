//! What an action changed: the answer of a `pointer`, `touch` or `keyboard` call that acts waits until what
//! the seat's outputs show is still, then says which windows opened and closed, whether the focus
//! moved, and which parts were drawn again, or that nothing changed.
//!
//! Still means nothing drawn again for [`QUIET`]: long enough for a program to answer an input and
//! draw, short beside an agent's own turn. The wait lasts `watch_ms` at most, [`WATCH`] unless the
//! call says otherwise, so that a program that never stops drawing costs that; the answer then says
//! `still: false`. It costs one timer, armed again only while something was drawn since, and no
//! work of its own in between: the frames tell their damage to the seat's watches (`yuna-core/src/drawing/changes.rs`),
//! the windows' news come from the seat's log.
//!
//! What it tells is what changed since the call, whoever changed it: a clock that ticks in a corner
//! is told too. A manual clock stands still between two `advance`: an action is answered at once
//! there, and says nothing of what it changed, as with `watch_ms` 0; so is one made while Yuna has
//! no room for one more call that waits, which it would be wrong to refuse for that.
//!
//! Its neighbours: `input.rs` acts and gives the answer's own fields; `waits.rs` holds the timers,
//! the bounds, and what ends a wait.

use std::time::Duration;

use serde_json::{Value, json};
use yuna_clock::ClockMode;
use yuna_loop::SourceKey;
use yuna_types::{PixelRect, SeatId, WindowId};

use super::Server;
use super::asker::Asker;
use super::events::Kind;
use super::tools::{self, MAX_WAIT, ToolResult};
use yuna_core::rest::Source;
use yuna_core::{FingerDescription, Watch};

/// How long nothing is drawn again before what an action changed counts as over.
pub const QUIET: Duration = Duration::from_millis(100);

/// How long an action's answer waits at most for what it changes to be still, unless its call says
/// otherwise.
pub const WATCH: Duration = Duration::from_secs(1);

/// The most windows an answer names of those that opened, and of those that closed.
pub const MAX_WINDOWS_TOLD: usize = 64;

/// Whether something watched is still yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stillness {
    /// It is.
    Still,
    /// Its time is up, and it changed too short ago.
    NotStill,
    /// Not known yet: to look at again after this long.
    LookAgainIn(Duration),
}

/// Whether what was last drawn again at `last`, on the compositor's clock, has been still for
/// `quiet` at `now`, `until` ending the wait.
pub(super) fn stillness(
    last: Duration,
    quiet: Duration,
    until: Duration,
    now: Duration,
) -> Stillness {
    let due = last.saturating_add(quiet);
    if now >= due {
        Stillness::Still
    } else if now >= until {
        Stillness::NotStill
    } else {
        Stillness::LookAgainIn(due.min(until) - now)
    }
}

/// What is left of `time` to watch an action that waited for `waited` before it acted: both within
/// [`MAX_WAIT`]; none when what is left is under [`QUIET`].
fn time_left(time: Duration, waited: Duration) -> Duration {
    let left = time.min(MAX_WAIT.saturating_sub(waited));
    if left < QUIET { Duration::ZERO } else { left }
}

/// What an action may change, looked at from just before it acts.
#[derive(Debug)]
pub(super) struct Watching {
    /// The seat's newest event then.
    after: u64,
    /// The window its keyboard was on.
    keyboard_window: Option<WindowId>,
    /// Its outputs.
    outputs: Vec<Watch>,
    began: Duration,
    until: Duration,
    /// The bytes reserved for the answer's line.
    reserved: usize,
}

impl Watching {
    /// When something was last drawn again; when it began, if nothing was.
    fn last_drawn(&self) -> Duration {
        let drawn = self.outputs.iter().filter_map(Watch::last_drawn).max();
        drawn.unwrap_or(self.began)
    }
}

/// What acted, whose answer gives fields of its own.
#[derive(Debug)]
pub(super) enum Acted {
    /// The pointer, on the element it aimed at, if it did.
    Pointer {
        element: Option<Value>,
    },
    /// Fingers, those that it lifted as they were just before.
    Touch {
        lifted: Vec<FingerDescription>,
    },
    Keyboard,
}

/// An action done, to be answered.
#[derive(Debug)]
pub(super) struct Action {
    pub(super) seat: SeatId,
    /// The call's number.
    pub(super) number: u64,
    pub(super) acted: Acted,
    /// What it changes, looked at from just before it; none when that is not told.
    pub(super) watching: Option<Watching>,
}

/// An action whose answer waits for what it changes.
#[derive(Debug)]
pub(super) struct ActionWait {
    pub(super) key: u64,
    pub(super) asker: Asker,
    pub(super) seat: SeatId,
    number: u64,
    acted: Acted,
    watching: Watching,
    pub(super) timer: SourceKey,
}

impl ActionWait {
    /// The bytes reserved for its answer's line.
    pub(super) fn reserved(&self) -> usize {
        self.watching.reserved
    }
}

impl Server {
    /// Starts to watch what `asker`'s action on `seat` is about to change, for `watch_ms` at most.
    /// None for one that is not watched: [`Server::watch_time`] gives no time, or there is no room
    /// for one more call that waits. Refused as it refuses.
    pub(super) fn watch_action(
        &mut self,
        asker: &Asker,
        seat: SeatId,
        watch_ms: Option<u64>,
    ) -> Result<Option<Watching>, ToolResult> {
        let Some(time) = self.watch_time(watch_ms)? else {
            return Ok(None);
        };
        let Ok(reserved) = self.reserve_waiting(tools::action_reservation(asker.id())) else {
            return Ok(None);
        };
        // What happened before it is not its doing.
        self.record_events();
        let outputs = self.compositor.outputs();
        let began = self.compositor.now();
        Ok(Some(Watching {
            after: self.event_log.last_seq(seat),
            keyboard_window: self.compositor.keyboard_window(),
            outputs: outputs
                .into_iter()
                .map(|output| self.compositor.watch_output(output, None))
                .collect(),
            began,
            until: began + time,
            reserved,
        }))
    }

    /// How long an action is watched, asked `watch_ms`: none for 0 and on a manual clock. Refused
    /// past [`MAX_WAIT`], under [`QUIET`], in which nothing can be told still, and asked for on a
    /// manual clock.
    pub(super) fn watch_time(&self, watch_ms: Option<u64>) -> Result<Option<Duration>, ToolResult> {
        let time = watch_ms.map_or(WATCH, Duration::from_millis);
        if time.is_zero() {
            return Ok(None);
        }
        if !(QUIET..=MAX_WAIT).contains(&time) {
            return Err(ToolResult::failed(format!(
                "watch_ms is 0, to answer at once, or from {} to {}",
                QUIET.as_millis(),
                MAX_WAIT.as_millis()
            )));
        }
        if self.compositor.clock_mode() == ClockMode::Manual {
            return match watch_ms {
                None => Ok(None),
                Some(_) => Err(ToolResult::failed(
                    "watch_ms needs the real clock: nothing is drawn on a manual one until \
                     `clock advance`",
                )),
            };
        }
        Ok(Some(time))
    }

    /// `watch_ms` as an action asks it that waited for `waited` before it acts: cut so that both
    /// waits together last [`MAX_WAIT`] at most, which is what a front and a client count on.
    pub(super) fn watch_ms_left(&self, watch_ms: Option<u64>, waited: Duration) -> Option<u64> {
        match self.watch_time(watch_ms) {
            Ok(Some(time)) => Some(time_left(time, waited).as_millis() as u64),
            _ => watch_ms,
        }
    }

    /// Has the answer to `asker`'s `action` wait until what it changes is still: none, or the
    /// answer now for one that is not watched.
    pub(super) fn answer_action(&mut self, asker: &Asker, action: Action) -> Option<ToolResult> {
        let Action {
            seat,
            number,
            acted,
            watching,
        } = action;
        let Some(watching) = watching else {
            return Some(ToolResult::done(self.acted_json(&acted, number)));
        };
        let key = self.next_wait;
        self.next_wait += 1;
        let first = QUIET.min(watching.until.saturating_sub(watching.began));
        match self.arm_wait_timer(key, first, Source::WaitingCall) {
            Ok(timer) => {
                self.action_waits.push(ActionWait {
                    key,
                    asker: asker.clone(),
                    seat,
                    acted,
                    number,
                    watching,
                    timer,
                });
                None
            }
            // It acted: it is told so, whatever the timers do.
            Err(error) => {
                tracing::warn!(%error, "what an action changes cannot be watched");
                Some(ToolResult::done(self.acted_json(&acted, number)))
            }
        }
    }

    /// Looks at the action at `index`, whose timer rang: answers it once what it changed is still
    /// or its time is up; else has its timer ring when that may be.
    pub(super) fn look_at_action(&mut self, index: usize) {
        let wait = &self.action_waits[index];
        let watching = &wait.watching;
        let now = self.compositor.now();
        let still = match stillness(watching.last_drawn(), QUIET, watching.until, now) {
            Stillness::Still => true,
            Stillness::NotStill => false,
            Stillness::LookAgainIn(after) => {
                match self.arm_wait_timer(wait.key, after, Source::WaitingCall) {
                    Ok(timer) => {
                        self.action_waits[index].timer = timer;
                        return;
                    }
                    Err(error) => {
                        tracing::warn!(%error, "an action's answer waits no longer");
                        false
                    }
                }
            }
        };
        let wait = self.action_waits.remove(index);
        self.record_events();
        let mut answer = self.acted_json(&wait.acted, wait.number);
        answer["changed"] = self.changed_json(wait.seat, &wait.watching, still);
        self.answer_waited(wait.asker, wait.watching.reserved, ToolResult::done(answer));
    }

    /// What changed on `seat` since `watching` began, as an action's answer tells it.
    fn changed_json(&self, seat: SeatId, watching: &Watching, still: bool) -> Value {
        let windows = |kind: Kind| -> Vec<u64> {
            let told = self
                .event_log
                .read(seat, watching.after, Some(&[kind]), MAX_WINDOWS_TOLD);
            let windows = told.events.iter().filter_map(|event| event.window);
            windows.map(|window| window.0).collect()
        };
        let (opened, closed) = (windows(Kind::WindowOpened), windows(Kind::WindowClosed));
        let focused = self.compositor.keyboard_window();
        let focus_moved = focused != watching.keyboard_window;
        let mut regions = Vec::new();
        for watch in &watching.outputs {
            let output = watch.output();
            // An output removed since shows nothing.
            let Some(scale) = self.compositor.output_scale(output) else {
                continue;
            };
            for rect in watch.rects() {
                regions.push(tools::region_json(output, rect, scale));
            }
        }
        tools::changed_json(&tools::Changed {
            opened,
            closed,
            focus_moved,
            keyboard_window: focused,
            regions,
            still,
        })
    }

    /// The answer's own fields to action number `number`, as they are now.
    pub(super) fn acted_json(&self, acted: &Acted, number: u64) -> Value {
        match acted {
            Acted::Pointer { element } => {
                let pointer = self.compositor.pointer();
                tools::pointer_done_json(&pointer, number, element.as_ref())
            }
            Acted::Touch { lifted } => {
                tools::touch_done_json(&self.compositor.fingers(), lifted, number)
            }
            Acted::Keyboard => json!({
                "call": number,
                "keyboard_window": self.compositor.keyboard_window().map(|window| window.0),
                "text_field": self.compositor.text_field_enabled(),
            }),
        }
    }

    /// Refuses a press aimed at what a capture shows at its image's point (`x`, `y`), when what
    /// that pixel shows was drawn again since the capture, as the look kept on its output from its
    /// frame on says. `place` is that point on the output: the refusal gives the call that presses
    /// there all the same, since a window that draws itself whole at each blink of a caret has every
    /// capture refused.
    pub(super) fn refuse_stale(
        &self,
        capture: u64,
        recent: &super::captures::RecentCapture,
        (x, y): (f64, f64),
        place: (f64, f64),
    ) -> Result<(), yuna_core::Error> {
        let Some(scale) = self.compositor.output_scale(recent.mapping.output) else {
            return Ok(());
        };
        let pixel = pixels_under(&recent.mapping, (x, y), scale);
        let Some(changed) = recent.changes.drawn_again_in(pixel) else {
            return Ok(());
        };
        let output = recent.mapping.output;
        let region = tools::region_json(output, changed, scale);
        let (at_x, at_y) = place;
        Err(yuna_core::Error::Refused(format!(
            "nothing was pressed: what capture {capture} shows at ({x}, {y}) may have been drawn \
             again since, as was {region}, in whole or in part. Look at a new capture. If what you \
             aim at is still there, press it by its name (pointer), or by its place, whatever it shows then: \
             x {at_x}, y {at_y}, output {}, without capture. A window with a blinking caret may \
             draw itself whole all the time, and refuse every capture's",
            output.0
        )))
    }
}

/// The physical pixels of an output of `scale` that the pixel under point (`x`, `y`) of an image
/// mapped by `mapping` shows, one at least.
fn pixels_under(mapping: &yuna_core::CaptureMapping, (x, y): (f64, f64), scale: f64) -> PixelRect {
    let span = |origin: f64, at: f64| {
        let start = (origin + at.floor() * mapping.units_per_pixel) * scale;
        let end = start + mapping.units_per_pixel * scale;
        // A pixel's edges on the grid count as on it.
        let (first, last) = ((start + 1e-6).floor().max(0.0), (end - 1e-6).ceil());
        (first as u32, ((last - first).max(1.0)) as u32)
    };
    let ((x, width), (y, height)) = (span(mapping.x, x), span(mapping.y, y));
    PixelRect {
        x,
        y,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use yuna_types::OutputId;

    use super::*;

    const fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn still_once_quiet_and_never_past_its_time() {
        let at = |last, now| stillness(ms(last), ms(100), ms(1_000), ms(now));
        assert_eq!(at(0, 0), Stillness::LookAgainIn(ms(100)));
        assert_eq!(at(0, 100), Stillness::Still);
        assert_eq!(at(60, 100), Stillness::LookAgainIn(ms(60)));
        assert_eq!(
            at(950, 960),
            Stillness::LookAgainIn(ms(40)),
            "its time ends first"
        );
        assert_eq!(at(950, 1_000), Stillness::NotStill);
        assert_eq!(at(900, 1_000), Stillness::Still);
    }

    #[test]
    fn an_action_that_waited_is_watched_for_what_is_left() {
        let left = |time, waited| time_left(ms(time), ms(waited));
        assert_eq!(left(1_000, 5_000), ms(1_000));
        assert_eq!(left(1_000, 49_400), ms(600));
        assert_eq!(left(50_000, 20_000), ms(30_000));
        assert_eq!(left(1_000, 49_901), ms(0), "too little to be still in");
        assert_eq!(left(1_000, 54_000), ms(0));
    }

    #[test]
    fn a_pixel_of_an_image_is_the_pixels_it_shows() {
        let mapping = |units_per_pixel| yuna_core::CaptureMapping {
            output: OutputId(1),
            x: 10.0,
            y: 20.0,
            units_per_pixel,
            width: 100,
            height: 100,
            end_x: 1_000.0,
            end_y: 1_000.0,
        };
        let rect = |x, y, width, height| PixelRect {
            x,
            y,
            width,
            height,
        };
        // At scale 1.5 a logical unit shows two pixels, or one and two halves.
        assert_eq!(
            pixels_under(&mapping(1.0), (0.9, 0.0), 1.5),
            rect(15, 30, 2, 2)
        );
        assert_eq!(
            pixels_under(&mapping(1.0), (1.0, 1.0), 1.5),
            rect(16, 31, 2, 2)
        );
        // The physical size: one for one.
        assert_eq!(
            pixels_under(&mapping(1.0 / 1.5), (3.0, 4.5), 1.5),
            rect(18, 34, 1, 1)
        );
        // An image three times smaller.
        assert_eq!(
            pixels_under(&mapping(3.0), (2.0, 0.0), 1.0),
            rect(16, 20, 3, 3)
        );
    }
}
