//! The keyboards' states: one for the seat's own keymap, which every device without another shares,
//! and one for each virtual keyboard that brought its keymap.

use xkbcommon::xkb::{self, Keycode};
use yuna_seat::{Device, KeyboardId, KeymapId, Modifiers};

use crate::given::XKB_OFFSET;

/// The seat's own keyboard.
pub(crate) const OWN: KeyboardId = KeyboardId(0);

/// A keymap in use and the state of the devices that share it.
pub(crate) struct Keyboard {
    pub id: KeyboardId,
    pub keymap: KeymapId,
    /// The keymap as clients are given it.
    pub text: String,
    /// What is in effect.
    state: xkb::State,
    /// What the keys held do by themselves, without what devices asked.
    by_keys: xkb::State,
}

impl Keyboard {
    fn new(id: KeyboardId, keymap: KeymapId, text: String, compiled: &xkb::Keymap) -> Keyboard {
        Keyboard {
            id,
            keymap,
            text,
            state: xkb::State::new(compiled),
            by_keys: xkb::State::new(compiled),
        }
    }

    /// Whether the keymap names `key`, as Linux numbers it: any other types nothing.
    pub fn names(&self, key: u32) -> bool {
        let key = xkb_key(key);
        key.is_some_and(|key| self.state.get_keymap().key_get_name(key).is_some())
    }

    /// The modifiers and the group in effect.
    pub fn modifiers(&self) -> Modifiers {
        modifiers_of(&self.state)
    }

    /// Presses or releases `key`.
    fn press(&mut self, key: u32, pressed: bool) {
        let Some(key) = xkb_key(key) else {
            return;
        };
        let direction = || match pressed {
            true => xkb::KeyDirection::Down,
            false => xkb::KeyDirection::Up,
        };
        // The key does there what it does here: in the same group, with the same locks.
        self.by_keys.update_mask(
            self.by_keys.serialize_mods(xkb::STATE_MODS_DEPRESSED),
            self.state.serialize_mods(xkb::STATE_MODS_LATCHED),
            self.state.serialize_mods(xkb::STATE_MODS_LOCKED),
            self.by_keys.serialize_layout(xkb::STATE_LAYOUT_DEPRESSED),
            self.state.serialize_layout(xkb::STATE_LAYOUT_LATCHED),
            self.locked_group(),
        );
        self.by_keys.update_key(key, direction());
        self.state.update_key(key, direction());
    }

    /// The group locked, whatever a key held puts over it.
    fn locked_group(&self) -> u32 {
        self.state.serialize_layout(xkb::STATE_LAYOUT_LOCKED)
    }

    /// Puts these modifiers in effect: the modifiers after it, those that the keymap knows.
    fn set(&mut self, to: Modifiers) -> Modifiers {
        self.state
            .update_mask(to.depressed, to.latched, to.locked, 0, 0, to.group);
        self.modifiers()
    }

    /// Leaves these modifiers in effect, and this group locked under what a key held puts over it;
    /// with `keys_again`, what the keys held do comes back too.
    fn leave(&mut self, left: Modifiers, keys_again: bool) {
        let (depressed, over) = match keys_again {
            true => (modifiers_of(&self.by_keys).depressed, &self.by_keys),
            false => (0, &self.state),
        };
        let group_over = over.serialize_layout(xkb::STATE_LAYOUT_DEPRESSED);
        self.state.update_mask(
            left.depressed | depressed,
            left.latched,
            left.locked,
            group_over,
            self.state.serialize_layout(xkb::STATE_LAYOUT_LATCHED),
            left.group,
        );
    }
}

/// What a virtual device asked to be in effect, less what another ended since.
#[derive(Debug, Clone, Copy)]
struct Set {
    /// The modifiers, and the group that it locked.
    asked: Modifiers,
    /// What was not in effect without it, which goes with it.
    added: Modifiers,
    /// The group locked before it.
    group_before: u32,
}

impl Set {
    /// What is no longer in effect is no longer asked: who puts it back has it.
    fn keep(&mut self, now: Modifiers) {
        for kept in [&mut self.asked, &mut self.added] {
            kept.depressed &= now.depressed;
            kept.latched &= now.latched;
            kept.locked &= now.locked;
        }
    }
}

