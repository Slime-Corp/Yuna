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
    state: xkb::State,
}

impl Keyboard {
    /// Whether the keymap names `key`, as Linux numbers it: any other types nothing.
    pub fn names(&self, key: u32) -> bool {
        let key = xkb_key(key);
        key.is_some_and(|key| self.state.get_keymap().key_get_name(key).is_some())
    }

    /// The modifiers and the group in effect.
    pub fn modifiers(&self) -> Modifiers {
        modifiers_of(&self.state)
    }

    /// Presses or releases `key`: the modifiers after it.
    pub fn press(&mut self, key: u32, pressed: bool) -> Modifiers {
        let direction = if pressed {
            xkb::KeyDirection::Down
        } else {
            xkb::KeyDirection::Up
        };
        if let Some(key) = xkb_key(key) {
            self.state.update_key(key, direction);
        }
        self.modifiers()
    }

    /// Puts these modifiers in effect: the modifiers after it, those that the keymap knows.
    fn set(&mut self, to: Modifiers) -> Modifiers {
        self.state
            .update_mask(to.depressed, to.latched, to.locked, 0, 0, to.group);
        self.modifiers()
    }

    /// What `keys`, held, depress by themselves.
    fn depressed_by(&self, keys: &[u32]) -> u32 {
        modifiers_of(&state_with(&self.state.get_keymap(), keys)).depressed
    }
}

/// What a virtual device asked to be in effect.
#[derive(Debug, Clone, Copy)]
struct Set {
    asked: Modifiers,
    /// What was not in effect without it, which goes with it.
    added: Modifiers,
    /// The group before it.
    group_before: u32,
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
    devices: Vec<Known>,
    /// The number of the last keyboard or keymap named.
    last: u64,
}

impl Keyboards {
    pub fn new(own: &xkb::Keymap) -> Keyboards {
        Keyboards {
            keyboards: vec![Keyboard {
                id: OWN,
                keymap: KeymapId(0),
                text: text_of(own),
                state: xkb::State::new(own),
            }],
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

    pub fn of_mut(&mut self, device: Device) -> &mut Keyboard {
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
        keyboard.keymap = name;
        keyboard.text = text;
        keyboard.state = state_with(keymap, keys);
        (keyboard.id, name, keyboard.modifiers())
    }

    /// Makes a keyboard for `device` alone, which had the seat's own.
    pub fn add(&mut self, device: Device, keymap: &xkb::Keymap) -> (KeyboardId, KeymapId) {
        let text = text_of(keymap);
        let name = self.name(&text);
        self.last += 1;
        let id = KeyboardId(self.last);
        self.keyboards.push(Keyboard {
            id,
            keymap: name,
            text,
            state: xkb::State::new(keymap),
        });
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

    /// Puts in effect the modifiers that `device` asks, whatever was: the modifiers after it.
    pub fn set_modifiers(&mut self, device: Device, asked: Modifiers, keys: &[u32]) -> Modifiers {
        // What it asked before is not what was there without it.
        self.take_back(device, keys);
        let keyboard = self.of_mut(device);
        let before = keyboard.modifiers();
        let now = keyboard.set(asked);
        self.known(device).set = Some(Set {
            asked,
            added: Modifiers {
                depressed: now.depressed & !before.depressed,
                latched: now.latched & !before.latched,
                locked: now.locked & !before.locked,
                group: now.group,
            },
            group_before: before.group,
        });
        now
    }

    /// Takes back the modifiers that `device` asked, but for those that `keys`, held on its
    /// keyboard, or another device ask too: the modifiers after it. None when it asked nothing.
    pub fn take_back(&mut self, device: Device, keys: &[u32]) -> Option<Modifiers> {
        let known = self.devices.iter_mut().find(|it| it.device == device)?;
        let id = known.keyboard;
        let Set {
            mut added,
            group_before,
            ..
        } = known.set.take()?;
        // What another asked too is its own from now on.
        let others = self.devices.iter_mut().filter(|it| it.keyboard == id);
        for other in others.filter_map(|other| other.set.as_mut()) {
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
        let keyboard = self.of_mut(device);
        let now = keyboard.modifiers();
        let by_keys = keyboard.depressed_by(keys);
        Some(keyboard.set(Modifiers {
            depressed: now.depressed & (!added.depressed | by_keys),
            latched: now.latched & !added.latched,
            locked: now.locked & !added.locked,
            group: if now.group == added.group {
                group_before
            } else {
                now.group
            },
        }))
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

/// A fresh state of `keymap`, `keys` held.
fn state_with(keymap: &xkb::Keymap, keys: &[u32]) -> xkb::State {
    let mut state = xkb::State::new(keymap);
    for key in keys.iter().filter_map(|&key| xkb_key(key)) {
        state.update_key(key, xkb::KeyDirection::Down);
    }
    state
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
