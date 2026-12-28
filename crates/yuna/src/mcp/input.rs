//! The `pointer` and `keyboard` tools
//! ([ADR-0095](../../../../docs/adr/0095-an-agents-seat-through-mcp-its-tools-input-keyboard-layouts-and-closing.md)):
//! a seat's pointer moved, pressed, released, clicked and scrolled, and its keys pressed,
//! released and tapped, text typed and composed, its layout changed.
//!
//! The compositor does what each action asks; this module reads the call, finds the place it
//! names, on one of the seat's outputs or in one of its last captures' images (`captures.rs`
//! keeps them), and tells the result, once what the action changed is still (`watching.rs`).
//!
//! **A release waits for a drag.** Toolkits start a drag at the first motion of a press: released
//! in the round of that motion, a Wayland program would start none, and an X11 one would drop on a
//! window hidden under the pointer's, or nowhere
//! ([ADR-0232](../../../../docs/adr/0232-mcps-release-waits-for-a-drag-to-settle-an-x11-programs-or-a-wayland-ones.md)).
//! So a `release` of a button held on a window whose program may start a drag, its pointer moved
//! since the press, waits ([`HeldRelease`]), as a hand that stops before it lets go: with no drag,
//! until [`START_TIME`] after the motion; with a drag, until it has been seen settled for
//! [`SETTLED_FOR`], or [`SETTLE_LIMIT`] after the motion if it is not. The requests after it wait
//! too. On real time, whatever the compositor's clock: the program runs on it.

use std::time::{Duration, Instant};

use calloop::RegistrationToken;
use serde_json::{Map, Value, json};
use yuna_types::{OutputId, SeatId};

use super::Server;
use super::asker::Asker;
use super::captures::RECENT_CAPTURES;
use super::tools::{self, ButtonCall, KeyboardCall, PointerCall, ToolResult};
use super::watching::{Acted, Watching};
use crate::rest::Source;
use crate::xwayland::HeldPress;
use crate::{Error, KeyboardLayout, PointerDescription};

/// How long a program has to start its drag at a motion before its press is released.
const START_TIME: Duration = Duration::from_millis(200);

/// How long a program whose drag is settled has to read what its target answered before its
/// press is released.
const SETTLED_FOR: Duration = Duration::from_millis(100);

/// How long after the pointer's last motion a press is released though its drag has not
/// settled: a window that never accepts it costs that.
const SETTLE_LIMIT: Duration = Duration::from_secs(1);

/// What a call aims at with a point of a capture's image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Aim {
    /// That place of the output, whatever it shows now: a motion, a scroll, the end of a drag.
    Anywhere,
    /// What the image shows there: a press, refused once it was drawn again.
    AtWhatItShows,
}

/// A `release` that waits for a drag: its request, and what it releases.
pub(super) struct HeldRelease {
    asker: Asker,
    /// What it changes, looked at from before its motion.
    watching: Option<Watching>,
    /// The call's number, which its motion and its release both name.
    number: u64,
    seat: SeatId,
    /// The button's code.
    button: u32,
    /// When the pointer last moved.
    moved: Instant,
    /// When the drag was first seen settled; none while it is not, or while there is none.
    settled: Option<Instant>,
    /// The timer that wakes the loop for it, and when.
    timer: Option<(RegistrationToken, Instant)>,
}

