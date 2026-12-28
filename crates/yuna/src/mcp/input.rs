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
use super::accessibility::Aimed;
use super::asker::Asker;
use super::captures::RECENT_CAPTURES;
use super::tools::{
    self, AccessibilityCall, ElementAim, KeyboardCall, PointerAction, PointerCall, Target,
    ToolResult,
};
use super::watching::{Acted, Action, Watching};
use crate::rest::Source;
use crate::xwayland::HeldPress;
use crate::{Error, KeyboardLayout};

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

/// A point a call names, on one of its seat's outputs or in one of its last captures' images.
#[derive(Debug, Clone, Copy)]
pub(super) struct Point {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) output: Option<u64>,
    pub(super) capture: Option<u64>,
}

/// A `release` that waits for a drag: its request, and what it releases.
pub(super) struct HeldRelease {
    asker: Asker,
    /// The call it ends, whose number its motion and its release both name.
    action: Action,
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
    /// Answers a `pointer` call; none for one that waits: for the element it aims at
    /// (`accessibility/aiming.rs`), for a drag, answered by
    /// [`Server::finish_release_when_settled`], or for what it changes to be still.
    pub(super) fn pointer(
        &mut self,
        asker: &Asker,
        arguments: Map<String, Value>,
    ) -> Option<ToolResult> {
        let call: PointerCall = match tools::arguments(arguments) {
            Ok(call) => call,
            Err(reason) => return Some(ToolResult::failed(reason)),
        };
        let target = match call.target() {
            Ok(target) => target,
            Err(reason) => return Some(ToolResult::failed(reason)),
        };
        let seat = match self.agent_seat(call.seat) {
            Ok(seat) => seat,
            Err(failed) => return Some(failed),
        };
        let place = match target {
            Target::Here => None,
            Target::Point {
                x,
                y,
                output,
                capture,
            } => Some(Point {
                x,
                y,
                output,
                capture,
            }),
            Target::Element(aim) => return self.aim_at_element(asker, seat, call, aim),
        };
        self.act_with_pointer(asker, seat, &call, place, None)
    }

    /// Has `call` wait for the element that `aim` describes, on `seat`: a failure now, or none.
    fn aim_at_element(
        &mut self,
        asker: &Asker,
        seat: SeatId,
        call: PointerCall,
        aim: ElementAim,
    ) -> Option<ToolResult> {
        // Refused now rather than once the element is ready.
        if let Err(refused) = self.watch_time(call.watch_ms) {
            return Some(refused);
        }
        let reserved = match self.reserve_waiting(tools::action_reservation(asker.id())) {
            Ok(reserved) => reserved,
            Err(refused) => return Some(refused),
        };
        let found = AccessibilityCall {
            seat: seat.0,
            window: aim.window,
            pid: aim.pid,
            name: aim.name,
            role: aim.role,
            states: Vec::new(),
            max_nodes: None,
            wait_ms: aim
                .wait_ms
                .unwrap_or(tools::DEFAULT_STILL_WAIT.as_millis() as u64),
        };
        self.accessibility
            .aim(asker, reserved, found, call, &self.compositor)
    }

    /// Does an action at the centre of the element it aimed at, now ready, and answers it, unless it
    /// waits for more.
    pub(super) fn act_on_element(&mut self, aimed: Aimed) {
        let Aimed {
            asker,
            reserved,
            seat,
            mut action,
            element,
            asked,
        } = aimed;
        action.watch_ms = self.watch_ms_left(action.watch_ms, asked.elapsed());
        let place = Point {
            x: element.centre.0,
            y: element.centre.1,
            output: Some(element.output.0),
            capture: None,
        };
        let told = Some(element.told);
        if let Some(result) = self.act_with_pointer(&asker, seat, &action, Some(place), told) {
            self.answer_waited(asker, reserved, result);
        }
    }

