//! The name of a key with its modifiers: `Mod+Shift+K`.
//!
//! A key is named by what it types without Shift, a character or the name below, else by its place on a
//! US keyboard. Which key of the keyboard in use that is, only its layout says: this crate knows the
//! names alone.

use std::fmt;

use uwui_kdl::Fault;
use yuna_types::Direction;

use crate::nearest::nearest;
use crate::reader::quoted;

/// A key, with the modifiers held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    /// The modifiers held with it, and no other.
    pub modifiers: Modifiers,
    /// The key itself.
    pub name: KeyName,
}

/// The modifiers held with a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Modifiers {
    /// `Mod`, the Super key.
    pub logo: bool,
    /// `Ctrl`.
    pub ctrl: bool,
    /// `Alt`.
    pub alt: bool,
    /// `Shift`.
    pub shift: bool,
}

/// A key without its modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyName {
    /// The key that types this character without Shift, a letter in lower case.
    Types(char),
    /// The key of this name in XKB, one of [`KEY_NAMES`].
    Named(&'static str),
    /// A notch of the wheel.
    Wheel(Direction),
}

/// The modifiers' names, in the order that Yuna writes them.
const MODIFIERS: [&str; 4] = ["Mod", "Ctrl", "Alt", "Shift"];

/// The keys that type a character which cannot be written alone in a name, or which is easier read by its
/// name.
const CHARACTER_NAMES: [(&str, char); 14] = [
    ("Space", ' '),
    ("Plus", '+'),
    ("Minus", '-'),
    ("Equal", '='),
    ("Comma", ','),
    ("Period", '.'),
    ("Slash", '/'),
    ("Backslash", '\\'),
    ("Semicolon", ';'),
    ("Apostrophe", '\''),
    ("Grave", '`'),
    ("BracketLeft", '['),
    ("BracketRight", ']'),
    ("Less", '<'),
];

/// The wheel's names.
const WHEEL_NAMES: [(&str, Direction); 4] = [
    ("WheelScrollUp", Direction::Up),
    ("WheelScrollDown", Direction::Down),
    ("WheelScrollLeft", Direction::Left),
    ("WheelScrollRight", Direction::Right),
];

/// What a keyboard or another program calls a key, and the name that it has here: too far from it for the
/// search of the nearest.
const OTHER_NAMES: [(&str, &str); 6] = [
    ("Enter", "Return"),
    ("Esc", "Escape"),
    ("Del", "Delete"),
    ("Ins", "Insert"),
    ("PgUp", "Page_Up"),
    ("PgDn", "Page_Down"),
];

/// The names of the keys that type no character, each XKB's own, so that the keyboard in use finds it.
pub const KEY_NAMES: &[&str] = &[
    "Escape",
    "Tab",
    "Return",
    "BackSpace",
    "Delete",
    "Insert",
    "Home",
    "End",
    "Page_Up",
    "Page_Down",
    "Left",
    "Right",
    "Up",
    "Down",
    "Print",
    "Pause",
    "Menu",
    "Scroll_Lock",
    "Num_Lock",
    "Caps_Lock",
    "Super_L",
    "Super_R",
    "F1",
    "F2",
    "F3",
    "F4",
    "F5",
    "F6",
    "F7",
    "F8",
    "F9",
    "F10",
    "F11",
    "F12",
    "F13",
    "F14",
    "F15",
    "F16",
    "F17",
    "F18",
    "F19",
    "F20",
    "F21",
    "F22",
    "F23",
    "F24",
    "KP_0",
    "KP_1",
    "KP_2",
    "KP_3",
    "KP_4",
    "KP_5",
    "KP_6",
    "KP_7",
    "KP_8",
    "KP_9",
    "KP_Add",
    "KP_Subtract",
    "KP_Multiply",
    "KP_Divide",
    "KP_Decimal",
    "KP_Enter",
    "KP_Equal",
    "XF86AudioRaiseVolume",
    "XF86AudioLowerVolume",
    "XF86AudioMute",
    "XF86AudioMicMute",
    "XF86AudioPlay",
    "XF86AudioPause",
    "XF86AudioStop",
    "XF86AudioNext",
    "XF86AudioPrev",
    "XF86AudioRewind",
    "XF86AudioForward",
    "XF86AudioRecord",
    "XF86AudioMedia",
    "XF86MonBrightnessUp",
    "XF86MonBrightnessDown",
    "XF86KbdBrightnessUp",
    "XF86KbdBrightnessDown",
    "XF86KbdLightOnOff",
    "XF86Display",
    "XF86RFKill",
    "XF86WLAN",
    "XF86Bluetooth",
    "XF86TouchpadToggle",
    "XF86TouchpadOn",
    "XF86TouchpadOff",
    "XF86RotateWindows",
    "XF86TaskPane",
    "XF86PowerOff",
    "XF86Sleep",
    "XF86Suspend",
    "XF86Hibernate",
    "XF86WakeUp",
    "XF86ScreenSaver",
    "XF86Battery",
    "XF86Eject",
    "XF86Calculator",
    "XF86Mail",
    "XF86HomePage",
    "XF86WWW",
    "XF86Explorer",
    "XF86MyComputer",
    "XF86Documents",
    "XF86Search",
    "XF86Favorites",
    "XF86Tools",
    "XF86Launch0",
    "XF86Launch1",
    "XF86Launch2",
    "XF86Launch3",
    "XF86Launch4",
    "XF86Launch5",
    "XF86Launch6",
    "XF86Launch7",
    "XF86Launch8",
    "XF86Launch9",
    "XF86LaunchA",
    "XF86LaunchB",
    "XF86Back",
    "XF86Forward",
    "XF86Refresh",
    "XF86Stop",
    "XF86Copy",
    "XF86Cut",
    "XF86Paste",
    "XF86Close",
    "XF86Phone",
    "XF86WebCam",
];

