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
//! A frame that shows at no refresh after all is told too ([`News::Failed`]), if the core asked; and while another
//! program has the display, no frame is refused: the screen is away ([`NotShown::Away`]), until it tells that it is
//! back ([`News::Back`]).
//!
//! # Monitors
//!
//! A backend either makes the screens that it is asked for ([`Backend::open`]), or has those of the monitors that are
//! plugged in ([`Backend::monitors`]), each opened by its name ([`Backend::open_on`]). Several monitors are asked for
//! together first ([`Backend::fitting`]): a card may drive each of them, and not all at once. When one comes or leaves,
//! or can no more be driven as it is, the backend wakes the core, which asks it all of this again ([`Backend::changed`]).
//!
//! # What the core holds, whatever the backend
//!
//! It names no backend but where one is chosen, and asks none what it is.

use std::fmt;
use std::os::fd::BorrowedFd;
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

    /// The file that is readable when a screen may have news at a time that it did not give, or when the monitors
    /// changed; none for a backend that has no such file.
    fn file(&self) -> Option<BorrowedFd<'_>> {
        None
    }

    /// Whether its screens are monitors: [`Backend::open`] then makes none.
    fn has_monitors(&self) -> bool {
        false
    }

    /// What may have changed of the monitors since it was last asked, if anything did; asked as the core is woken, before
    /// it asks each screen for its news. Nothing while another program has the display: the answer waits until it is back.
    fn changed(&mut self) -> Option<Changed> {
        None
    }

    /// The monitors plugged in, looked at anew; none for a backend that makes its screens.
    fn monitors(&mut self) -> Vec<Monitor> {
        Vec::new()
    }

    /// What can be driven of `wanted` and of the screens open already, all at once: all of it if it can, else less, in
    /// the same order. `wanted` may name the monitor of an open screen, one that is dark ([`Screen::is_dark`]), to know
    /// what it can be driven at instead. The screens of `leaving` count for nothing: the core closes them before it opens
    /// the others. Those that are neither stay as they are.
    fn fitting(&mut self, wanted: Vec<Wanted>, leaving: &[OutputId]) -> Vec<Wanted> {
        let _ = leaving;
        wanted
    }

    /// Opens the screen of output `id` on a monitor that [`Backend::monitors`] told, as [`Backend::open`] does.
    fn open_on(
        &mut self,
        _id: OutputId,
        wanted: &Wanted,
        _now: Duration,
    ) -> Result<Box<dyn Screen>, Refused> {
        Err(Refused(format!("there is no monitor {}", wanted.monitor)))
    }
}

/// A monitor that is plugged in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Monitor {
    /// What it is. Its name is its connector's.
    pub identity: Identity,
    /// The modes it can be driven at, the one it prefers first. Never empty.
    pub modes: Vec<Mode>,
    /// Its size in millimetres; zeros when it tells none.
    pub millimetres: (u32, u32),
}

/// A monitor to drive, and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    /// Its name ([`Identity::name`]).
    pub monitor: String,
    /// One of its modes.
    pub mode: Mode,
}

/// What may have changed of the monitors ([`Backend::changed`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Changed {
    /// Something asked of a monitor was refused: it may take less.
    Refused,
    /// A monitor came or left, or the display is back: what was refused before may be taken now.
    Anew,
}

/// What shows one output's frames.
pub trait Screen: fmt::Debug {
    /// What it is, as clients are told.
    fn identity(&self) -> &Identity;

    /// When a frame would show on it, as it is driven now.
    fn timing(&self) -> &Timing;

    /// Whether its monitor shows nothing, as it cannot be driven as it was asked: each frame is refused.
    fn is_dark(&self) -> bool {
        false
    }

    /// Whether it can be driven at `mode`: asked before anything changes.
    fn test(&self, mode: Mode) -> Result<(), Refused>;

    /// Drives it at `mode`, which it said it can be, from its next frame on; `last` is the latest refresh
    /// a frame was promised or aimed at. A frame given before keeps the refresh it was promised. Should
    /// the screen refuse the mode after all, it refuses the frames that follow.
    fn set_mode(&mut self, mode: Mode, now: Duration, last: RefreshAt);

    /// Gives it a frame, drawn: the refresh it promises to show it at, later than any it showed or promised
    /// another at, one that came late and that the core did not ask about included.
    fn show(&mut self, frame: Show) -> Result<RefreshAt, NotShown>;

    /// When it will have news on the core's clock, at the latest; none when it has none coming, or tells of them
    /// itself ([`Backend::start`], [`Backend::file`]).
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
    /// again to keep a VRR panel's pace or as somebody asks when it shows, has the id of the refresh that found nothing to draw.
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
    /// Another program has the display: the frame is lost without having failed, as any given before [`News::Back`].
    Away,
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
    /// A frame that the core asked about did not show, and will not: it failed, as one refused.
    Failed {
        /// The frame.
        frame: FrameId,
    },
    /// The display is Yuna's again, after [`NotShown::Away`]: the screen shows nothing of what it did, and is to be
    /// given a whole frame.
    Back,
    /// The screen is gone, unplugged: it refuses every frame, and tells nothing more.
    Lost,
}
