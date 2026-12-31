//! The chain that every input goes through, whoever makes it.

use std::fmt;

use yuna_seat::{
    Device, Event, KeyInput, KeyboardId, KeymapId, Modifiers, Refusal, Scroll, Seat, Space, Stamp,
};
use yuna_types::Point;

use crate::given::GivenKeymap;
use crate::keyboards::{Keyboards, OWN};
use crate::keymap::SeatKeymap;

/// What a device does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    /// It moves the pointer to a place, in the core's coordinates.
    Move(Point),
    /// It presses or releases a button.
    Button {
        /// The button, as Linux numbers it.
        button: u32,
        /// Whether it is pressed.
        pressed: bool,
    },
    /// It scrolls.
    Scroll(Scroll),
    /// It presses or releases a key.
    Key {
        /// The key, as Linux numbers it.
        key: u32,
        /// Whether it is pressed.
        pressed: bool,
    },
    /// It puts these modifiers in effect on its keyboard, whatever was, as a virtual keyboard may.
    Modifiers(Modifiers),
    /// It puts a finger down.
    FingerDown {
        /// The finger, by its number on that device.
        finger: u32,
        /// Where, in the core's coordinates.
        place: Point,
    },
    /// It moves a finger that is down.
    FingerMove {
        /// The finger.
        finger: u32,
        /// Where to, in the core's coordinates.
        place: Point,
    },
    /// It lifts a finger.
    FingerUp {
        /// The finger.
        finger: u32,
    },
    /// It told all that its fingers did at once.
    TouchFrame,
    /// What its fingers do is no touch after all: they are down no more, and did nothing.
    TouchCancel,
}

/// Why an input, or a change of keymap, did nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputRefusal {
    /// The seat's rules refuse it.
    Seat(Refusal),
    /// The device's keymap names no such key: it would type nothing, and fill what the seat holds.
    NoSuchKey(u32),
    /// Keys are held on the seat's own keymap, which cannot change under them.
    KeysHeld,
}

impl From<Refusal> for InputRefusal {
    fn from(refusal: Refusal) -> InputRefusal {
        InputRefusal::Seat(refusal)
    }
}

impl fmt::Display for InputRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InputRefusal::Seat(refusal) => write!(f, "the seat refuses it: {refusal:?}"),
            InputRefusal::NoSuchKey(key) => write!(f, "the keymap has no key {key}"),
            InputRefusal::KeysHeld => write!(f, "keys are held: release them first"),
        }
    }
}

impl std::error::Error for InputRefusal {}

/// A seat with its keyboards.
pub struct Input {
    seat: Seat,
    keyboards: Keyboards,
}

impl Input {
    /// A seat on nothing, whose own keymap is `own`.
    pub fn new(own: &SeatKeymap) -> Input {
        let keyboards = Keyboards::new(own.as_written());
        Input {
            seat: Seat::new(OWN, KeymapId(0)),
            keyboards,
        }
    }

    /// The seat.
    pub fn seat(&self) -> &Seat {
        &self.seat
    }

    /// The seat, for what no device does: the keyboard given to a window, grabs that clients ask,
    /// surfaces and clients that go. What a device does goes through [`Input::handle`].
    pub fn seat_mut(&mut self) -> &mut Seat {
        &mut self.seat
    }

    /// The keys held on the seat's own keymap, as Linux numbers them, in the order they were pressed:
    /// what a device without a keymap finds held, whichever keyboard is in use.
    pub fn own_keys(&self) -> Vec<u32> {
        self.seat.keys_on(OWN)
    }

    /// The modifiers and the group in effect on the seat's own keymap.
    pub fn own_modifiers(&self) -> Modifiers {
        self.seat.modifiers_on(OWN)
    }

    /// The text of a keymap that [`Event::Keymap`] names, as clients are given it. None once no
    /// device has it: the core reads it before its next call.
    pub fn keymap_text(&self, keymap: KeymapId) -> Option<&str> {
        self.keyboards.text(keymap)
    }

    /// The chain: `device` does `act`, and the clients are told what follows.
    ///
    /// Its order is this body's. A link is written here when its feature is, at its place.
    pub fn handle(
        &mut self,
        device: Device,
        act: Act,
        stamp: Stamp,
        space: &mut impl Space,
        out: &mut Vec<Event>,
    ) -> Result<(), InputRefusal> {
        // 1. Accessibility's filters, such as sticky keys: none yet.

        // 2. The device's state: the keymap that reads its keys. The bounds are the seat's.
        if let Act::Key { key, pressed: true } = act
            && !self.keyboards.of(device).names(key)
        {
            return Err(InputRefusal::NoSuchKey(key));
        }

        // 3. The lock; 4. the switch of virtual terminal; 5. Yuna's shortcuts and gestures;
        // 6. what inhibits them: none yet.

        // 7. The grab; 8. pointer constraints, none yet; 9. the input method, none yet; 10. the
        // client. The seat's rules hold them.
        match act {
            Act::Move(place) => self.seat.move_pointer(place, stamp, space, out),
            Act::Button { button, pressed } => {
                self.seat
                    .button(device, button, pressed, stamp, space, out)?;
            }
            Act::Scroll(scroll) => self.seat.scroll(scroll, stamp, out),
            Act::Key { key, pressed } => {
                let input = KeyInput {
                    device,
                    keyboard: self.keyboards.of(device).id,
                    key,
                    pressed,
                };
                // Asked only when the key changes state: one that two devices hold is pressed once.
                let keyboards = &mut self.keyboards;
                let press = || keyboards.press(device, key, pressed);
                self.seat.key(input, press, stamp, out)?;
            }
            Act::Modifiers(asked) => {
                let id = self.keyboards.of(device).id;
                let now = self.keyboards.set_modifiers(device, asked);
                self.seat.set_modifiers(id, now, stamp, out)?;
            }
            Act::FingerDown { finger, place } => {
                self.seat
                    .finger_down(device, finger, place, stamp, space, out)?;
            }
            Act::FingerMove { finger, place } => {
                self.seat
                    .finger_moves(device, finger, place, stamp, space, out)?;
            }
            Act::FingerUp { finger } => self.seat.finger_up(device, finger, stamp, out)?,
            Act::TouchFrame => self.seat.end_touch_frame(out),
            Act::TouchCancel => self.seat.cancel_touch(device, out),
        }
        Ok(())
    }

