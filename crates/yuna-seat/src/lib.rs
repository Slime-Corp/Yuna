//! The rules of a seat: which surface its pointer and its keyboard are on, which keys and buttons
//! it holds, the fingers down, the grabs, and what each client is told, with no Wayland object
//! ([the rules](../../../docs/rules/seat.md)).
//!
//! This crate is level 1 of the crate map: it depends on `yuna-types` alone.
//!
//! # The parts
//!
//! - [`Seat`]: the whole state, a plain value. The core tells it what a device did, or what became of
//!   a surface, one call at a time; each call appends to the caller's list the [`Event`]s that
//!   clients must be sent, in order.
//! - [`Device`] and [`Origin`]: what made an input, and on whose behalf. Every press remembers it.
//! - [`Space`]: what the seat asks of the core, only when a rule needs it: the surface under a place,
//!   and where a surface is.
//! - [`Stamp`]: the serial and the time of a call, which the core gives. The crate reads no clock.
//!
//! # What it promises
//!
//! - **Nothing assumes that a seat is alone.** It has no global state and names itself nowhere: two
//!   [`Seat`]s side by side share nothing.
//! - **What a client is told is consistent**: it is left before it is entered again, every group of
//!   pointer events ends by a frame, a release goes only to the client that was told the press, a
//!   finger stays with the client that it was put on.
//! - **A client that stopped reading is owed a state, never a list of events**
//!   ([`Seat::congested`]): what it holds for one does not grow with what the devices do.
//! - **Its lists are bounded**: [`MAX_HELD_KEYS`], [`MAX_HELD_BUTTONS`], [`MAX_FINGERS`],
//!   [`MAX_ACTIONS`]; the popups of a grab, the keyboards and the clients owed something are as many as the core made.
//! - **Bad input never panics**: a press past a bound, a release of nothing held, an unknown surface,
//!   keyboard or drag does nothing, and the call says so.
//!
//! # What it never does
//!
//! It knows no keymap: `yuna-input` reads keys and gives it the modifiers. It makes no protocol
//! error, draws nothing, and holds no `unsafe` code.

#![forbid(unsafe_code)]

mod actions;
mod device;
mod event;
mod grabs;
mod keyboard;
mod owed;
mod pointer;
mod seat;
mod touch;

pub use actions::{Action, ActionKind, MAX_ACTIONS};
pub use device::{Device, Origin};
pub use event::{AxisScroll, Event, Modifiers, Scroll, ScrollSource, Stamp};
pub use grabs::{DragId, DragRefusal, DragRequest, PopupRefusal, PopupRequest};
pub use keyboard::{KeyInput, KeyboardId, KeyboardTarget, KeymapId};
pub use pointer::{On, Space, Target};
pub use seat::{MAX_HELD_BUTTONS, MAX_HELD_KEYS, Refusal, Seat};
pub use touch::{FingerDown, MAX_FINGERS};
