//! The seat's whole state, and what becomes of it when a surface or a client goes.

use yuna_types::{ClientId, Point, SurfaceId};

use crate::actions::Actions;
use crate::grabs::{Hold, Popups};
use crate::keyboard::Keyboard;
use crate::owed::Told;
use crate::pointer::HeldButton;
use crate::touch::Finger;
use crate::{
    Action, Event, KeyboardId, KeyboardTarget, KeymapId, Modifiers, On, Space, Stamp, Target,
};

/// The most keys held at once, all keyboards and devices together, a key that two devices hold
/// counted twice: more than the fingers of several people, few enough for every `enter` to list
/// them.
pub const MAX_HELD_KEYS: usize = 64;

/// The most buttons held at once, all devices together, one that two hold counted twice.
pub const MAX_HELD_BUTTONS: usize = 16;

/// Why a key, a button, a finger or a keyboard's change did nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The device holds it already; the finger is down.
    HeldAlready,
    /// The device does not hold it; the finger is not down.
    NotHeld,
    /// [`MAX_HELD_KEYS`] or [`MAX_HELD_BUTTONS`] are held, or [`MAX_FINGERS`](crate::MAX_FINGERS) down.
    TooMany,
    /// The seat has no such keyboard.
    NoKeyboard,
}

/// A seat.
#[derive(Debug, Clone, PartialEq)]
pub struct Seat {
    /// The pointer's place, in the core's coordinates.
    pub(crate) place: Point,
    /// The surface that the pointer is on, as the core found it.
    pub(crate) target: Option<Target>,
    /// The same, with the pointer's place in it.
    pub(crate) on: Option<On>,
    pub(crate) buttons: Vec<HeldButton>,
    pub(crate) hold: Option<Hold>,
    /// Beneath `hold`: a drag may start from a menu, which stays.
    pub(crate) popups: Option<Popups>,
    pub(crate) told: Vec<Told>,
    /// The seat's own first, always.
    pub(crate) keyboards: Vec<Keyboard>,
    pub(crate) in_use: KeyboardId,
    pub(crate) keymap_told: KeymapId,
    pub(crate) modifiers_told: Modifiers,
    /// The surface that the core wants the keyboard on.
    pub(crate) wanted: Option<KeyboardTarget>,
    /// The surface that it is on: the wanted one, or a popup over it.
    pub(crate) focus: Option<KeyboardTarget>,
    /// The serial of its `enter`.
    pub(crate) entered_with: Option<u32>,
    pub(crate) actions: Actions,
    pub(crate) fingers: Vec<Finger>,
    /// The clients that were told of a touch since its last frame.
    pub(crate) touch_unframed: Vec<ClientId>,
    /// The last button pressed or finger put down, by its serial, and the window that it was on; none
    /// if it was on nothing.
    pub(crate) last_press: Option<(u32, SurfaceId)>,
}

impl Seat {
    /// A seat on nothing, with a keyboard of its own.
    pub fn new(keyboard: KeyboardId, keymap: KeymapId) -> Seat {
        Seat {
            place: Point { x: 0.0, y: 0.0 },
            target: None,
            on: None,
            buttons: Vec::new(),
            hold: None,
            popups: None,
            told: Vec::new(),
            keyboards: vec![Keyboard::new(keyboard, keymap)],
            in_use: keyboard,
            keymap_told: keymap,
            modifiers_told: Modifiers::default(),
            wanted: None,
            focus: None,
            entered_with: None,
            actions: Actions::default(),
            fingers: Vec::new(),
            touch_unframed: Vec::new(),
            last_press: None,
        }
    }

    /// A surface is destroyed; `space` no longer finds it. A button held on it no longer keeps the
    /// pointer, and a drag that started there ends. The keyboard's client is told that it
    /// left, as it would repeat a held key, and that the fingers on it are lifted; the pointer's is not,
    /// as the protocol has it.
    pub fn surface_gone(
        &mut self,
        surface: SurfaceId,
        stamp: Stamp,
        space: &mut impl Space,
        out: &mut Vec<Event>,
    ) {
        for told in &mut self.told {
            if told.on.is_some_and(|on| on.surface == surface) {
                told.on = None;
                told.must_leave = false;
                told.scroll.clear();
                // It destroyed it, and holds the buttons for released, as after a `leave`.
                for held in &mut self.buttons {
                    held.left |= held.told == Some(told.client);
                }
            }
        }
        self.forget_told_nothing();
        self.lift_fingers_from(surface, stamp, out);
        if self.on.is_some_and(|on| on.surface == surface) {
            self.on = None;
            self.forget_scroll_of_the_surface_left();
        }
        if self.popups.as_ref().is_some_and(|it| it.root == surface) {
            self.dismiss_popups(out);
        }
        self.unwant(|wanted| wanted.surface == surface);
        self.popup_closed(surface, stamp, space, out);
        self.focus_keyboard(stamp, out);
        self.end_presses_on(|gone, _| gone == surface, stamp, space, out);
        self.look_again(stamp, space, out);
    }

