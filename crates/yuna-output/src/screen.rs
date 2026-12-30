//! The contract between the core and what shows an output's frames.
//!
//! It is shaped by the kernel's displays, whose driver VKMS plays without a monitor: one frame at a time
//! waits for its refresh, a second one given meanwhile finds the screen busy, any frame may be refused,
//! and the refresh a frame showed at is told after it was given.
//!
//! # A frame
//!
//! 1. The core draws towards a refresh that [`Screen::timing`] says the frame can reach.
//! 2. Drawn, it gives the frame to the screen: [`Screen::show`]. The screen promises a refresh, says that
//!    it is busy, and is then given the frame again a refresh later, or refuses it: the frame failed, and
//!    the core draws again later, as after any failure.
//! 3. If the core asked ([`Show::tell`]), the screen tells the refresh the frame did show at
//!    ([`News::Shown`]), the one promised or a later one. A core that has nobody to tell asks nothing, so
//!    that nothing wakes for it.
//!
//! # What the core holds, whatever the backend
//!
//! It names no backend but where one is chosen, and asks none what it is.

use std::fmt;
use std::time::Duration;

use yuna_types::{FrameId, OutputId};

use crate::{Mode, RefreshAt, Timing};

/// What opens screens.
pub trait Backend: fmt::Debug {
    /// Gives it what wakes the core, from any thread, before any screen is opened: called when a screen
    /// has news at a time that [`Screen::next_news`] did not give.
    fn start(&mut self, wake: Box<dyn Fn() + Send>);

    /// Opens the screen of output `id`, driven at `mode`, its refresh 0 at `now`. It is closed when
    /// dropped.
    fn open(&mut self, id: OutputId, mode: Mode, now: Duration)
    -> Result<Box<dyn Screen>, Refused>;
}

/// What shows one output's frames.
pub trait Screen: fmt::Debug {
    /// What it is, as clients are told.
    fn identity(&self) -> &Identity;

    /// When a frame would show on it, as it is driven now.
    fn timing(&self) -> &Timing;

    /// Whether it can be driven at `mode`: asked before anything changes.
    fn test(&self, mode: Mode) -> Result<(), Refused>;

    /// Drives it at `mode`, which it said it can be, from its next frame on; `last` is the latest refresh
    /// a frame was promised or aimed at. A frame given before keeps the refresh it was promised. Should
    /// the screen refuse the mode after all, it refuses the frames that follow.
    fn set_mode(&mut self, mode: Mode, now: Duration, last: RefreshAt);

    /// Gives it a frame, drawn: the refresh it promises to show it at, later than any it showed or promised
    /// another at, one that came late and that the core did not ask about included.
    fn show(&mut self, frame: Show) -> Result<RefreshAt, NotShown>;

    /// When it will have news on the core's clock; none when it has none coming, or calls the core itself
    /// ([`Backend::start`]).
    fn next_news(&self) -> Option<Duration>;

    /// Its next news at `now`, oldest first; none once all are told.
    fn news(&mut self, now: Duration) -> Option<News>;
}

/// What a screen is, as `wl_output` tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// Its name, one output's alone.
    pub name: String,
    /// Who made it.
    pub make: String,
    /// Its model.
    pub model: String,
    /// Its serial number.
    pub serial: String,
}

/// A frame given to a screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Show {
    /// The frame. One given again because the screen was busy keeps its id; the image shown already, given
    /// again to keep a VRR panel's pace, has the id of the refresh that found nothing to draw.
    pub frame: FrameId,
    /// The time it is given at.
    pub now: Duration,
    /// When its drawing ended, `now` or before.
    pub ready: Duration,
    /// The refresh it was drawn for: it shows at none before.
    pub aimed: RefreshAt,
    /// The latest refresh a frame before it was promised, or aimed at.
    pub last: RefreshAt,
    /// Whether the core wants to be told when it shows.
    pub tell: bool,
}

/// Why a frame given to a screen will not show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotShown {
    /// The frame before still waits for its refresh: this one may be given again.
    Busy,
    /// The screen does not take it.
    Refused(Refused),
}

/// Why a screen refuses, in a sentence's end: "the plane is taken".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// What a screen tells of itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    /// A frame showed.
    Shown {
        /// The frame.
        frame: FrameId,
        /// The refresh it showed at, the one promised or a later one.
        at: RefreshAt,
    },
    /// The screen is gone, unplugged: it refuses every frame, and tells nothing more.
    Lost,
}