/// A device with a keymap or modifiers of its own.
#[derive(Debug)]
struct Known {
    device: Device,
    keyboard: KeyboardId,
    set: Option<Set>,
}

/// The keyboards of a seat.
pub(crate) struct Keyboards {
    /// The seat's own first, always.
    keyboards: Vec<Keyboard>,
    /// Those that asked modifiers in the order that they did.
    devices: Vec<Known>,
    /// The number of the last keyboard or keymap named.
    last: u64,
}

impl Keyboards {
    pub fn new(own: &xkb::Keymap) -> Keyboards {
        Keyboards {
            keyboards: vec![Keyboard::new(OWN, KeymapId(0), text_of(own), own)],
            devices: Vec::new(),
            last: 0,
        }
    }

    /// The keyboard that reads `device`'s keys.
    pub fn of(&self, device: Device) -> &Keyboard {
        let id = self.id_of(device);
        let found = self.keyboards.iter().find(|keyboard| keyboard.id == id);
        found.unwrap_or(&self.keyboards[0])
    }

    fn of_mut(&mut self, device: Device) -> &mut Keyboard {
        let id = self.id_of(device);
        let index = self.keyboards.iter().position(|it| it.id == id);
        &mut self.keyboards[index.unwrap_or(0)]
    }

    fn id_of(&self, device: Device) -> KeyboardId {
        let known = self.devices.iter().find(|known| known.device == device);
        known.map_or(OWN, |known| known.keyboard)
    }

    pub fn text(&self, keymap: KeymapId) -> Option<&str> {
        let found = self.keyboards.iter().find(|it| it.keymap == keymap)?;
        Some(&found.text)
    }

    /// Gives `device`'s keyboard, its own or the seat's, another keymap, where `keys` stay held:
    /// what the seat calls it, and its modifiers. What devices asked of the old one is over.
    pub fn change(
        &mut self,
        device: Option<Device>,
        keymap: &xkb::Keymap,
        keys: &[u32],
    ) -> (KeyboardId, KeymapId, Modifiers) {
        let id = device.map_or(OWN, |device| self.id_of(device));
        let text = text_of(keymap);
        let name = self.name(&text);
        for known in &mut self.devices {
            known.set = known.set.filter(|_| known.keyboard != id);
        }
        let index = self.keyboards.iter().position(|it| it.id == id);
        let keyboard = &mut self.keyboards[index.unwrap_or(0)];
        *keyboard = Keyboard::new(id, name, text, keymap);
        for &key in keys {
            keyboard.press(key, true);
        }
        (keyboard.id, name, keyboard.modifiers())
    }

    /// Makes a keyboard for `device` alone, which had the seat's own.
    pub fn add(&mut self, device: Device, keymap: &xkb::Keymap) -> (KeyboardId, KeymapId) {
        let text = text_of(keymap);
        let name = self.name(&text);
        self.last += 1;
        let id = KeyboardId(self.last);
        self.keyboards.push(Keyboard::new(id, name, text, keymap));
        self.known(device).keyboard = id;
        (id, name)
    }

    /// Forgets `device`: the keyboard that was its alone, which goes.
    pub fn forget(&mut self, device: Device) -> Option<KeyboardId> {
        let id = self.id_of(device);
        self.devices.retain(|known| known.device != device);
        if id == OWN {
            return None;
        }
        self.keyboards.retain(|keyboard| keyboard.id != id);
        Some(id)
    }

    /// `device` presses or releases `key`: the modifiers after it. What the key ends or locks is no
    /// device's asking any more.
    pub fn press(&mut self, device: Device, key: u32, pressed: bool) -> Modifiers {
        let keyboard = self.of_mut(device);
        let id = keyboard.id;
        let group_before = keyboard.locked_group();
        keyboard.press(key, pressed);
        let (now, group) = (keyboard.modifiers(), keyboard.locked_group());
        for set in self.sets_on(id) {
            set.keep(now);
            if group != group_before {
                (set.asked.group, set.group_before) = (group, group);
            }
        }
        now
    }