impl Server {
    /// Answers a `pointer` call of request `id`; none for a release that waits for a drag,
    /// answered by [`Server::finish_release_when_settled`].
    pub(super) fn pointer(
        &mut self,
        asker: &Asker,
        arguments: Map<String, Value>,
    ) -> Option<ToolResult> {
        let call: PointerCall = match tools::arguments(arguments) {
            Ok(call) => call,
            Err(reason) => return Some(ToolResult::failed(reason)),
        };
        let seat = match &call {
            PointerCall::Get { seat }
            | PointerCall::Move { seat, .. }
            | PointerCall::Scroll { seat, .. } => *seat,
            PointerCall::Press(button)
            | PointerCall::Release(button)
            | PointerCall::Click(button) => button.seat,
        };
        let seat = match self.agent_seat(seat) {
            Ok(seat) => seat,
            Err(failed) => return Some(failed),
        };
        let releases = match &call {
            PointerCall::Release(button) => Some(button.button.code()),
            _ => None,
        };
        // Reading changes nothing: it is answered now.
        let watch_ms = match &call {
            PointerCall::Get { .. } => Some(0),
            PointerCall::Move { watch_ms, .. } | PointerCall::Scroll { watch_ms, .. } => *watch_ms,
            PointerCall::Press(button)
            | PointerCall::Release(button)
            | PointerCall::Click(button) => button.watch_ms,
        };
        let watching = match self.watch_action(asker, seat, watch_ms) {
            Ok(watching) => watching,
            Err(refused) => return Some(refused),
        };
        let (number, result) = self.numbered(|server| match call {
            PointerCall::Get { .. } => Ok(server.compositor.pointer(seat)),
            PointerCall::Move {
                x,
                y,
                output,
                capture,
                ..
            } => server
                .place(seat, x, y, output, capture, Aim::Anywhere)
                .and_then(|(output, x, y)| server.move_pointer(seat, output, x, y)),
            PointerCall::Press(button) => server
                .move_first(seat, &button, Aim::AtWhatItShows)
                .and_then(|()| {
                    server.last_moves.remove(&seat);
                    server
                        .compositor
                        .pointer_button(seat, button.button.code(), true)
                }),
            // Released below, now or once the program answered the motion.
            PointerCall::Release(button) => server
                .move_first(seat, &button, Aim::Anywhere)
                .map(|()| server.compositor.pointer(seat)),
            PointerCall::Click(button) => server
                .move_first(seat, &button, Aim::AtWhatItShows)
                .and_then(|()| {
                    let code = button.button.code();
                    server.compositor.pointer_button(seat, code, true)?;
                    server.compositor.pointer_button(seat, code, false)
                }),
            PointerCall::Scroll {
                dx,
                dy,
                x,
                y,
                output,
                capture,
                ..
            } => server
                .move_to(seat, (x, y), output, capture, Aim::Anywhere)
                .and_then(|()| server.compositor.pointer_scroll(seat, dx, dy)),
        });
        if let (Some(button), Ok(_)) = (releases, &result) {
            let moved = self.last_moves.get(&seat).copied();
            let held = HeldRelease {
                asker: asker.clone(),
                watching,
                number,
                seat,
                button,
                moved: moved.unwrap_or_else(Instant::now),
                settled: None,
                timer: None,
            };
            if moved.is_some() && self.compositor.held_press(seat, button).is_some() {
                self.held_release = Some(held);
                self.finish_release_when_settled();
                return None;
            }
            return self.release(held).1;
        }
        self.pointer_done(asker, seat, number, watching, result)
    }

    /// Releases the button of the `release` that waits, and answers it, once its wait is over (the
    /// module's documentation says when); else has the loop wake by then. Each round looks again,
    /// since a drag's news comes from its program, the window under the pointer and the X11
    /// manager, in rounds of their own.
    pub(super) fn finish_release_when_settled(&mut self) {
        let Some(mut held) = self.held_release.take() else {
            return;
        };
        let now = Instant::now();
        let press = self.compositor.held_press(held.seat, held.button);
        held.settled = match press {
            Some(HeldPress::Settled) => held.settled.or(Some(now)),
            _ => None,
        };
        let due = match (press, held.settled) {
            // The window is gone: nothing is left to wait for.
            (None, _) => now,
            (Some(HeldPress::NoDrag), _) => held.moved + START_TIME,
            (Some(_), Some(settled)) => settled + SETTLED_FOR,
            (Some(_), None) => held.moved + SETTLE_LIMIT,
        };
        let armed = held.timer.is_some_and(|(_, at)| at == due);
        if armed && now < due {
            self.held_release = Some(held);
            return;
        }
        if let Some((timer, _)) = held.timer.take() {
            self.compositor.loop_handle().remove(timer);
        }
        if now < due {
            let key = self.next_wait;
            self.next_wait += 1;
            match self.arm_wait_timer(key, due - now, Source::WaitingCall) {
                Ok(timer) => {
                    held.timer = Some((timer, due));
                    self.held_release = Some(held);
                    return;
                }
                Err(error) => tracing::warn!(%error, "a release cannot wait for a drag"),
            }
        }
        if let (asker, Some(result)) = self.release(held) {
            self.queue_tool_reply(asker, result);
        }
    }

