//! The keyboard: the surface it is on, and the keys held on each keymap.

use yuna_types::{ClientId, SurfaceId};

use crate::seat::MAX_HELD_KEYS;
use crate::{Action, ActionKind, Device, Event, Modifiers, Refusal, Seat, Space, Stamp};

/// A keymap, named by the core: two keyboards of the same text have the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeymapId(pub u64);

/// A keyboard: the keys and the modifiers of the devices that share a keymap's state, named by the
/// core.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyboardId(pub u64);

/// A surface that takes the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardTarget {
    /// The surface.
    pub surface: SurfaceId,
    /// Its client.
    pub client: ClientId,
}

/// A key pressed or released.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyInput {
    /// The device that has the key.
    pub device: Device,
    /// The keyboard whose keymap reads it.
    pub keyboard: KeyboardId,
    /// The key, as Linux numbers it.
    pub key: u32,
    /// Whether it is pressed.
    pub pressed: bool,
}

/// A key held.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HeldKey {
    pub key: u32,
    /// The devices that hold it, one at least: it is released once the last lets it go.
    pub holders: Vec<Device>,
}

/// A keyboard's state.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Keyboard {
    pub id: KeyboardId,
    pub keymap: KeymapId,
    /// Its keys held, in the order they were pressed.
    pub held: Vec<HeldKey>,
    pub modifiers: Modifiers,
}

impl Keyboard {
    pub(crate) fn new(id: KeyboardId, keymap: KeymapId) -> Keyboard {
        Keyboard {
            id,
            keymap,
            held: Vec::new(),
            modifiers: Modifiers::default(),
        }
    }

    pub(crate) fn keys(&self) -> Vec<u32> {
        self.held.iter().map(|held| held.key).collect()
    }
}

impl Seat {
    /// Adds a keyboard, of a keymap that none of the seat's has. Nothing when it has it already.
    pub fn add_keyboard(&mut self, id: KeyboardId, keymap: KeymapId) {
        if self.keyboards.iter().all(|keyboard| keyboard.id != id) {
            self.keyboards.push(Keyboard::new(id, keymap));
        }
    }

    /// Removes a keyboard whose devices are gone, keys held or not. The seat's own takes its place
    /// if it was in use; the seat's own itself stays.
    pub fn remove_keyboard(&mut self, id: KeyboardId, stamp: Stamp, out: &mut Vec<Event>) {
        let own = self.keyboards[0].id;
        if id == own {
            return;
        }
        if self.in_use == id {
            self.use_keyboard(own, stamp, out);
        }
        self.keyboards.retain(|keyboard| keyboard.id != id);
    }

    /// Gives a keyboard another keymap: the clients are told if the keyboard is in use.
    pub fn set_keymap(
        &mut self,
        id: KeyboardId,
        keymap: KeymapId,
        modifiers: Modifiers,
        stamp: Stamp,
        out: &mut Vec<Event>,
    ) -> Result<(), Refusal> {
        let keyboard = self.keyboard_mut(id).ok_or(Refusal::NoKeyboard)?;
        keyboard.keymap = keymap;
        keyboard.modifiers = modifiers;
        let had_keys = !keyboard.held.is_empty();
        if self.in_use == id {
            self.tell_keyboard(had_keys, stamp, out);
        }
        Ok(())
    }

    /// A key is pressed or released. A key that another device holds already on the same keyboard is
    /// pressed once for the clients, and released by the last that lets it go. `modifiers` gives the
    /// keyboard's modifiers after it; it is called only when the key changes state.
    ///
    /// A press puts its keyboard in use. A release does not: when another is in use, the client was
    /// told that the key was up as that one came.
    pub fn key(
        &mut self,
        input: KeyInput,
        modifiers: impl FnOnce() -> Modifiers,
        stamp: Stamp,
        out: &mut Vec<Event>,
    ) -> Result<(), Refusal> {
        let KeyInput {
            device,
            keyboard: id,
            key,
            pressed,
        } = input;
        let holders: usize = self
            .keyboards
            .iter()
            .flat_map(|keyboard| &keyboard.held)
            .map(|held| held.holders.len())
            .sum();
        let keyboard = self.keyboard_mut(id).ok_or(Refusal::NoKeyboard)?;
        let index = keyboard.held.iter().position(|held| held.key == key);
        if pressed {
            if index.is_some_and(|index| keyboard.held[index].holders.contains(&device)) {
                return Err(Refusal::HeldAlready);
            }
            if holders >= MAX_HELD_KEYS {
                return Err(Refusal::TooMany);
            }
            if let Some(index) = index {
                keyboard.held[index].holders.push(device);
                self.use_keyboard(id, stamp, out);
                return Ok(());
            }
            self.use_keyboard(id, stamp, out);
        } else {
            let index = index.ok_or(Refusal::NotHeld)?;
            let holders = &mut keyboard.held[index].holders;
            let holder = holders
                .iter()
                .position(|holder| *holder == device)
                .ok_or(Refusal::NotHeld)?;
            holders.remove(holder);
            if !holders.is_empty() {
                return Ok(());
            }
            keyboard.held.remove(index);
        }
        let modifiers = modifiers();
        if let Some(keyboard) = self.keyboard_mut(id) {
            keyboard.modifiers = modifiers;
            if pressed {
                keyboard.held.push(HeldKey {
                    key,
                    holders: vec![device],
                });
            }
        }
        if self.in_use == id
            && let Some(focus) = self.focus
        {
            out.push(Event::Key {
                client: focus.client,
                serial: stamp.serial,
                time: stamp.time,
                key,
                pressed,
            });
            self.actions.add(Action {
                serial: stamp.serial,
                client: focus.client,
                surface: focus.surface,
                origin: device.origin,
                kind: ActionKind::Key,
                pressed,
            });
            self.tell_modifiers(false, stamp, out);
        }
        Ok(())
    }

