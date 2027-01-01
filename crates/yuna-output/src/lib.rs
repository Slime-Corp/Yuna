//! What an output promises, with no Wayland object, no renderer and no backend's own type
//! ([the rules](../../../docs/rules/outputs.md)).
//!
//! This crate is level 1 of the crate map: it depends on `yuna-types` alone.
//!
//! # The parts
//!
//! - [`Mode`]: a size, a refresh rate and a VRR range.
//! - [`Backend`] and [`Screen`]: the one contract between the compositor's core and whatever shows its
//!   frames. The core is given a [`Backend`], opens a [`Screen`] of it for each output, and knows
//!   nothing else of what is behind.
//! - [`Timing`]: when a frame ready at a given time would show, at a fixed rate or as a VRR panel.
//! - [`Drawings`] and [`Aim`]: when to draw the next frame, so that it is ready for its refresh.
//!
//! # What it promises
//!
//! - **It has no timer, thread or clock.** Each call is given the time; between two calls nothing runs.
//! - **Refreshes are numbered, and never count back**, through a change of mode too.
//! - **Its memory is bounded**: a [`Drawings`] keeps those of the last [`DRAWING_WINDOW`], one a refresh.

#![forbid(unsafe_code)]

mod mode;
mod schedule;
mod screen;
mod timing;
mod vrr;

pub use mode::{InvalidMode, Mode};
pub use schedule::{Aim, Ask, DRAWING_FLOOR, DRAWING_WINDOW, Drawings, LEAD_MARGIN};
pub use screen::{
    Backend, Changed, Identity, Monitor, News, NotShown, Refused, Screen, Show, Wanted,
};
pub use timing::{RefreshAt, RefreshLength, Timing, later};
