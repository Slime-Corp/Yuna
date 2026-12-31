//! The fingers on a touchscreen: the surface each was put on, which it stays with until it is lifted.
//!
//! A finger never moves the pointer. What a client is told of it is a group of events that a frame
//! ends ([`Seat::end_touch_frame`]), so that fingers which move together are read together.

use yuna_types::{ClientId, Point, SurfaceId};

use crate::{Action, ActionKind, Device, Event, On, Refusal, Seat, Space, Stamp, Target};

/// The most fingers down at once, all devices together: more than a person has, few enough for a
/// frame to tell them all.
pub const MAX_FINGERS: usize = 16;

/// A finger down.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Finger {
    device: Device,
    /// Its number among its device's.
    number: u32,
    /// Its place, in the core's coordinates.
    place: Point,
    /// The surface that it was put on; none if it was put on nothing, or was taken from its client.
    touch: Option<Touch>,
}

/// A finger, as the client that it was put on knows it.
#[derive(Debug, Clone, PartialEq)]
struct Touch {
    /// Its name for that client: the lowest that no other finger has.
    id: u32,
    target: Target,
    /// Its place in the surface now, which may be outside it.
    at: Point,
    /// The last place that its client was told.
    told_at: Point,
}

impl Finger {
    fn is(&self, device: Device, number: u32) -> bool {
        (self.device, self.number) == (device, number)
    }

    fn client(&self) -> Option<ClientId> {
        self.touch.as_ref().map(|touch| touch.target.client)
    }
}

/// A finger down, as [`Seat::fingers`] tells it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FingerDown {
    /// The device that it is on.
    pub device: Device,
    /// Its number among that device's.
    pub number: u32,
    /// Its place, in the core's coordinates.
    pub place: Point,
    /// The surface that it was put on, its place there, and the name that its client knows it by; none
    /// if it was put on nothing, or was taken from its client.
    pub on: Option<(On, u32)>,
}

impl Seat {
    /// Finger `number` of `device` is put down at `place`: on the surface there, whose client is told
    /// of it until it is lifted, or on nothing. Outside the popups that grab the seat, it dismisses
    /// them, then touches what is there.
    pub fn finger_down(
        &mut self,
        device: Device,
        number: u32,
        place: Point,
        stamp: Stamp,
        space: &mut impl Space,
        out: &mut Vec<Event>,
    ) -> Result<(), Refusal> {
        if self.fingers.iter().any(|finger| finger.is(device, number)) {
            return Err(Refusal::HeldAlready);
        }
        if self.fingers.len() >= MAX_FINGERS {
            return Err(Refusal::TooMany);
        }
        let target = space.under_finger(place);
        let grabs = self.popups.as_ref().map(|popups| popups.client);
        if grabs.is_some() && grabs != target.map(|target| target.client) {
            self.dismiss_popups(out);
            self.focus_keyboard(stamp, out);
            self.aim(false, stamp, space, out);
        }
        let window = target.and_then(|target| space.window(target.surface));
        self.last_press = window.map(|window| (stamp.serial, window));
        let touch = target.map(|target| {
            let at = target.place_in(place);
            Touch {
                id: self.lowest_free_id(),
                target,
                at,
                told_at: at,
            }
        });
        if let Some(Touch { id, target, at, .. }) = touch {
            let client = target.client;
            self.tell_where_fingers_are(client, stamp, out);
            out.push(Event::TouchDown {
                client,
                surface: target.surface,
                serial: stamp.serial,
                time: stamp.time,
                id,
                at,
            });
            self.await_touch_frame(client);
            self.note_touch(device, target, true, stamp);
        }
        self.fingers.push(Finger {
            device,
            number,
            place,
            touch,
        });
        Ok(())
    }

    /// A finger moves to `place`: the client that it was put on is told where it is in its surface,
    /// though it left it.
    pub fn finger_moves(
        &mut self,
        device: Device,
        number: u32,
        place: Point,
        stamp: Stamp,
        space: &mut impl Space,
        out: &mut Vec<Event>,
    ) -> Result<(), Refusal> {
        let finger = self
            .fingers
            .iter_mut()
            .find(|finger| finger.is(device, number))
            .ok_or(Refusal::NotHeld)?;
        finger.place = place;
        let Some(touch) = &mut finger.touch else {
            return Ok(());
        };
        if let Some(origin) = space.origin(touch.target.surface) {
            touch.target.origin = origin;
        }
        touch.at = touch.target.place_in(place);
        let client = touch.target.client;
        if !self.is_congested(client) {
            self.tell_where_fingers_are(client, stamp, out);
        }
        Ok(())
    }

    /// A finger is lifted, where it is.
    pub fn finger_up(
        &mut self,
        device: Device,
        number: u32,
        stamp: Stamp,
        out: &mut Vec<Event>,
    ) -> Result<(), Refusal> {
        let index = self
            .fingers
            .iter()
            .position(|finger| finger.is(device, number))
            .ok_or(Refusal::NotHeld)?;
        if let Some(client) = self.fingers[index].client() {
            self.tell_where_fingers_are(client, stamp, out);
        }
        if let Some(touch) = self.fingers.remove(index).touch {
            self.tell_lifted(&touch, stamp, out);
            self.note_touch(device, touch.target, false, stamp);
        }
        Ok(())
    }

    /// Ends the group of what the fingers did since the last frame. The core calls it once a device
    /// told all that happened at once.
    pub fn end_touch_frame(&mut self, out: &mut Vec<Event>) {
        let clients = self.touch_unframed.drain(..);
        out.extend(clients.map(|client| Event::TouchFrame { client }));
    }