    /// Puts in effect the modifiers that `device` asks, whatever was: the modifiers after it.
    pub fn set_modifiers(&mut self, device: Device, asked: Modifiers) -> Modifiers {
        // What it asked before is not what was there without it.
        self.take_back(device);
        let keyboard = self.of_mut(device);
        let id = keyboard.id;
        let (before, group_before) = (keyboard.modifiers(), keyboard.locked_group());
        let now = keyboard.set(asked);
        let group = keyboard.locked_group();
        for set in self.sets_on(id) {
            set.keep(now);
        }
        // It is the last to have asked.
        self.devices.retain(|known| known.device != device);
        self.devices.push(Known {
            device,
            keyboard: id,
            set: Some(Set {
                asked: Modifiers { group, ..now },
                added: Modifiers {
                    depressed: now.depressed & !before.depressed,
                    latched: now.latched & !before.latched,
                    locked: now.locked & !before.locked,
                    group,
                },
                group_before,
            }),
        });
        now
    }

    /// Takes back the modifiers that `device` asked, but for those that keys held on its keyboard
    /// or another device ask too; if it was the last to ask, what keys held do and it had undone
    /// comes back. The modifiers after it, None when it asked nothing.
    pub fn take_back(&mut self, device: Device) -> Option<Modifiers> {
        let index = self.devices.iter().position(|it| it.device == device)?;
        let id = self.devices[index].keyboard;
        let Set {
            asked: Modifiers { group, .. },
            mut added,
            group_before,
        } = self.devices[index].set.take()?;
        // What another asked too is its own from now on.
        for other in self.sets_on(id) {
            for (ours, asked, theirs) in [
                (
                    &mut added.depressed,
                    other.asked.depressed,
                    &mut other.added.depressed,
                ),
                (
                    &mut added.latched,
                    other.asked.latched,
                    &mut other.added.latched,
                ),
                (
                    &mut added.locked,
                    other.asked.locked,
                    &mut other.added.locked,
                ),
            ] {
                *theirs |= *ours & asked;
                *ours &= !asked;
            }
        }
        // The group is that of the last who asked: the next after this one finds what this one found.
        let mut later = self.devices[index..].iter_mut();
        let next = later.find_map(|it| it.set.as_mut().filter(|_| it.keyboard == id));
        let is_the_last = next.is_none();
        if let Some(next) = next
            && next.group_before == group
        {
            next.group_before = group_before;
        }
        let keyboard = self.of_mut(device);
        let now = keyboard.modifiers();
        let locked_group = keyboard.locked_group();
        let left = Modifiers {
            depressed: now.depressed & !added.depressed,
            latched: now.latched & !added.latched,
            locked: now.locked & !added.locked,
            group: if is_the_last && locked_group == group {
                group_before
            } else {
                locked_group
            },
        };
        keyboard.leave(left, is_the_last);
        Some(keyboard.modifiers())
    }

    /// What devices asked of a keyboard.
    fn sets_on(&mut self, id: KeyboardId) -> impl Iterator<Item = &mut Set> {
        let on_it = self.devices.iter_mut().filter(move |it| it.keyboard == id);
        on_it.filter_map(|known| known.set.as_mut())
    }

    fn known(&mut self, device: Device) -> &mut Known {
        let index = self.devices.iter().position(|it| it.device == device);
        let index = index.unwrap_or_else(|| {
            self.devices.push(Known {
                device,
                keyboard: OWN,
                set: None,
            });
            self.devices.len() - 1
        });
        &mut self.devices[index]
    }

    /// The name of the keymap of this text: that of a keyboard that has it, else a new one.
    fn name(&mut self, text: &str) -> KeymapId {
        if let Some(same) = self.keyboards.iter().find(|it| it.text == text) {
            return same.keymap;
        }
        self.last += 1;
        KeymapId(self.last)
    }
}

pub(crate) fn modifiers_of(state: &xkb::State) -> Modifiers {
    Modifiers {
        depressed: state.serialize_mods(xkb::STATE_MODS_DEPRESSED),
        latched: state.serialize_mods(xkb::STATE_MODS_LATCHED),
        locked: state.serialize_mods(xkb::STATE_MODS_LOCKED),
        group: state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE),
    }
}

fn text_of(keymap: &xkb::Keymap) -> String {
    keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1)
}

/// XKB's number of Linux's `key`, for one that has any.
fn xkb_key(key: u32) -> Option<Keycode> {
    key.checked_add(XKB_OFFSET).map(Keycode::new)
}