    /// Sets a keyboard's modifiers without a key, as a virtual keyboard may. Modifiers held or
    /// locked put it in use; none at all do not take the seat from the keyboard that has it.
    pub fn set_modifiers(
        &mut self,
        id: KeyboardId,
        modifiers: Modifiers,
        stamp: Stamp,
        out: &mut Vec<Event>,
    ) -> Result<(), Refusal> {
        let keyboard = self.keyboard_mut(id).ok_or(Refusal::NoKeyboard)?;
        keyboard.modifiers = modifiers;
        if self.in_use == id {
            self.tell_modifiers(false, stamp, out);
        } else if modifiers.depressed | modifiers.latched | modifiers.locked != 0 {
            self.use_keyboard(id, stamp, out);
        }
        Ok(())
    }

    /// The modifiers that a keyboard keeps once a device has let go of those it had: they never put it
    /// in use.
    pub fn let_modifiers_go(
        &mut self,
        id: KeyboardId,
        left: Modifiers,
        stamp: Stamp,
        out: &mut Vec<Event>,
    ) -> Result<(), Refusal> {
        self.keyboard_mut(id).ok_or(Refusal::NoKeyboard)?.modifiers = left;
        if self.in_use == id {
            self.tell_modifiers(false, stamp, out);
        }
        Ok(())
    }

    /// Puts a keyboard in use: the clients take its keymap, its modifiers and its keys.
    fn use_keyboard(&mut self, id: KeyboardId, stamp: Stamp, out: &mut Vec<Event>) {
        if self.in_use != id {
            let had_keys = !self.keyboard_in_use().held.is_empty();
            self.in_use = id;
            self.tell_keyboard(had_keys, stamp, out);
        }
    }

    /// Tells the clients of the keyboard in use, which changed. With keys held before or after, the
    /// surface is left and entered again: a client that kept a key of another keymap would never be
    /// told its release.
    fn tell_keyboard(&mut self, had_keys: bool, stamp: Stamp, out: &mut Vec<Event>) {
        let keyboard = self.keyboard_in_use();
        let keymap = keyboard.keymap;
        let enters_again = had_keys || !keyboard.held.is_empty();
        let focus = self.focus;
        if enters_again && let Some(focus) = focus {
            leave(focus, stamp, out);
        }
        let new_keymap = std::mem::replace(&mut self.keymap_told, keymap) != keymap;
        if new_keymap {
            out.push(Event::Keymap(keymap));
        }
        match focus {
            Some(focus) if enters_again => self.enter(focus, stamp, out),
            _ => self.tell_modifiers(new_keymap, stamp, out),
        }
    }

    /// Tells the keyboard's client the modifiers in effect: `always`, or if they changed.
    fn tell_modifiers(&mut self, always: bool, stamp: Stamp, out: &mut Vec<Event>) {
        let modifiers = self.modifiers();
        if let Some(focus) = self.focus
            && (always || self.modifiers_told != modifiers)
        {
            self.modifiers_told = modifiers;
            out.push(Event::Modifiers {
                client: focus.client,
                serial: stamp.serial,
                modifiers,
            });
        }
    }