    /// Does `call` on `seat` for `asker`, at `place` if given: its answer, none when it waits.
    /// `element` is the one it aimed at, as its answer tells it.
    pub(super) fn act_with_pointer(
        &mut self,
        asker: &Asker,
        seat: SeatId,
        call: &PointerCall,
        place: Option<Point>,
        element: Option<Value>,
    ) -> Option<ToolResult> {
        // Reading changes nothing: it is answered now.
        let watch_ms = match call.action {
            PointerAction::Get => Some(0),
            _ => call.watch_ms,
        };
        let watching = match self.watch_action(asker, seat, watch_ms) {
            Ok(watching) => watching,
            Err(refused) => return Some(refused),
        };
        let aim = match call.action {
            PointerAction::Press | PointerAction::Click => Aim::AtWhatItShows,
            _ => Aim::Anywhere,
        };
        let (number, result) = self.numbered(|server| {
            if let Some(place) = place {
                let (output, x, y) = server.place(seat, place, aim)?;
                server.move_pointer(seat, output, x, y)?;
            }
            let code = call.button_code();
            match call.action {
                // Released below, now or once the program answered the motion.
                PointerAction::Get | PointerAction::Move | PointerAction::Release => Ok(()),
                PointerAction::Press => {
                    server.last_moves.remove(&seat);
                    server.compositor.pointer_button(seat, code, true)
                }
                PointerAction::Click => {
                    server.compositor.pointer_button(seat, code, true)?;
                    server.compositor.pointer_button(seat, code, false)
                }
                PointerAction::Scroll => {
                    let (dx, dy) = (call.dx.unwrap_or(0.0), call.dy.unwrap_or(0.0));
                    server.compositor.pointer_scroll(seat, dx, dy)
                }
            }
        });
        let action = Action {
            seat,
            number,
            acted: Acted::Pointer { element },
            watching,
        };
        if call.action == PointerAction::Release && result.is_ok() {
            let button = call.button_code();
            let moved = self.last_moves.get(&seat).copied();
            let held = HeldRelease {
                asker: asker.clone(),
                action,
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
        self.pointer_done(asker, action, result)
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
        let press = self.compositor.held_press(held.action.seat, held.button);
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

    /// The bytes reserved for the answer of the `release` that waits for a drag, if one waits and is
    /// watched.
    pub(super) fn held_reservation(&self) -> Option<usize> {
        let held = self.held_release.as_ref()?;
        held.action.watching.as_ref().map(Watching::reserved)
    }

    /// Has the `release` that waits for a drag end with its button's, if `asker`, which left, asked
    /// it: the button is still released, and nobody is told what that changes.
    pub(super) fn unwatch_held_release(&mut self, asker: &Asker) {
        if let Some(held) = &mut self.held_release
            && held.asker.is_of(asker)
        {
            held.action.watching = None;
        }
    }

    /// Releases `held`'s button now: who asked it, and its answer, none while what it changes is
    /// not still.
    fn release(&mut self, held: HeldRelease) -> (Asker, Option<ToolResult>) {
        let HeldRelease {
            asker,
            action,
            button,
            ..
        } = held;
        self.compositor.set_input_call(Some(action.number));
        let result = self.compositor.pointer_button(action.seat, button, false);
        self.compositor.set_input_call(None);
        let answer = self.pointer_done(&asker, action, result);
        (asker, answer)
    }

    /// The answer to `asker`'s `action` of the pointer, which gave `result`: why it failed; or
    /// where the pointer is, none now if it waits for what the action changes.
    fn pointer_done(
        &mut self,
        asker: &Asker,
        action: Action,
        result: Result<(), Error>,
    ) -> Option<ToolResult> {
        match result {
            Ok(()) => self.answer_action(asker, action),
            Err(error) => Some(ToolResult::failed(failed_call(&error, action.number))),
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
    ) -> Result<(), Error> {
        self.compositor.pointer_move(seat, output, x, y)?;
        self.last_moves.insert(seat, Instant::now());
        Ok(())
    }

    /// The output and logical place a call's (`x`, `y`) name: on `output`, or, with `capture`,
    /// a point of that capture's image, mapped to its output. Refused for both given, a capture
    /// not among the seat's last [`RECENT_CAPTURES`], a point off its image, and one aimed at what
    /// the image shows there once that was drawn again (`watching.rs`).
    fn place(
        &self,
        seat: SeatId,
        Point {
            x,
            y,
            output,
            capture,
        }: Point,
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
            self.refuse_stale(capture, recent, (x, y), (logical_x, logical_y))?;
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
            let action = Action {
                seat,
                number,
                acted: Acted::Keyboard,
                watching,
            };
            return self.answer_action(asker, action);
        }
        let mut told = self.acted_json(seat, &Acted::Keyboard, number);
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