    /// What `device`'s fingers do is no touch after all: the clients that they are on are told to
    /// forget it, and they are down no more. The protocol cancels all of a client's fingers at once:
    /// those that another device has on it touch nothing until they are lifted.
    pub fn cancel_touch(&mut self, device: Device, out: &mut Vec<Event>) {
        let clients = self.clients_touched(|finger| finger.device == device);
        self.take_fingers_from(&clients, out);
        self.fingers.retain(|finger| finger.device != device);
    }

    /// Takes every finger from its client: down still, each touches nothing until it is lifted.
    pub(crate) fn take_all_fingers(&mut self, out: &mut Vec<Event>) {
        let clients = self.clients_touched(|_| true);
        self.take_fingers_from(&clients, out);
    }

    /// The clients that a finger which `counts` is on, each once.
    fn clients_touched(&self, counts: impl Fn(&Finger) -> bool) -> Vec<ClientId> {
        let mut clients = Vec::new();
        for client in self
            .fingers
            .iter()
            .filter(|it| counts(it))
            .filter_map(Finger::client)
        {
            if !clients.contains(&client) {
                clients.push(client);
            }
        }
        clients
    }

    fn take_fingers_from(&mut self, clients: &[ClientId], out: &mut Vec<Event>) {
        for &client in clients {
            out.push(Event::TouchCancel { client });
        }
        let is_taken = |client: ClientId| clients.contains(&client);
        self.touch_unframed.retain(|client| !is_taken(*client));
        for finger in &mut self.fingers {
            if finger.client().is_some_and(is_taken) {
                finger.touch = None;
            }
        }
    }

    /// `surface` is destroyed: the fingers on it are lifted for its client, which may then give their
    /// names to others, and touch nothing until they are lifted.
    pub(crate) fn lift_fingers_from(
        &mut self,
        surface: SurfaceId,
        stamp: Stamp,
        out: &mut Vec<Event>,
    ) {
        let mut touches = self.fingers.iter().filter_map(|it| it.touch.as_ref());
        let on_it = touches.find(|touch| touch.target.surface == surface);
        let Some(client) = on_it.map(|touch| touch.target.client) else {
            return;
        };
        self.tell_where_fingers_are(client, stamp, out);
        for index in 0..self.fingers.len() {
            let is_there = |touch: &mut Touch| touch.target.surface == surface;
            if let Some(touch) = self.fingers[index].touch.take_if(is_there) {
                self.tell_lifted(&touch, stamp, out);
            }
        }
        self.touch_unframed.retain(|it| *it != client);
        out.push(Event::TouchFrame { client });
    }

    /// `client` is gone: the fingers on its surfaces touch nothing until they are lifted.
    pub(crate) fn forget_fingers_on(&mut self, client: ClientId) {
        self.touch_unframed.retain(|it| *it != client);
        for finger in &mut self.fingers {
            finger.touch.take_if(|touch| touch.target.client == client);
        }
    }

    /// Tells `client` the place of each finger on it that moved since it was told, once a finger,
    /// however far it went.
    pub(crate) fn tell_where_fingers_are(
        &mut self,
        client: ClientId,
        stamp: Stamp,
        out: &mut Vec<Event>,
    ) {
        let mut has_moved = false;
        for finger in &mut self.fingers {
            let Some(touch) = &mut finger.touch else {
                continue;
            };
            if touch.target.client != client || touch.told_at == touch.at {
                continue;
            }
            touch.told_at = touch.at;
            has_moved = true;
            out.push(Event::TouchMotion {
                client,
                time: stamp.time,
                id: touch.id,
                at: touch.at,
            });
        }
        if has_moved {
            self.await_touch_frame(client);
        }
    }

    fn tell_lifted(&mut self, touch: &Touch, stamp: Stamp, out: &mut Vec<Event>) {
        let client = touch.target.client;
        out.push(Event::TouchUp {
            client,
            serial: stamp.serial,
            time: stamp.time,
            id: touch.id,
        });
        self.await_touch_frame(client);
    }

    fn await_touch_frame(&mut self, client: ClientId) {
        if !self.touch_unframed.contains(&client) {
            self.touch_unframed.push(client);
        }
    }

    fn note_touch(&mut self, device: Device, target: Target, pressed: bool, stamp: Stamp) {
        self.actions.add(Action {
            serial: stamp.serial,
            client: target.client,
            surface: target.surface,
            origin: device.origin,
            kind: ActionKind::Touch,
            pressed,
        });
    }

    fn lowest_free_id(&self) -> u32 {
        let is_taken = |id: &u32| {
            let mut touches = self.fingers.iter().filter_map(|it| it.touch.as_ref());
            touches.any(|touch| touch.id == *id)
        };
        // One more than there may be fingers, so that one is free.
        (0..=MAX_FINGERS as u32)
            .find(|id| !is_taken(id))
            .unwrap_or_default()
    }

    /// The fingers down, in the order they were put.
    pub fn fingers(&self) -> impl Iterator<Item = FingerDown> + '_ {
        self.fingers.iter().map(|finger| FingerDown {
            device: finger.device,
            number: finger.number,
            place: finger.place,
            on: finger.touch.as_ref().map(|touch| {
                let on = On {
                    surface: touch.target.surface,
                    client: touch.target.client,
                    at: touch.at,
                };
                (on, touch.id)
            }),
        })
    }

    /// The numbers of the fingers that `device` has down, which it lifts when it goes.
    pub fn fingers_of(&self, device: Device) -> Vec<u32> {
        let fingers = self.fingers.iter().filter(|it| it.device == device);
        fingers.map(|finger| finger.number).collect()
    }
}