    /// Asks that the keyboard be on `wanted`, a window or another surface that takes it. It goes to
    /// the topmost popup instead when popups grab the seat over it; popups over another window are
    /// dismissed.
    pub fn set_keyboard(
        &mut self,
        wanted: Option<KeyboardTarget>,
        stamp: Stamp,
        space: &mut impl Space,
        out: &mut Vec<Event>,
    ) {
        if self.wanted == wanted {
            return;
        }
        self.wanted = wanted;
        let elsewhere = self
            .popups
            .as_ref()
            .is_some_and(|popups| wanted.is_none_or(|wanted| wanted.surface != popups.root));
        if elsewhere {
            self.dismiss_popups(out);
        }
        self.focus_keyboard(stamp, out);
        if elsewhere {
            self.aim(false, stamp, space, out);
        }
    }

    /// Moves the keyboard to where the wanted surface and the popups put it.
    pub(crate) fn focus_keyboard(&mut self, stamp: Stamp, out: &mut Vec<Event>) {
        let on_popup = self.popups.as_ref().and_then(|popups| {
            self.wanted
                .filter(|wanted| wanted.surface == popups.root)
                .and(popups.stack.last())
                .map(|topmost| KeyboardTarget {
                    surface: *topmost,
                    client: popups.client,
                })
        });
        let target = on_popup.or(self.wanted);
        if target == self.focus {
            return;
        }
        if let Some(focus) = self.focus.take() {
            leave(focus, stamp, out);
        }
        self.entered_with = None;
        if let Some(target) = target {
            self.enter(target, stamp, out);
        }
    }

    fn enter(&mut self, target: KeyboardTarget, stamp: Stamp, out: &mut Vec<Event>) {
        self.focus = Some(target);
        self.entered_with = Some(stamp.serial);
        out.push(Event::KeyboardEnter {
            client: target.client,
            surface: target.surface,
            serial: stamp.serial,
            keys: self.keyboard_in_use().keys(),
        });
        self.tell_modifiers(true, stamp, out);
    }

    fn keyboard_mut(&mut self, id: KeyboardId) -> Option<&mut Keyboard> {
        self.keyboards.iter_mut().find(|keyboard| keyboard.id == id)
    }

    fn keyboard_in_use(&self) -> &Keyboard {
        // The one in use is among them always: removing it puts the seat's own in use, the first.
        self.keyboards
            .iter()
            .find(|keyboard| keyboard.id == self.in_use)
            .unwrap_or(&self.keyboards[0])
    }

    /// The surface that the keyboard is on.
    pub fn keyboard_on(&self) -> Option<KeyboardTarget> {
        self.focus
    }

    /// The serial of the keyboard's `enter` on that surface, which a keyboard object that its client
    /// makes now is told too.
    pub fn entered_with(&self) -> Option<u32> {
        self.entered_with
    }

    /// The keyboard in use, which reads what the clients are told.
    pub fn keyboard(&self) -> KeyboardId {
        self.in_use
    }

    /// The keymap that every client has, or is to be given when it asks for a keyboard.
    pub fn keymap(&self) -> KeymapId {
        self.keymap_told
    }

    /// The modifiers of the keyboard in use.
    pub fn modifiers(&self) -> Modifiers {
        self.keyboard_in_use().modifiers
    }

    /// The modifiers of a keyboard, in use or not.
    pub fn modifiers_on(&self, id: KeyboardId) -> Modifiers {
        let keyboard = self.keyboards.iter().find(|keyboard| keyboard.id == id);
        keyboard.map(|it| it.modifiers).unwrap_or_default()
    }

    /// The keys held on the keyboard in use, in the order they were pressed.
    pub fn keys(&self) -> impl Iterator<Item = u32> + '_ {
        self.keyboard_in_use().held.iter().map(|held| held.key)
    }

    /// The keys held on a keyboard, in use or not, in the order they were pressed.
    pub fn keys_on(&self, id: KeyboardId) -> Vec<u32> {
        let keyboard = self.keyboards.iter().find(|keyboard| keyboard.id == id);
        keyboard.map(Keyboard::keys).unwrap_or_default()
    }

    /// The keys that `device` holds and their keyboards, which it releases when it goes.
    pub fn keys_of(&self, device: Device) -> Vec<(KeyboardId, u32)> {
        let mut keys = Vec::new();
        for keyboard in &self.keyboards {
            for held in &keyboard.held {
                if held.holders.contains(&device) {
                    keys.push((keyboard.id, held.key));
                }
            }
        }
        keys
    }
}

fn leave(focus: KeyboardTarget, stamp: Stamp, out: &mut Vec<Event>) {
    out.push(Event::KeyboardLeave {
        client: focus.client,
        surface: focus.surface,
        serial: stamp.serial,
    });
}
