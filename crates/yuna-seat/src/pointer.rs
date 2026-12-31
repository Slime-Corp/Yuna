//! The pointer: its place, the surface it is on, its buttons.

use yuna_types::{ClientId, Point, SurfaceId};

use crate::grabs::Hold;
use crate::seat::MAX_HELD_BUTTONS;
use crate::{Action, ActionKind, Device, Event, Refusal, Scroll, Seat, Stamp};

/// A surface that takes the pointer or a drag, as the core finds it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Target {
    /// The surface.
    pub surface: SurfaceId,
    /// Its client.
    pub client: ClientId,
    /// Where its corner is, in the coordinates of the pointer's place.
    pub origin: Point,
}

/// What the seat asks of the core, only when a rule needs the answer.
///
/// After an X11 program's drag, whose source may still look for its target by itself, the core finds
/// nothing until that source has dropped or left, or 5 s have passed, then has the seat
/// [look again](Seat::look_again).
pub trait Space {
    /// The surface that takes the pointer at `place`, if any.
    fn under(&mut self, place: Point) -> Option<Target>;

    /// The surface that a drag is over at `place`, if any: none over an X11 window, whose drags the
    /// core carries itself.
    fn under_drag(&mut self, place: Point) -> Option<Target> {
        self.under(place)
    }

    /// The surface that takes a finger put down at `place`, if any.
    fn under_finger(&mut self, place: Point) -> Option<Target> {
        self.under(place)
    }

    /// Where the corner of `surface` is now, whether or not it is under the pointer: what a surface
    /// that a held button keeps the pointer on, or that a finger was put on, is told places from. None
    /// when the core cannot tell, and the last known corner stands.
    fn origin(&mut self, surface: SurfaceId) -> Option<Point>;

    /// The window that `surface` is part of, by its subsurfaces and its popups: its main surface.
    /// Asked at each press and each finger put down, since a menu that a click closes may open another.
    fn window(&mut self, surface: SurfaceId) -> Option<SurfaceId>;
}

/// The surface that the pointer is on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct On {
    /// The surface.
    pub surface: SurfaceId,
    /// Its client.
    pub client: ClientId,
    /// The pointer's place in it, which may be outside it while a button is held.
    pub at: Point,
}

/// A button held.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HeldButton {
    pub button: u32,
    /// The devices that hold it, one at least: it is released once the last lets it go.
    pub holders: Vec<Device>,
    /// The client that its press was sent to, which its release goes to.
    pub told: Option<ClientId>,
    /// Whether that client was told since that the pointer left, or destroyed the surface it was on:
    /// it holds the button for released.
    pub left: bool,
    /// The press that a drag may name, that which holds the pointer: its serial, and the surface it
    /// was on.
    pub press: Option<(u32, On)>,
    /// Whether a drag started from it.
    pub dragged: bool,
}

impl Target {
    /// The surface, with the pointer at `place`.
    fn at(&self, place: Point) -> On {
        On {
            surface: self.surface,
            client: self.client,
            at: self.place_in(place),
        }
    }

    /// `place` in the surface.
    pub(crate) fn place_in(&self, place: Point) -> Point {
        Point {
            x: place.x - self.origin.x,
            y: place.y - self.origin.y,
        }
    }
}

impl Seat {
    /// The pointer is moved to `place`.
    pub fn move_pointer(
        &mut self,
        place: Point,
        stamp: Stamp,
        space: &mut impl Space,
        out: &mut Vec<Event>,
    ) {
        self.place = place;
        self.let_drag_enter();
        self.aim(true, stamp, space, out);
    }

    /// Looks again at what is under the pointer, which did not move: the surfaces changed. A client
    /// whose surface did not move under it is told nothing.
    pub fn look_again(&mut self, stamp: Stamp, space: &mut impl Space, out: &mut Vec<Event>) {
        self.let_drag_enter();
        self.aim(false, stamp, space, out);
    }

    fn let_drag_enter(&mut self) {
        if let Some(Hold::Drag(drag)) = &mut self.hold {
            drag.waits = false;
        }
    }

    /// Finds what the pointer or the drag is on, and tells the clients that read. `moved` says that
    /// a device moved the pointer, which its client is told even if it changes nothing.
    pub(crate) fn aim(
        &mut self,
        moved: bool,
        stamp: Stamp,
        space: &mut impl Space,
        out: &mut Vec<Event>,
    ) {
        let before = self.on;
        let over_before = self.over().map(|(_, over)| over);
        let place = self.place;
        let mut over = None;
        let target = match &mut self.hold {
            Some(Hold::Drag(drag)) => {
                if !drag.waits {
                    over = space.under_drag(place).map(|target| target.at(place));
                }
                drag.over = over;
                None
            }
            Some(Hold::Button(target)) => {
                if let Some(target) = target
                    && let Some(origin) = space.origin(target.surface)
                {
                    target.origin = origin;
                }
                *target
            }
            None => {
                let only = self.popups.as_ref().map(|popups| popups.client);
                space
                    .under(place)
                    .filter(|target| only.is_none_or(|client| target.client == client))
            }
        };
        self.target = target;
        self.on = target.map(|target| target.at(place));
        if before.map(|on| on.surface) != self.on.map(|on| on.surface) {
            self.forget_scroll_of_the_surface_left();
        }

        // The pointer or its drag is in one place at a time: the client left, then the one entered.
        let was = before.or(over_before).map(|on| on.client);
        let is = self.on.or(over).map(|on| on.client);
        for client in [was.filter(|was| Some(*was) != is), is]
            .into_iter()
            .flatten()
        {
            if !self.is_congested(client) {
                self.settle(client, moved, stamp, out);
            }
        }
    }

