//! What Yuna's clock waits for (`yuna_clock`).
//!
//! Every timer of the frame loop is a deadline the clock holds. In real mode, time is
//! `CLOCK_MONOTONIC` and the earliest deadline ends the event loop's wait. In manual
//! mode, for tests and for `yuna mcp --manual-clock`, time starts at the real monotonic time and
//! moves only when [`Compositor::advance`](crate::Compositor::advance) moves it, a test's call or
//! MCP's `clock` tool, which never moves it past real time; every deadline it passes runs, at its
//! own time, in order, but an X11 manager's limit: the manager, on a thread of its own, is sent
//! the time the advance reaches, at its end (`xwayland/manager/`). Either way, nothing is armed
//! at rest.

use std::time::Duration;

use rustix::time::{ClockId, clock_gettime};
use yuna_types::{OutputId, SeatId};

/// Yuna's clock.
pub(crate) type Clock = yuna_clock::Clock<Deadline>;

/// What a deadline is for. Each is armed at most once at a time. Public because the clock that
/// [`Compositor::set_draw_hook`](crate::Compositor::set_draw_hook) gives is of these.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deadline {
    /// An output's next refresh: at its boundary minus its lead, or at once when it is idle.
    Refresh(OutputId),
    /// An output's frame, for which its screen was busy, is given to it again.
    ShowAgain(OutputId),
    /// The refresh an output's held presentation feedback waits for.
    Presentation(OutputId),
    /// The next frame callbacks of windows that are not shown.
    HiddenFrames,
    /// The earliest time an X11 window's sync request or ping goes unanswered
    /// (`xwayland/answers.rs`).
    X11Answers,
    /// The earliest time an X11 program's drag released goes without its source's drop or leave
    /// (`xwayland/drags.rs`).
    Drags,
    /// The next picture of an animated cursor that a capture waits for, or the end of the captures'
    /// wait for a cursor being read (`drawing/named_cursors.rs`).
    Cursors,
    /// When the connections refused since the last told are told (`seats.rs`).
    Refusals,
    /// On the manual clock, the earliest time limit of a seat's X11 manager, a transfer's or a
    /// drag's, as the manager last told Yuna (`xwayland/manager/`). An advance stops at it, a
    /// wake named, and sends the manager the time it reaches, at its end.
    X11Manager(SeatId),
    /// When what failed is tried again: an output's drawing, or opening a GPU that was lost
    /// (`recovery.rs`).
    Again,
}

/// `CLOCK_MONOTONIC`'s time: what the clock reads, and, holding no clock, the thread of an X11
/// manager (`xwayland/manager/time.rs`).
pub(crate) fn monotonic_now() -> Duration {
    let now = clock_gettime(ClockId::Monotonic);
    // Never negative: it counts from the boot.
    Duration::try_from(now).unwrap_or_default()
}