impl Key {
    /// The key that `text` names, letter case aside. `told` says whether the fault will be read: the
    /// nearest name is searched only then.
    pub(crate) fn read(text: &str, told: bool) -> Result<Key, Fault> {
        // The last `+` alone, as in `Mod++`, is the key that types it.
        let (held, name) = match text.strip_suffix('+') {
            Some("") => (None, "+"),
            Some(held) if held.ends_with('+') => (held.strip_suffix('+'), "+"),
            _ => match text.rsplit_once('+') {
                Some((held, name)) => (Some(held), name),
                None => (None, text),
            },
        };
        let mut modifiers = Modifiers::default();
        for word in held.into_iter().flat_map(|held| held.split('+')) {
            let modifier = modifiers.named(word, told)?;
            if *modifier {
                return Err(Fault::new(
                    format!("the key names {} twice", quoted(word)),
                    "write each modifier once",
                ));
            }
            *modifier = true;
        }
        let key = Key {
            modifiers,
            name: KeyName::read(name, told)?,
        };
        key.check_not_the_consoles()?;
        Ok(key)
    }

    /// Refuses a key that changes the console, whatever a file says.
    fn check_not_the_consoles(self) -> Result<(), Fault> {
        const CONSOLES: [&str; 12] = [
            "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
        ];
        let held = Modifiers {
            ctrl: true,
            alt: true,
            ..Modifiers::default()
        };
        match self.name {
            KeyName::Named(name) if self.modifiers == held && CONSOLES.contains(&name) => {
                Err(Fault::new(
                    format!("{self} always changes the console"),
                    "name another key",
                ))
            }
            _ => Ok(()),
        }
    }
}

impl Modifiers {
    /// The one that `word` names; `told` as for [`Key::read`].
    fn named(&mut self, word: &str, told: bool) -> Result<&mut bool, Fault> {
        let is = |name: &str| word.eq_ignore_ascii_case(name);
        if is("Mod") {
            Ok(&mut self.logo)
        } else if is("Ctrl") {
            Ok(&mut self.ctrl)
        } else if is("Alt") {
            Ok(&mut self.alt)
        } else if is("Shift") {
            Ok(&mut self.shift)
        } else {
            let meant = if is("Super") || is("Win") || is("Logo") || is("Meta") {
                Some("Mod")
            } else if is("Control") {
                Some("Ctrl")
            } else {
                told.then(|| nearest(word, MODIFIERS.into_iter())).flatten()
            };
            Err(Fault::new(
                format!("{} is no modifier", quoted(word)),
                match meant {
                    Some(meant) => format!("write {meant}"),
                    None => format!("the modifiers are {}", MODIFIERS.join(", ")),
                },
            ))
        }
    }
}