    /// A client is gone, with its surfaces: it is told nothing more, and what was pressed on it is
    /// released to nobody. What its virtual devices hold stays held: the core tells their going too.
    pub fn client_gone(
        &mut self,
        client: ClientId,
        stamp: Stamp,
        space: &mut impl Space,
        out: &mut Vec<Event>,
    ) {
        self.told.retain(|told| told.client != client);
        self.forget_fingers_on(client);
        for held in &mut self.buttons {
            held.told = held.told.filter(|told| *told != client);
        }
        self.on = self.on.filter(|on| on.client != client);
        if let Some(Hold::Drag(drag)) = &mut self.hold {
            drag.over = drag.over.filter(|over| over.client != client);
        }
        if self.popups.as_ref().is_some_and(|it| it.client == client) {
            self.popups = None;
        }
        self.unwant(|wanted| wanted.client == client);
        if self.focus.is_some_and(|focus| focus.client == client) {
            self.focus = None;
            self.entered_with = None;
        }
        self.focus_keyboard(stamp, out);
        self.end_presses_on(|_, gone| gone == client, stamp, space, out);
        self.look_again(stamp, space, out);
    }

    /// The keyboard is asked to be nowhere, if it was on what `is_gone` names. Popups that borrowed it from
    /// there keep it.
    fn unwant(&mut self, is_gone: impl Fn(KeyboardTarget) -> bool) {
        if !self.wanted.is_some_and(is_gone) {
            return;
        }
        let gone = self.wanted.take();
        if let Some(popups) = &mut self.popups
            && popups.borrowed_from == Some(gone)
        {
            popups.borrowed_from = Some(None);
        }
    }

    /// The surfaces that `is_gone` names are gone: a button held there no longer keeps the pointer,
    /// and a drag that started there ends.
    fn end_presses_on(
        &mut self,
        is_gone: impl Fn(SurfaceId, ClientId) -> bool,
        stamp: Stamp,
        space: &mut impl Space,
        out: &mut Vec<Event>,
    ) {
        for held in &mut self.buttons {
            held.press = held.press.filter(|(_, on)| !is_gone(on.surface, on.client));
        }
        match &self.hold {
            Some(Hold::Button(Some(on))) if is_gone(on.surface, on.client) => self.hold = None,
            Some(Hold::Drag(drag)) if is_gone(drag.from.surface, drag.from.client) => {
                self.end_drag(drag.id, false, stamp, space, out);
            }
            _ => {}
        }
    }

    /// Whether a request on `surface`, part of `window`, answers the user: it names the last button
    /// pressed or finger put down, if it was on that window, wherever the keyboard is; or, on the
    /// surface that has the keyboard, the keyboard's `enter` or the last key pressed. An activation asks so.
    pub fn answers_the_user(
        &self,
        serial: u32,
        surface: SurfaceId,
        window: Option<SurfaceId>,
    ) -> bool {
        let pressed = window.is_some_and(|it| self.last_press == Some((serial, it)));
        let has_keyboard = self.focus.is_some_and(|focus| focus.surface == surface);
        let last_key = self.actions.last_key_press();
        let key_pressed = last_key.is_some_and(|key| key.serial == serial);
        pressed || (has_keyboard && (self.entered_with == Some(serial) || key_pressed))
    }

    /// The action of `serial` that `client` was sent, if it is remembered, and its number: an action
    /// of a greater number came later, though its serial wrapped.
    pub fn action(&self, serial: u32, client: ClientId) -> Option<(u64, &Action)> {
        self.actions.find(serial, client)
    }

    /// The number of the last action that a client was sent, 0 before any.
    pub fn last_action(&self) -> u64 {
        self.actions.count()
    }
}
