//! A surface that writes down what Smithay's seat tells it, as Smithay's own binding to Wayland
//! sends it: a `leave` ends its frame itself, and a surface destroyed is told nothing, but for the
//! end of what does not name it.

use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use smithay::backend::input::{AxisRelativeDirection, AxisSource, InputTime, KeyState};
use smithay::input::Seat;
use smithay::input::dnd::{DndAction, DndFocus, OfferData, Source, SourceMetadata};
use smithay::input::keyboard::{KeyboardTarget, KeysymHandle, ModifiersState};
use smithay::input::pointer::{
    AxisFrame, ButtonEvent, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
    GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent, GestureSwipeEndEvent,
    GestureSwipeUpdateEvent, MotionEvent, PointerTarget, RelativeMotionEvent,
};
use smithay::input::touch::{
    DownEvent, FrameMarker, MotionEvent as TouchMotion, OrientationEvent, ShapeEvent, TouchTarget,
    UpEvent,
};
use smithay::utils::{IsAlive, Logical, Point as Place, Serial};
use yuna_seat::{AxisScroll, DragId, Event, Scroll, ScrollSource};
use yuna_types::{ClientId, Point, SurfaceId};

use crate::{State, modifiers};

/// Whether a surface and its client still exist.
#[derive(Debug, Default)]
pub struct Life(AtomicU8);

const SURFACE_GONE: u8 = 1;
const CLIENT_GONE: u8 = 2;

impl Life {
    pub(crate) fn end(&self, client_too: bool) {
        let gone = if client_too {
            CLIENT_GONE
        } else {
            SURFACE_GONE
        };
        self.0.fetch_max(gone, Ordering::Relaxed);
    }

    pub(crate) fn is_alive(&self) -> bool {
        self.0.load(Ordering::Relaxed) < SURFACE_GONE
    }

    fn has_client(&self) -> bool {
        self.0.load(Ordering::Relaxed) < CLIENT_GONE
    }
}

/// A surface of a client.
#[derive(Debug, Clone)]
pub struct Surface {
    pub(crate) id: SurfaceId,
    pub(crate) client: ClientId,
    pub(crate) life: Arc<Life>,
}

impl PartialEq for Surface {
    fn eq(&self, other: &Surface) -> bool {
        self.id == other.id
    }
}

impl IsAlive for Surface {
    fn alive(&self) -> bool {
        self.life.is_alive()
    }
}

impl Surface {
    fn say(&self, data: &mut State, event: Event) {
        if self.life.is_alive() {
            data.said.push(event);
        }
    }
}

fn duration(time: InputTime) -> Duration {
    Duration::from_micros(time.micros())
}

fn point(place: Place<f64, Logical>) -> Point {
    Point {
        x: place.x,
        y: place.y,
    }
}

impl PointerTarget<State> for Surface {
    fn enter(&self, _: &Seat<State>, data: &mut State, event: &MotionEvent) {
        data.told = Some((self.id, point(event.location)));
        let event = Event::PointerEnter {
            client: self.client,
            surface: self.id,
            serial: event.serial.into(),
            at: point(event.location),
        };
        self.say(data, event);
    }

    fn motion(&self, _: &Seat<State>, data: &mut State, event: &MotionEvent) {
        data.told = Some((self.id, point(event.location)));
        let event = Event::PointerMotion {
            client: self.client,
            time: duration(event.time),
            at: point(event.location),
        };
        self.say(data, event);
    }

    fn relative_motion(&self, _: &Seat<State>, _: &mut State, _: &RelativeMotionEvent) {}

    fn button(&self, _: &Seat<State>, data: &mut State, event: &ButtonEvent) {
        let event = Event::PointerButton {
            client: self.client,
            serial: event.serial.into(),
            time: duration(event.time),
            button: event.button,
            pressed: event.state == smithay::backend::input::ButtonState::Pressed,
        };
        self.say(data, event);
    }

