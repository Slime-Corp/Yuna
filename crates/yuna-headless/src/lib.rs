//! The outputs that no monitor shows, behind the contract of `yuna-output`
//! ([the rules](../../../docs/rules/outputs.md)).
//!
//! This crate is level 2 of the crate map: `yuna-output` and `yuna-types`, no library.
//!
//! - [`VirtualScreens`]: what `yuna --headless` and `yuna mcp` run on. A screen takes every mode and every
//!   frame, and shows each at the refresh it promised.
//! - [`PlayedScreens`]: a real screen, played for the tests: it holds one frame at a time, as the kernel's
//!   displays do, and refuses, is busy, late or gone when its [`Player`] says so. No shipped program
//!   runs on it.
//!
//! Neither has a timer, a thread or a clock: a screen says when it has news, and is asked then. Neither
//! holds an image: the compositor's renderer keeps the one drawn, which captures read.

mod played;
mod virtual_screens;

pub use played::{GIVES_UP_AFTER, PlayedScreens, Player};
pub use virtual_screens::VirtualScreens;

use std::time::Duration;

use yuna_output::{Identity, News, RefreshAt};
use yuna_types::{FrameId, OutputId};

/// What the screen of output `id` says it is.
fn identity(id: OutputId) -> Identity {
    Identity {
        name: format!("HEADLESS-{}", id.0),
        make: "Yuna".to_owned(),
        model: "Virtual output".to_owned(),
        serial: id.0.to_string(),
    }
}

/// Takes the first of the frames `to_tell` whose refresh has come at `now`, in the order they were given.
fn take_shown(to_tell: &mut Vec<(FrameId, RefreshAt)>, now: Duration) -> Option<News> {
    let index = to_tell.iter().position(|(_, shown)| shown.at <= now)?;
    let (frame, at) = to_tell.remove(index);
    Some(News::Shown { frame, at })
}
