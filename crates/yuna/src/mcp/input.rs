//! The `pointer` and `keyboard` tools
//! ([ADR-0095](../../../../docs/adr/0095-an-agents-seat-through-mcp-its-tools-input-keyboard-layouts-and-closing.md)):
//! a seat's pointer moved, pressed, released, clicked and scrolled, and its keys pressed,
//! released and tapped, text typed and composed, its layout changed.
//!
//! The compositor does what each action asks; this module reads the call, finds the place it
//! names, on one of the seat's outputs or in one of its last captures' images (`captures.rs`
//! keeps them), and tells the result.
//!
//! **A release waits for an X11 program.** GTK and Qt start a drag at the first motion of a press,
//! and look for its target at each: released in the round of that motion, an X11 program would
//! drop on a window hidden under the pointer's, or nowhere
//! ([ADR-0231](../../../../docs/adr/0231-mcps-release-waits-for-an-x11-programs-drag-to-settle.md)).
//! So a `release` of a button held on an X11 window, its pointer moved since the press, waits
//! ([`HeldRelease`]), as a hand that stops before it lets go: with no drag, until [`START_TIME`]
//! after the motion; with a drag, until it has been seen settled for [`SETTLED_FOR`], or
//! [`SETTLE_LIMIT`] after the motion if it is not. The requests after it wait too. On real time,
//! whatever the compositor's clock: the program runs on it.

use std::time::{Duration, Instant};

use calloop::RegistrationToken;
use serde_json::{Map, Value, json};
use yuna_types::{OutputId, SeatId};

use super::Server;
use super::captures::RECENT_CAPTURES;
use super::protocol::Revision;
use super::tools::{self, ButtonCall, KeyboardCall, PointerCall, ToolResult};
use crate::rest::Source;
use crate::xwayland::X11Press;
use crate::{Error, KeyboardLayout, PointerDescription};

/// How long an X11 program has to start its drag at a motion before its press is released.
const START_TIME: Duration = Duration::from_millis(200);

/// How long an X11 program whose drag is settled has to read what its target answered before its
/// press is released.
const SETTLED_FOR: Duration = Duration::from_millis(100);

/// How long after the pointer's last motion an X11 program's press is released though its drag has
/// not settled: a Wayland window that never accepts it costs that.
const SETTLE_LIMIT: Duration = Duration::from_secs(1);

