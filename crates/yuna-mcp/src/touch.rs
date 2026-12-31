//! The `touch` tool ([the rules](../../../docs/rules/touch.md)): fingers put on a seat's touchscreen,
//! moved and lifted, one or several at once, and what became of each told.
//!
//! The compositor does what a call asks, whole or not at all; this module finds the places that it
//! names, as `pointer` does (`input.rs`), and tells the fingers down, and those that the call lifted.

use serde_json::{Map, Value};
use yuna_core::{Error, FingerDescription, FingerPlace, TouchStep};
use yuna_types::SeatId;

use super::Server;
use super::asker::Asker;
use super::input::{Aim, Point, failed_call};
use super::tools::{self, FingerAim, ToolResult, TouchAction, TouchCall};
use super::watching::{Acted, Action};

impl Server {
    /// Answers a `touch` call of `asker`'s; none while what it changes is not still.
    pub(super) fn touch(
        &mut self,
        asker: &Asker,
        arguments: Map<String, Value>,
    ) -> Option<ToolResult> {
        let read = tools::arguments(arguments).and_then(|call: TouchCall| {
            let aims = call.aims()?;
            Ok((call, aims))
        });
        let (call, aims) = match read {
            Ok(read) => read,
            Err(reason) => return Some(ToolResult::failed(reason)),
        };
        let seat = match self.agent_seat(call.seat) {
            Ok(seat) => seat,
            Err(failed) => return Some(failed),
        };
        // Reading changes nothing: it is answered now.
        let watch_ms = match call.action {
            TouchAction::Get => Some(0),
            _ => call.watch_ms,
        };
        let watching = match self.watch_action(asker, seat, watch_ms) {
            Ok(watching) => watching,
            Err(refused) => return Some(refused),
        };
        let (number, result) = self.numbered(|server| server.do_touch(seat, &call, &aims));
        match result {
            Ok(lifted) => {
                let action = Action {
                    seat,
                    number,
                    acted: Acted::Touch { lifted },
                    watching,
                };
                self.answer_action(asker, action)
            }
            Err(error) => Some(ToolResult::failed(failed_call(&error, number))),
        }
    }

    /// Does `call`, of these fingers: those that it lifted, as they were just before.
    fn do_touch(
        &mut self,
        seat: SeatId,
        call: &TouchCall,
        aims: &[FingerAim],
    ) -> Result<Vec<FingerDescription>, Error> {
        let aim = match call.action {
            TouchAction::Down | TouchAction::Tap => Aim::AtWhatItShows,
            _ => Aim::Anywhere,
        };
        let mut places = Vec::new();
        for &FingerAim { finger, at } in aims {
            if let Some((x, y)) = at {
                let point = Point {
                    x,
                    y,
                    output: call.output,
                    capture: call.capture,
                };
                let (output, x, y) = self.place(seat, point, aim)?;
                places.push(FingerPlace {
                    finger,
                    output,
                    x,
                    y,
                });
            }
        }
        let named: Vec<u32> = aims.iter().map(|aim| aim.finger).collect();
        match call.action {
            TouchAction::Get => Ok(Vec::new()),
            TouchAction::Down => {
                self.compositor.touch(TouchStep::Down(&places))?;
                Ok(Vec::new())
            }
            TouchAction::Move => {
                self.compositor.touch(TouchStep::Move(&places))?;
                Ok(Vec::new())
            }
            TouchAction::Up => self.lift(&named),
            TouchAction::Tap => {
                self.compositor.touch(TouchStep::Down(&places))?;
                self.lift(&named)
            }
            TouchAction::Cancel => {
                let taken = self.compositor.fingers();
                self.compositor.touch(TouchStep::Cancel)?;
                Ok(taken)
            }
        }
    }

    fn lift(&mut self, fingers: &[u32]) -> Result<Vec<FingerDescription>, Error> {
        let mut lifted = self.compositor.fingers();
        lifted.retain(|it| fingers.contains(&it.finger));
        self.compositor.touch(TouchStep::Up(fingers))?;
        Ok(lifted)
    }
}