    /// Releases `held`'s button now: who asked it, and its answer, none while what it changes is
    /// not still.
    fn release(&mut self, held: HeldRelease) -> (Asker, Option<ToolResult>) {
        self.compositor.set_input_call(Some(held.number));
        let result = self
            .compositor
            .pointer_button(held.seat, held.button, false);
        self.compositor.set_input_call(None);
        let HeldRelease {
            asker,
            watching,
            number,
            seat,
            ..
        } = held;
        let answer = self.pointer_done(&asker, seat, number, watching, result);
        (asker, answer)
    }

    /// The answer to `asker`'s `pointer` call `number` on `seat`, which gave `result`: why it
    /// failed; or where the pointer is, none now if it waits for what the call changes.
    fn pointer_done(
        &mut self,
        asker: &Asker,
        seat: SeatId,
        number: u64,
        watching: Option<Watching>,
        result: Result<PointerDescription, Error>,
    ) -> Option<ToolResult> {
        match result {
            Ok(_) => self.answer_action(asker, seat, Acted::Pointer, number, watching),
            Err(error) => Some(ToolResult::failed(failed_call(&error, number))),
        }
    }

    /// Runs `act`, the compositor's part of an input call, numbered: the inputs it sends name
    /// that number, which its result gives as `call` (`frame_record.rs`).
    fn numbered<T>(&mut self, act: impl FnOnce(&mut Server) -> T) -> (u64, T) {
        self.input_calls += 1;
        let number = self.input_calls;
        self.compositor.set_input_call(Some(number));
        let result = act(self);
        self.compositor.set_input_call(None);
        (number, result)
    }

    /// Moves `seat`'s pointer, and notes when.
    fn move_pointer(
        &mut self,
        seat: SeatId,
        output: Option<OutputId>,
        x: f64,
        y: f64,
    ) -> Result<PointerDescription, Error> {
        let pointer = self.compositor.pointer_move(seat, output, x, y)?;
        self.last_moves.insert(seat, Instant::now());
        Ok(pointer)
    }

    /// Moves `seat`'s pointer where a button call says, when it says.
    fn move_first(&mut self, seat: SeatId, button: &ButtonCall, aim: Aim) -> Result<(), Error> {
        let to = (button.x, button.y);
        self.move_to(seat, to, button.output, button.capture, aim)
    }

    /// Moves `seat`'s pointer to (`x`, `y`), on `output` or in `capture`'s image, when both are
    /// given; refused for one without the other.
    fn move_to(
        &mut self,
        seat: SeatId,
        to: (Option<f64>, Option<f64>),
        output: Option<u64>,
        capture: Option<u64>,
        aim: Aim,
    ) -> Result<(), Error> {
        match to {
            (Some(x), Some(y)) => {
                let (output, x, y) = self.place(seat, x, y, output, capture, aim)?;
                self.move_pointer(seat, output, x, y).map(|_| ())
            }
            (None, None) if output.is_none() && capture.is_none() => Ok(()),
            _ => Err(Error::Refused("give x and y together".to_owned())),
        }
    }

    /// The output and logical place a call's (`x`, `y`) name: on `output`, or, with `capture`,
    /// a point of that capture's image, mapped to its output. Refused for both given, a capture
    /// not among the seat's last [`RECENT_CAPTURES`], a point off its image, and one aimed at what
    /// the image shows there once that was drawn again (`watching.rs`).
    fn place(
        &self,
        seat: SeatId,
        x: f64,
        y: f64,
        output: Option<u64>,
        capture: Option<u64>,
        aim: Aim,
    ) -> Result<(Option<OutputId>, f64, f64), Error> {
        let Some(capture) = capture else {
            return Ok((output.map(OutputId), x, y));
        };
        if output.is_some() {
            return Err(Error::Refused(
                "give a capture or an output, not both".to_owned(),
            ));
        }
        let recent = self
            .recent_captures
            .get(&seat)
            .and_then(|recent| recent.iter().find(|recent| recent.id == capture))
            .ok_or_else(|| {
                Error::Refused(format!(
                    "no capture {capture} among seat {}'s last {RECENT_CAPTURES}: capture again",
                    seat.0
                ))
            })?;
        let mapping = recent.mapping;
        let (logical_x, logical_y) = mapping.to_logical(x, y).ok_or_else(|| {
            Error::Refused(format!(
                "({x}, {y}) is off capture {capture}'s {} × {} pixels",
                mapping.width, mapping.height
            ))
        })?;
        if aim == Aim::AtWhatItShows {
            self.refuse_stale(capture, recent, (x, y))?;
        }
        Ok((Some(mapping.output), logical_x, logical_y))
    }