    /// `device` brings a keymap, which reads its keys from now on, or goes back to the seat's own.
    ///
    /// With one already, its keys stay held on the next. Else what it held on the keyboard that it
    /// leaves is released.
    pub fn give_keymap(
        &mut self,
        device: Device,
        keymap: Option<&GivenKeymap>,
        stamp: impl FnMut() -> Stamp,
        out: &mut Vec<Event>,
    ) {
        let mut stamp = stamp;
        let has_its_own = self.keyboards.of(device).id != OWN;
        match keymap {
            Some(keymap) if has_its_own => {
                let keys = self.seat.keys_on(self.keyboards.of(device).id);
                let (id, name, now) =
                    self.keyboards
                        .change(Some(device), keymap.as_written(), &keys);
                self.set_keymap(id, name, now, stamp(), out);
            }
            Some(keymap) => {
                self.let_keyboard_go(device, &mut stamp, out);
                let (id, name) = self.keyboards.add(device, keymap.as_written());
                self.seat.add_keyboard(id, name);
            }
            None if has_its_own => self.let_keyboard_go(device, &mut stamp, out),
            None => {}
        }
    }

    /// Changes the seat's own keymap, which starts in its first group with nothing locked. Refused
    /// while keys are held on it.
    pub fn set_own_keymap(
        &mut self,
        own: &SeatKeymap,
        stamp: Stamp,
        out: &mut Vec<Event>,
    ) -> Result<(), InputRefusal> {
        if !self.seat.keys_on(OWN).is_empty() {
            return Err(InputRefusal::KeysHeld);
        }
        let (id, name, now) = self.keyboards.change(None, own.as_written(), &[]);
        self.set_keymap(id, name, now, stamp, out);
        Ok(())
    }

    /// `device` is gone: its buttons, its keys and its modifiers are released, its fingers are lifted,
    /// and its keymap goes.
    /// `stamp` gives each release its own.
    pub fn device_gone(
        &mut self,
        device: Device,
        stamp: impl FnMut() -> Stamp,
        space: &mut impl Space,
        out: &mut Vec<Event>,
    ) {
        let mut stamp = stamp;
        for button in self.seat.buttons_of(device) {
            let released = self.seat.button(device, button, false, stamp(), space, out);
            debug_assert_eq!(released, Ok(()), "it held the button");
        }
        for finger in self.seat.fingers_of(device) {
            let lifted = self.seat.finger_up(device, finger, stamp(), out);
            debug_assert_eq!(lifted, Ok(()), "it was down");
        }
        self.seat.end_touch_frame(out);
        self.let_keyboard_go(device, &mut stamp, out);
    }

    /// Releases the keys and the modifiers that `device` holds, the last pressed first, and drops
    /// the keymap that it brought: the seat's own reads it from now on.
    fn let_keyboard_go(
        &mut self,
        device: Device,
        stamp: &mut impl FnMut() -> Stamp,
        out: &mut Vec<Event>,
    ) {
        for (id, key) in self.seat.keys_of(device).into_iter().rev() {
            let input = KeyInput {
                device,
                keyboard: id,
                key,
                pressed: false,
            };
            let keyboards = &mut self.keyboards;
            let release = || keyboards.press(device, key, false);
            let released = self.seat.key(input, release, stamp(), out);
            debug_assert_eq!(released, Ok(()), "it held the key");
        }
        let id = self.keyboards.of(device).id;
        if let Some(now) = self.keyboards.take_back(device) {
            let left = self.seat.let_modifiers_go(id, now, stamp(), out);
            debug_assert_eq!(left, Ok(()), "the seat has every keyboard");
        }
        if let Some(gone) = self.keyboards.forget(device) {
            self.seat.remove_keyboard(gone, stamp(), out);
        }
    }

    fn set_keymap(
        &mut self,
        id: KeyboardId,
        name: KeymapId,
        now: Modifiers,
        stamp: Stamp,
        out: &mut Vec<Event>,
    ) {
        let set = self.seat.set_keymap(id, name, now, stamp, out);
        debug_assert_eq!(set, Ok(()), "the seat has every keyboard");
    }
}