    /// A button of `device` is pressed or released. A button that another device holds already is
    /// pressed once for the clients, and released by the last that lets it go.
    pub fn button(
        &mut self,
        device: Device,
        button: u32,
        pressed: bool,
        stamp: Stamp,
        space: &mut impl Space,
        out: &mut Vec<Event>,
    ) -> Result<(), Refusal> {
        if pressed {
            self.press_button(device, button, stamp, space, out)
        } else {
            self.release_button(device, button, stamp, space, out)
        }
    }

    fn press_button(
        &mut self,
        device: Device,
        button: u32,
        stamp: Stamp,
        space: &mut impl Space,
        out: &mut Vec<Event>,
    ) -> Result<(), Refusal> {
        let holders: usize = self.buttons.iter().map(|held| held.holders.len()).sum();
        let held = self.buttons.iter_mut().find(|held| held.button == button);
        if held
            .as_ref()
            .is_some_and(|held| held.holders.contains(&device))
        {
            return Err(Refusal::HeldAlready);
        }
        if holders >= MAX_HELD_BUTTONS {
            return Err(Refusal::TooMany);
        }
        if let Some(held) = held {
            held.holders.push(device);
            return Ok(());
        }

        // A press outside the popups' client dismisses them, then goes to what is there.
        if self.popups.is_some() && self.hold.is_none() && self.on.is_none() {
            self.dismiss_popups(out);
            self.focus_keyboard(stamp, out);
            self.aim(false, stamp, space, out);
        }
        // The first of those held, as after what the others held is gone.
        let holds_the_pointer =
            self.hold.is_none() && (self.popups.is_none() || self.buttons.is_empty());
        if holds_the_pointer {
            for held in &mut self.buttons {
                held.press = None;
            }
        }
        // Popups hold the pointer their own way: from one to another with the button held.
        if self.hold.is_none() && self.popups.is_none() {
            self.hold = Some(Hold::Button(self.target));
        }
        let press = self.on.filter(|_| holds_the_pointer);
        let press = press.map(|on| (stamp.serial, on));
        let told = self.on.map(|on| on.client);
        self.tell_button(device, button, true, stamp, out);
        let window = self.on.and_then(|on| space.window(on.surface));
        let window = window.map(|window| (stamp.serial, window));
        self.last_press = window;
        self.buttons.push(HeldButton {
            button,
            holders: vec![device],
            told,
            left: false,
            press,
            dragged: false,
        });
        Ok(())
    }

    fn release_button(
        &mut self,
        device: Device,
        button: u32,
        stamp: Stamp,
        space: &mut impl Space,
        out: &mut Vec<Event>,
    ) -> Result<(), Refusal> {
        let index = self
            .buttons
            .iter()
            .position(|held| held.button == button)
            .ok_or(Refusal::NotHeld)?;
        let holders = &mut self.buttons[index].holders;
        let holder = holders
            .iter()
            .position(|holder| *holder == device)
            .ok_or(Refusal::NotHeld)?;
        holders.remove(holder);
        if !holders.is_empty() {
            return Ok(());
        }
        let released = self.buttons.remove(index);
        let on = self.on.map(|on| on.client);
        match released.told {
            Some(client) if on == Some(client) => {
                self.tell_button(device, button, false, stamp, out);
            }
            Some(client) if !released.left => self.owe_leave(client),
            _ => {}
        }
        if self.buttons.is_empty() {
            match self.hold {
                Some(Hold::Drag(_)) => self.drop_drag(stamp, space, out),
                Some(Hold::Button(_)) => {
                    self.hold = None;
                    self.aim(false, stamp, space, out);
                }
                None => {}
            }
        }
        Ok(())
    }

    /// Tells the client that the pointer is on, if any, of a button, after all it was owed.
    fn tell_button(
        &mut self,
        device: Device,
        button: u32,
        pressed: bool,
        stamp: Stamp,
        out: &mut Vec<Event>,
    ) {
        let Some(on) = self.on else {
            return;
        };
        let client = on.client;
        self.settle(client, false, stamp, out);
        out.push(Event::PointerButton {
            client,
            serial: stamp.serial,
            time: stamp.time,
            button,
            pressed,
        });
        out.push(Event::PointerFrame { client });
        self.actions.add(Action {
            serial: stamp.serial,
            client,
            surface: on.surface,
            origin: device.origin,
            kind: ActionKind::Button,
            pressed,
        });
    }

    /// The surface that the pointer is on is scrolled.
    pub fn scroll(&mut self, scroll: Scroll, stamp: Stamp, out: &mut Vec<Event>) {
        let Some(on) = self.on else {
            return;
        };
        if scroll.is_empty() {
            return;
        }
        if self.is_congested(on.client) {
            self.owe_scroll(on, scroll);
        } else {
            out.push(Event::PointerScroll {
                client: on.client,
                time: stamp.time,
                scroll,
            });
            out.push(Event::PointerFrame { client: on.client });
        }
    }

    /// The pointer's place, in the core's coordinates.
    pub fn place(&self) -> Point {
        self.place
    }

    /// The surface that the pointer is on; its client may not have been told yet.
    pub fn pointer_on(&self) -> Option<On> {
        self.on
    }

    /// The buttons held, in the order they were pressed.
    pub fn buttons(&self) -> impl Iterator<Item = u32> + '_ {
        self.buttons.iter().map(|held| held.button)
    }

    /// The buttons that `device` holds, which it releases when it goes.
    pub fn buttons_of(&self, device: Device) -> Vec<u32> {
        self.buttons
            .iter()
            .filter(|held| held.holders.contains(&device))
            .map(|held| held.button)
            .collect()
    }
}