/// A `release` that waits for an X11 program: its request, and what it releases.
pub(super) struct HeldRelease {
    id: Value,
    revision: Revision,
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
    /// Answers a `pointer` call of request `id`; none for a release that waits for an X11 program,
    /// answered by [`Server::finish_release_when_settled`].
    pub(super) fn pointer(
        &mut self,
        id: &Value,
        revision: Revision,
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
        let (number, result) = self.numbered(|server| match call {
            PointerCall::Get { .. } => Ok(server.compositor.pointer(seat)),
            PointerCall::Move {
                x,
                y,
                output,
                capture,
                ..
            } => server
                .place(seat, x, y, output, capture)
                .and_then(|(output, x, y)| server.move_pointer(seat, output, x, y)),
            PointerCall::Press(button) => server.move_first(seat, &button).and_then(|()| {
                server.last_moves.remove(&seat);
                server
                    .compositor
                    .pointer_button(seat, button.button.code(), true)
            }),
            // Released below, now or once an X11 program answered the motion.
            PointerCall::Release(button) => server
                .move_first(seat, &button)
                .map(|()| server.compositor.pointer(seat)),
            PointerCall::Click(button) => server.move_first(seat, &button).and_then(|()| {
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
                .move_to(seat, x, y, output, capture)
                .and_then(|()| server.compositor.pointer_scroll(seat, dx, dy)),
        });
        if let (Some(button), Ok(_)) = (releases, &result) {
            let moved = self.last_moves.get(&seat).copied();
            let held = HeldRelease {
                id: id.clone(),
                revision,
                number,
                seat,
                button,
                moved: moved.unwrap_or_else(Instant::now),
                settled: None,
                timer: None,
            };
            if moved.is_some() && self.compositor.x11_press(seat, button).is_some() {
                self.held_release = Some(held);
                self.finish_release_when_settled();
                return None;
            }
            return Some(self.release(&held));
        }
        Some(pointer_result(number, result))
    }

    /// Releases the button of the `release` that waits, and answers it, once its wait is over (the
    /// module's documentation says when); else has the loop wake by then. Each round looks again, since a drag's news comes from the X11 manager
    /// and the Wayland window under the pointer, in rounds of their own.
    pub(super) fn finish_release_when_settled(&mut self) {
        let Some(mut held) = self.held_release.take() else {
            return;
        };
        let now = Instant::now();
        let press = self.compositor.x11_press(held.seat, held.button);
        held.settled = match press {
            Some(X11Press::Settled) => held.settled.or(Some(now)),
            _ => None,
        };
        let due = match (press, held.settled) {
            // The X11 window is gone: nothing is left to wait for.
            (None, _) => now,
            (Some(X11Press::NoDrag), _) => held.moved + START_TIME,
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
                Err(error) => tracing::warn!(%error, "a release cannot wait for an X11 program"),
            }
        }
        let result = self.release(&held);
        self.queue_tool_reply(held.id, held.revision, result);
    }

    /// Releases `held`'s button now.
    fn release(&mut self, held: &HeldRelease) -> ToolResult {
        self.compositor.set_input_call(Some(held.number));
        let result = self
            .compositor
            .pointer_button(held.seat, held.button, false);
        self.compositor.set_input_call(None);
        pointer_result(held.number, result)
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
    fn move_first(&mut self, seat: SeatId, button: &ButtonCall) -> Result<(), Error> {
        self.move_to(seat, button.x, button.y, button.output, button.capture)
    }

    /// Moves `seat`'s pointer to (`x`, `y`), on `output` or in `capture`'s image, when both are
    /// given; refused for one without the other.
    fn move_to(
        &mut self,
        seat: SeatId,
        x: Option<f64>,
        y: Option<f64>,
        output: Option<u64>,
        capture: Option<u64>,
    ) -> Result<(), Error> {
        match (x, y) {
            (Some(x), Some(y)) => {
                let (output, x, y) = self.place(seat, x, y, output, capture)?;
                self.move_pointer(seat, output, x, y).map(|_| ())
            }
            (None, None) if output.is_none() && capture.is_none() => Ok(()),
            _ => Err(Error::Refused("give x and y together".to_owned())),
        }
    }

    /// The output and logical place a call's (`x`, `y`) name: on `output`, or, with `capture`,
    /// a point of that capture's image, mapped to its output. Refused for both given, a capture
    /// not among the seat's last [`RECENT_CAPTURES`], and a point off its image.
    fn place(
        &self,
        seat: SeatId,
        x: f64,
        y: f64,
        output: Option<u64>,
        capture: Option<u64>,
    ) -> Result<(Option<OutputId>, f64, f64), Error> {
        let Some(capture) = capture else {
            return Ok((output.map(OutputId), x, y));
        };
        if output.is_some() {
            return Err(Error::Refused(
                "give a capture or an output, not both".to_owned(),
            ));
        }
        let mapping = self
            .recent_captures
            .get(&seat)
            .and_then(|recent| recent.iter().find(|(id, _)| *id == capture))
            .map(|(_, mapping)| *mapping)
            .ok_or_else(|| {
                Error::Refused(format!(
                    "no capture {capture} among seat {}'s last {RECENT_CAPTURES}: capture again",
                    seat.0
                ))
            })?;
        let (logical_x, logical_y) = mapping.to_logical(x, y).ok_or_else(|| {
            Error::Refused(format!(
                "({x}, {y}) is off capture {capture}'s {} × {} pixels",
                mapping.width, mapping.height
            ))
        })?;
        Ok((Some(mapping.output), logical_x, logical_y))
    }

    pub(super) fn keyboard(&mut self, arguments: Map<String, Value>) -> ToolResult {
        let call: KeyboardCall = match tools::arguments(arguments) {
            Ok(call) => call,
            Err(reason) => return ToolResult::failed(reason),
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
        let tells_layout = matches!(call, KeyboardCall::Get { .. } | KeyboardCall::Layout { .. });
        let seat = match self.agent_seat(seat) {
            Ok(seat) => seat,
            Err(failed) => return failed,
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
            return ToolResult::failed(failed_call(&error, number));
        }
        let mut told = json!({
            "call": number,
            "keyboard_window": self.compositor.keyboard_window(seat).map(|window| window.0),
            "text_field": self.compositor.text_field_enabled(seat),
        });
        if tells_layout && let Some(layout) = self.compositor.keyboard_layout(seat) {
            told["layout"] = json!(layout.layout);
            told["variant"] = json!(layout.variant);
            told["options"] = json!(layout.options);
        }
        ToolResult::done(told)
    }
}

/// What an input call that failed tells: why, and its number, which the inputs it sent before it
/// failed name in `frames`, a click's press before its refused release for one.
fn failed_call(error: &Error, number: u64) -> String {
    format!("{error} (call {number})")
}

/// The result of `pointer` call `number`: where the pointer is, or why the call failed.
fn pointer_result(number: u64, result: Result<PointerDescription, Error>) -> ToolResult {
    match result {
        Ok(pointer) => ToolResult::done(json!({
            "pointer": tools::pointer_json(&pointer),
            "call": number,
        })),
        Err(error) => ToolResult::failed(failed_call(&error, number)),
    }
}