    fn axis(&self, _: &Seat<State>, data: &mut State, frame: AxisFrame) {
        let steps = frame.v120.unwrap_or_default();
        let along = |value, steps_120, stop, direction| AxisScroll {
            value,
            steps_120,
            stop,
            inverted: matches!(direction, AxisRelativeDirection::Inverted),
        };
        let scroll = Scroll {
            source: frame.source.map(|source| match source {
                AxisSource::Wheel => ScrollSource::Wheel,
                AxisSource::Finger => ScrollSource::Finger,
                AxisSource::Continuous => ScrollSource::Continuous,
                AxisSource::WheelTilt => ScrollSource::WheelTilt,
            }),
            horizontal: along(
                frame.axis.0,
                steps.0,
                frame.stop.0,
                frame.relative_direction.0,
            ),
            vertical: along(
                frame.axis.1,
                steps.1,
                frame.stop.1,
                frame.relative_direction.1,
            ),
        };
        let event = Event::PointerScroll {
            client: self.client,
            time: duration(frame.time),
            scroll,
        };
        self.say(data, event);
    }

    fn frame(&self, _: &Seat<State>, data: &mut State) {
        // Yuna ends a frame after each call, those that told the pointer nothing too.
        let client = self.client;
        let began = matches!(
            data.said.last(),
            Some(
                Event::PointerEnter { .. }
                    | Event::PointerMotion { .. }
                    | Event::PointerButton { .. }
                    | Event::PointerScroll { .. }
            )
        );
        if began {
            self.say(data, Event::PointerFrame { client });
        }
    }

    fn gesture_swipe_begin(&self, _: &Seat<State>, _: &mut State, _: &GestureSwipeBeginEvent) {}
    fn gesture_swipe_update(&self, _: &Seat<State>, _: &mut State, _: &GestureSwipeUpdateEvent) {}
    fn gesture_swipe_end(&self, _: &Seat<State>, _: &mut State, _: &GestureSwipeEndEvent) {}
    fn gesture_pinch_begin(&self, _: &Seat<State>, _: &mut State, _: &GesturePinchBeginEvent) {}
    fn gesture_pinch_update(&self, _: &Seat<State>, _: &mut State, _: &GesturePinchUpdateEvent) {}
    fn gesture_pinch_end(&self, _: &Seat<State>, _: &mut State, _: &GesturePinchEndEvent) {}
    fn gesture_hold_begin(&self, _: &Seat<State>, _: &mut State, _: &GestureHoldBeginEvent) {}
    fn gesture_hold_end(&self, _: &Seat<State>, _: &mut State, _: &GestureHoldEndEvent) {}

    fn leave(&self, _: &Seat<State>, data: &mut State, serial: Serial, _: InputTime) {
        data.told = None;
        let client = self.client;
        let event = Event::PointerLeave {
            client,
            surface: self.id,
            serial: serial.into(),
        };
        self.say(data, event);
        self.say(data, Event::PointerFrame { client });
    }
}

impl KeyboardTarget<State> for Surface {
    fn enter(
        &self,
        _: &Seat<State>,
        data: &mut State,
        keys: Vec<KeysymHandle<'_>>,
        serial: Serial,
    ) {
        // Smithay keeps no order among them.
        let mut keys: Vec<u32> = keys.iter().map(|key| key.raw_code().raw() - 8).collect();
        keys.sort_unstable();
        let event = Event::KeyboardEnter {
            client: self.client,
            surface: self.id,
            serial: serial.into(),
            keys,
        };
        self.say(data, event);
    }

    fn leave(&self, _: &Seat<State>, data: &mut State, serial: Serial) {
        let event = Event::KeyboardLeave {
            client: self.client,
            surface: self.id,
            serial: serial.into(),
        };
        self.say(data, event);
    }

    fn key(
        &self,
        _: &Seat<State>,
        data: &mut State,
        key: KeysymHandle<'_>,
        state: KeyState,
        serial: Serial,
        time: InputTime,
    ) {
        let event = Event::Key {
            client: self.client,
            serial: serial.into(),
            time: duration(time),
            key: key.raw_code().raw() - 8,
            pressed: state == KeyState::Pressed,
        };
        self.say(data, event);
    }