impl KeyName {
    /// The key that `word` names, without its modifiers; `told` as for [`Key::read`].
    fn read(word: &str, told: bool) -> Result<KeyName, Fault> {
        let mut characters = word.chars();
        if let (Some(character), None) = (characters.next(), characters.next())
            && !character.is_control()
            && !character.is_whitespace()
        {
            // A capital whose small letter takes more than one character is no key's.
            let mut small = character.to_lowercase();
            return Ok(KeyName::Types(match (small.next(), small.next()) {
                (Some(small), None) => small,
                _ => character,
            }));
        }
        let is = |name: &str| word.eq_ignore_ascii_case(name);
        if let Some((_, character)) = CHARACTER_NAMES.iter().find(|(name, _)| is(name)) {
            return Ok(KeyName::Types(*character));
        }
        if let Some((_, direction)) = WHEEL_NAMES.iter().find(|(name, _)| is(name)) {
            return Ok(KeyName::Wheel(*direction));
        }
        if let Some(name) = KEY_NAMES.iter().find(|name| is(name)) {
            return Ok(KeyName::Named(name));
        }
        let modifier = MODIFIERS.iter().find(|name| is(name));
        Err(match modifier {
            Some(modifier) => Fault::new(
                format!("{modifier} is a modifier, and no key follows it"),
                format!("write a key after it: {modifier}+Space"),
            ),
            None => Fault::new(
                format!("{} is no key", quoted(word)),
                match told.then(|| KeyName::meant(word)).flatten() {
                    Some(meant) => format!("write {meant}"),
                    None => "write the character that the key types, or its name in \
                             docs/configuration.md"
                        .to_owned(),
                },
            ),
        })
    }

    /// The name that `word`, which is none, was probably meant to be.
    fn meant(word: &str) -> Option<&'static str> {
        OTHER_NAMES
            .iter()
            .find(|(other, _)| word.eq_ignore_ascii_case(other))
            .map(|(_, name)| *name)
            .or_else(|| nearest(word, KeyName::all_names()))
    }

    /// Every name of a key that is not a character alone.
    pub(crate) fn all_names() -> impl Iterator<Item = &'static str> {
        CHARACTER_NAMES
            .iter()
            .map(|(name, _)| *name)
            .chain(WHEEL_NAMES.iter().map(|(name, _)| *name))
            .chain(KEY_NAMES.iter().copied())
    }
}

/// As a file names it: `Mod+Shift+K`.
impl fmt::Display for Key {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Modifiers {
            logo,
            ctrl,
            alt,
            shift,
        } = self.modifiers;
        for (name, held) in MODIFIERS.into_iter().zip([logo, ctrl, alt, shift]) {
            if held {
                write!(formatter, "{name}+")?;
            }
        }
        match self.name {
            KeyName::Types(character) => {
                match CHARACTER_NAMES
                    .iter()
                    .find(|(_, typed)| *typed == character)
                {
                    Some((name, _)) => formatter.write_str(name),
                    None => write!(formatter, "{}", character.to_uppercase()),
                }
            }
            KeyName::Named(name) => formatter.write_str(name),
            KeyName::Wheel(direction) => {
                let name = WHEEL_NAMES.iter().find(|(_, wheel)| *wheel == direction);
                formatter.write_str(name.map_or("the wheel", |(name, _)| name))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_read_whatever_its_case_and_written_back() {
        for (text, written) in [
            ("Mod+Shift+K", "Mod+Shift+K"),
            ("shift+mod+k", "Mod+Shift+K"),
            ("Mod+é", "Mod+É"),
            ("Ctrl+Alt+Delete", "Ctrl+Alt+Delete"),
            ("Mod++", "Mod+Plus"),
            ("+", "Plus"),
            ("Mod+Minus", "Mod+Minus"),
            ("Mod+-", "Mod+Minus"),
            ("Mod+WheelScrollUp", "Mod+WheelScrollUp"),
            ("xf86audiomute", "XF86AudioMute"),
            ("Mod+Ctrl+Alt+F1", "Mod+Ctrl+Alt+F1"),
        ] {
            let key = Key::read(text, true).unwrap_or_else(|fault| panic!("{text}: {fault:?}"));
            assert_eq!(key.to_string(), written);
            assert_eq!(Key::read(written, true), Ok(key), "{written} reads back");
        }
    }

    #[test]
    fn a_key_known_by_another_name_is_told_by_one_that_is_read() {
        for (other, name) in OTHER_NAMES {
            assert!(Key::read(other, true).is_err(), "{other}");
            assert!(Key::read(name, true).is_ok(), "{name}");
        }
    }

    #[test]
    fn a_key_that_is_none_says_what_to_write() {
        for (text, fix) in [
            ("Super+K", "write Mod"),
            ("Control+K", "write Ctrl"),
            ("Shfit+K", "write Shift"),
            ("Mod+Escpae", "write Escape"),
            ("Mod+Enter", "write Return"),
            ("Mod+esc", "write Escape"),
            ("Mod+Del", "write Delete"),
            ("Mod+Shift", "write a key after it: Shift+Space"),
            ("Mod+Mod+K", "write each modifier once"),
            ("Ctrl+Alt+F3", "name another key"),
        ] {
            let fault = Key::read(text, true).expect_err(text);
            assert_eq!(fault.fix, fix, "{text}: {}", fault.message);
        }
        for text in ["", " ", "Mod+", "+K", "Mod+ ", "Mod+\u{7}"] {
            Key::read(text, true).expect_err(text);
        }
    }
}
