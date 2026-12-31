//! What each `wl_touch` of a client is told: the fingers whose touch it heard begin, and no other. One
//! made while a finger is down is told of the next alone.

use yuna_seat::Event;
use yuna_types::{ClientId, Point};
use yuna_wayland::seat::{SeatError, SeatOutbox, TouchEvent};
use yuna_wayland::{ObjectHandle, ObjectId, ProtocolError, Serial};

use super::{ClientObjects, MAX_DEVICES_OF_A_CLIENT, SeatProtocol, millis};

/// A client's `wl_touch`.
pub(super) struct Touch {
    object: ObjectId,
    /// The fingers down that it was told of, by the names that the seat gave them.
    fingers: Vec<u32>,
    /// Whether it was told something since its last frame.
    is_unframed: bool,
}

impl SeatProtocol {
    /// Whether the seat has a touchscreen.
    pub(crate) fn has_touch(&self) -> bool {
        self.capabilities.touch
    }

    /// Gives the seat a touchscreen, or takes it away: the clients that bind it from now on are told.
    pub(crate) fn set_touch(&mut self, touch: bool) {
        self.capabilities.touch = touch;
    }

    /// Whether `client` hears of the finger that it knows by `id`: a `wl_touch` of its heard it put
    /// down. One made since hears nothing of it.
    pub(crate) fn hears_finger(&self, client: ClientId, id: u32) -> bool {
        let objects = self.clients.get(&client);
        objects.is_some_and(|it| it.touches.iter().any(|touch| touch.fingers.contains(&id)))
    }

    /// `client`, whose units are `scale` in a logical one, makes a `wl_touch`.
    pub(crate) fn touch_made(
        &mut self,
        client: ClientId,
        scale: f64,
        seat: &ObjectHandle,
        made: &ObjectHandle,
    ) -> Result<(), ProtocolError> {
        if !self.capabilities.touch {
            return Err(SeatError::MissingCapability
                .on(seat.id().clone(), "wl_seat.get_touch: missing capability"));
        }
        let objects = self.objects_of(client, scale);
        if objects.touches.len() >= MAX_DEVICES_OF_A_CLIENT {
            tracing::debug!(
                client = client.0,
                "a client's wl_touch past its bound is silent"
            );
            return Ok(());
        }
        objects.touches.push(Touch {
            object: made.id().clone(),
            fingers: Vec::new(),
            is_unframed: false,
        });
        Ok(())
    }

    pub(crate) fn touch_destroyed(&mut self, object: &ObjectId) {
        for objects in self.clients.values_mut() {
            objects.touches.retain(|touch| touch.object != *object);
        }
    }
}

impl ClientObjects {
    /// Tells its `wl_touch`es an event of the fingers; `surface` is the one that a finger was put on,
    /// none for one destroyed since: none hears of that finger.
    pub(super) fn tell_touch(
        &mut self,
        event: &Event,
        surface: Option<&ObjectId>,
        out: &mut impl SeatOutbox,
    ) {
        let scale = self.scale;
        let in_its_units = |at: &Point| (at.x * scale, at.y * scale);
        for touch in &mut self.touches {
            match event {
                Event::TouchDown {
                    serial,
                    time,
                    id,
                    at,
                    ..
                } => {
                    if let Some(surface) = surface {
                        touch.fingers.push(*id);
                        let down = TouchEvent::Down {
                            serial: Serial(*serial),
                            time: millis(*time),
                            surface,
                            id: *id,
                            at: in_its_units(at),
                        };
                        touch.tell(down, out);
                    }
                }
                Event::TouchMotion { time, id, at, .. } if touch.fingers.contains(id) => {
                    let moved = TouchEvent::Motion {
                        time: millis(*time),
                        id: *id,
                        at: in_its_units(at),
                    };
                    touch.tell(moved, out);
                }
                Event::TouchUp {
                    serial, time, id, ..
                } if touch.fingers.contains(id) => {
                    touch.fingers.retain(|finger| finger != id);
                    let lifted = TouchEvent::Up {
                        serial: Serial(*serial),
                        time: millis(*time),
                        id: *id,
                    };
                    touch.tell(lifted, out);
                }
                Event::TouchFrame { .. } if touch.is_unframed => {
                    out.touch_event(&touch.object, TouchEvent::Frame);
                    touch.is_unframed = false;
                }
                Event::TouchCancel { .. } if touch.is_unframed || !touch.fingers.is_empty() => {
                    out.touch_event(&touch.object, TouchEvent::Cancel);
                    touch.fingers.clear();
                    touch.is_unframed = false;
                }
                _ => {}
            }
        }
    }
}

impl Touch {
    fn tell(&mut self, event: TouchEvent<'_>, out: &mut impl SeatOutbox) {
        out.touch_event(&self.object, event);
        self.is_unframed = true;
    }
}
