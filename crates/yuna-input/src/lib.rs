//! Yuna's keymaps, its keyboards' states, and the one chain that every input goes through
//! ([the rules](../../../docs/rules/keyboards.md)).
//!
//! This crate is level 2 of the crate map: it owns libxkbcommon, and gives what it reads to
//! `yuna-seat`, which holds the seat's rules and knows no keymap.
//!
//! # The parts
//!
//! - [`Input`]: a seat with its keyboards. What a device does goes through [`Input::handle`], whose
//!   body is the chain, its links in order.
//! - [`SeatKeymap`]: the seat's own keymap, compiled from a [`KeyboardLayout`]'s names, and which of
//!   its keys type each character ([`KeyPlanner`]).
//! - [`GivenKeymap`]: a keymap that a client gives with a virtual keyboard, or that Yuna makes for
//!   characters that no key types.
//!
//! # What it promises
//!
//! - **A state for each keymap in use**: the devices without a keymap of their own share the seat's.
//! - **A device that goes leaves nothing held**: neither keys, buttons nor modifiers.
//! - **A client's keymap is read by a process of its own**, `yuna-keymap` ([`run_yuna_keymap`]), which
//!   refuses one past [`MAX_GIVEN_KEYMAP`] bytes, or [`MAX_WRITTEN_KEYMAP`] once written out. Yuna
//!   compiles what that process wrote.

mod chain;
mod given;
mod keyboards;
mod keymap;
mod reader;
mod xkb;

pub use chain::{Act, Input, InputRefusal};
pub use given::{GivenKeymap, KeymapRefusal, MAX_GIVEN_KEYMAP, MAX_WRITTEN_KEYMAP};
pub use keymap::{
    AGENT_KEYBOARD_LAYOUT, Chord, KeyPlanner, KeyboardLayout, LayoutRefusal, MAX_LAYOUT_NAME,
    SeatKeymap,
};
pub use reader::{read_keymap, run_yuna_keymap};
pub use xkb::{Keycode, Keysym};