    fn modifiers(&self, _: &Seat<State>, data: &mut State, state: ModifiersState, serial: Serial) {
        data.modifiers_told = modifiers(state);
        let event = Event::Modifiers {
            client: self.client,
            serial: serial.into(),
            modifiers: modifiers(state),
        };
        self.say(data, event);
    }
}

impl TouchTarget<State> for Surface {
    fn down(&self, _: &Seat<State>, _: &mut State, _: &DownEvent) {}
    fn up(&self, _: &Seat<State>, _: &mut State, _: &UpEvent) {}
    fn motion(&self, _: &Seat<State>, _: &mut State, _: &TouchMotion) {}
    fn frame(&self, _: &Seat<State>, _: &mut State, _: FrameMarker) {}
    fn cancel(&self, _: &Seat<State>, _: &mut State, _: FrameMarker) {}
    fn shape(&self, _: &Seat<State>, _: &mut State, _: &ShapeEvent) {}
    fn orientation(&self, _: &Seat<State>, _: &mut State, _: &OrientationEvent) {}
    fn last_frame(&self, _: &Seat<State>, _: &mut State) -> Option<FrameMarker> {
        None
    }
}

/// A drag's source, of one type, whose data nobody reads.
#[derive(Debug)]
pub(crate) struct Offered;

impl IsAlive for Offered {
    fn alive(&self) -> bool {
        true
    }
}

impl Source for Offered {
    fn metadata(&self) -> Option<SourceMetadata> {
        Some(SourceMetadata {
            mime_types: vec!["text/plain".to_owned()],
            ..SourceMetadata::default()
        })
    }

    fn choose_action(&self, _: DndAction) {}
    fn send(&self, _: &str, _: OwnedFd) {}
    fn drop_performed(&self) {}
    fn cancel(&self) {}
    fn finished(&self) {}
}

impl OfferData for Offered {
    fn disable(&self) {}
    fn drop(&self) {}
    fn validated(&self) -> bool {
        true
    }
}

impl Surface {
    /// A drag's events are its client's: its `leave` names no surface, and comes for one destroyed.
    fn say_of_drag(&self, data: &mut State, event: impl FnOnce(DragId) -> Event) {
        if let Some(drag) = data.drag
            && self.life.has_client()
        {
            data.said.push(event(drag));
        }
    }
}

impl DndFocus<State> for Surface {
    type OfferData<S>
        = Offered
    where
        S: Source;

    fn enter<S: Source>(
        &self,
        data: &mut State,
        _: Arc<S>,
        _: &Seat<State>,
        location: Place<f64, Logical>,
        serial: &Serial,
    ) -> Option<Offered> {
        self.say_of_drag(data, |drag| Event::DragEnter {
            drag,
            client: self.client,
            surface: self.id,
            serial: (*serial).into(),
            at: point(location),
        });
        Some(Offered)
    }

    fn motion<S: Source>(
        &self,
        data: &mut State,
        _: Option<&mut Offered>,
        _: &Seat<State>,
        location: Place<f64, Logical>,
        time: InputTime,
    ) {
        self.say_of_drag(data, |drag| Event::DragMotion {
            drag,
            client: self.client,
            time: duration(time),
            at: point(location),
        });
    }

    fn leave<S: Source>(&self, data: &mut State, _: Option<&mut Offered>, _: &Seat<State>) {
        self.say_of_drag(data, |drag| Event::DragLeave {
            drag,
            client: self.client,
            surface: self.id,
        });
    }

    fn drop<S: Source>(&self, data: &mut State, _: Option<&mut Offered>, _: &Seat<State>) {
        self.say_of_drag(data, |drag| Event::DragDrop {
            drag,
            client: self.client,
            surface: self.id,
        });
    }
}