    /// Answers a `keyboard` call of `asker`'s; none while what it changes is not still.
    pub(super) fn keyboard(
        &mut self,
        asker: &Asker,
        arguments: Map<String, Value>,
    ) -> Option<ToolResult> {
        let call: KeyboardCall = match tools::arguments(arguments) {
            Ok(call) => call,
            Err(reason) => return Some(ToolResult::failed(reason)),
        };
        let seat = match &call {
            KeyboardCall::Get { seat }
            | KeyboardCall::Press { seat, .. }
            | KeyboardCall::Release { seat, .. }
            | KeyboardCall::Tap { seat, .. }
            | KeyboardCall::Type { seat, .. }
            | KeyboardCall::Preedit { seat, .. }
            | KeyboardCall::Layout { seat, .. } => *seat,
        };
        // Neither draws anything of itself: they are answered now, with the layout.
        let tells_layout = matches!(call, KeyboardCall::Get { .. } | KeyboardCall::Layout { .. });
        let watch_ms = match &call {
            KeyboardCall::Get { .. } | KeyboardCall::Layout { .. } => Some(0),
            KeyboardCall::Press { watch_ms, .. }
            | KeyboardCall::Release { watch_ms, .. }
            | KeyboardCall::Tap { watch_ms, .. }
            | KeyboardCall::Type { watch_ms, .. }
            | KeyboardCall::Preedit { watch_ms, .. } => *watch_ms,
        };
        let seat = match self.agent_seat(seat) {
            Ok(seat) => seat,
            Err(failed) => return Some(failed),
        };
        let watching = match self.watch_action(asker, seat, watch_ms) {
            Ok(watching) => watching,
            Err(refused) => return Some(refused),
        };
        let (number, result) = self.numbered(|server| match call {
            KeyboardCall::Get { .. } => Ok(()),
            KeyboardCall::Press { key, .. } => server.compositor.key(seat, &key, true),
            KeyboardCall::Release { key, .. } => server.compositor.key(seat, &key, false),
            KeyboardCall::Tap { keys, .. } => server.compositor.tap_keys(seat, &keys),
            KeyboardCall::Type { text, .. } => server.compositor.type_text(seat, &text),
            KeyboardCall::Preedit { text, .. } => server.compositor.compose_text(seat, &text),
            KeyboardCall::Layout {
                layout,
                variant,
                options,
                ..
            } => {
                let layout = KeyboardLayout {
                    layout,
                    variant: variant.unwrap_or_default(),
                    options: options.unwrap_or_default(),
                };
                server.compositor.set_keyboard_layout(seat, layout)
            }
        });
        if let Err(error) = result {
            return Some(ToolResult::failed(failed_call(&error, number)));
        }
        if !tells_layout {
            return self.answer_action(asker, seat, Acted::Keyboard, number, watching);
        }
        let mut told = self.acted_json(seat, Acted::Keyboard, number);
        if let Some(layout) = self.compositor.keyboard_layout(seat) {
            told["layout"] = json!(layout.layout);
            told["variant"] = json!(layout.variant);
            told["options"] = json!(layout.options);
        }
        Some(ToolResult::done(told))
    }
}

/// What an input call that failed tells: why, and its number, which the inputs it sent before it
/// failed name in `frames`, a click's press before its refused release for one.
fn failed_call(error: &Error, number: u64) -> String {
    format!("{error} (call {number})")
}
