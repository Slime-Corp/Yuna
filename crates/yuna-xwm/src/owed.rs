//! What Yuna owes a manager: the commands its loop sent that the manager has not taken yet, in the order sent. The
//! manager takes them in its turns (`commands.rs`), unless it waits for X11's answer to something else.
//!
//! A manager that stops taking them, its Xwayland stopped or hung, must not make Yuna's memory
//! grow with each round. So the commands of a kind whose latest says all it sets, the focus, the
//! stacking and each selection, replace the one owed ([`Latest`]): a Wayland client that changes
//! its clipboard at each round is owed one. And what is owed is bounded, about, in bytes
//! ([`MAX_OWED_BYTES`]): past it, Yuna takes the manager as stalled and ends its Xwayland. Before
//! that, a watchdog on Yuna's side ends it once it has taken no command for
//! `MANAGER_STALL`, or `LONGEST_ANSWER` while Xwayland is at work ([`Owed::untaken_since`]).
//!
//! The time of Yuna's clock at which commands were sent goes before them: the manager carries each out at the
//! time Yuna sent it with, however late it takes it. It takes a place, counted against the bound as a command's is.

use std::mem::size_of;
use std::time::{Duration, Instant};

use uwui_x11::protocol::xproto::Window;
use yuna_types::Selection;

use super::messages::{Command, Offered};

/// The most bytes, about, the commands Yuna owes one manager may hold: what a stalled manager can
/// cost Yuna, beside what it held when it stalled. One round owes a manager at most about three
/// commands for each X11 window, mapped, placed and told its states: 30,000 for
/// [`MAX_WINDOWS_COMMANDED`], 1.2 MB in commands of 40 bytes on x86-64. 8 MiB
/// holds more than five such rounds while a manager waits for X11, as it may for a minute when
/// Xwayland has thousands of windows to go through.
pub(crate) const MAX_OWED_BYTES: usize = 8 * 1024 * 1024;

/// The most windows that one round's commands name: as many as Yuna holds, which its core checks.
pub const MAX_WINDOWS_COMMANDED: usize = 10_000;

/// The variable that, in a debug build, lowers the bound on what Yuna owes each X11 manager to
/// the bytes it gives, for the test of what happens at that bound, which a test could not
/// otherwise reach before the manager's watchdog
/// ([ADR-0080](../../../docs/adr/0080-what-survives-a-failure-and-yunas-own-panics.md)).
/// It is read as each manager starts, and passed down to it; a value that is not a number, or not
/// below the bound, changes nothing. A release build has neither the variable nor the lower bound.
#[cfg(debug_assertions)]
pub const X11_OWED_BOUND: &str = "YUNA_X11_OWED_BOUND";

/// The bound on what a manager is owed: [`MAX_OWED_BYTES`], or in a debug build the lower one
/// [`X11_OWED_BOUND`] gives. Read as a manager starts, never kept in a global (ADR-0151).
pub(super) fn owed_bound() -> usize {
    #[cfg(debug_assertions)]
    {
        std::env::var(X11_OWED_BOUND)
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .map_or(MAX_OWED_BYTES, |bound| bound.min(MAX_OWED_BYTES))
    }
    #[cfg(not(debug_assertions))]
    MAX_OWED_BYTES
}

/// What one command or time owed takes in the list, beside what a command points to.
const SLOT: usize = size_of::<Option<Sent>>();

/// The kinds of command whose latest says all it sets: the X input focus, the stacking of every
/// window, and each selection's Wayland source. The latest replaces the one owed, and goes in
/// its own place in the order: what was sent between is carried out before it, as it was sent.
#[derive(Debug, Clone, Copy)]
enum Latest {
    Focus,
    Restack,
    Clipboard,
    Primary,
}

impl Latest {
    const COUNT: usize = 4;

    fn of(command: &Command) -> Option<Latest> {
        match command {
            Command::Focus(_) => Some(Latest::Focus),
            Command::Restack(_) => Some(Latest::Restack),
            Command::OwnSelection { selection, .. } => Some(match selection {
                Selection::Clipboard => Latest::Clipboard,
                Selection::Primary => Latest::Primary,
            }),
            _ => None,
        }
    }
}

/// A command sent past the bound on what a manager is owed, its figure in bytes: the manager is
/// taken as stalled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverBound {
    /// The bound, in bytes.
    pub bound: usize,
}

/// One thing Yuna sent a manager, in its place among the others.
#[derive(Debug)]
pub(super) enum Sent {
    /// Yuna's time: the commands after it were sent at it.
    Time(Duration),
    /// A command, carried out at the time before it.
    Command(Command),
}

/// What Yuna owes a manager.
#[derive(Debug)]
pub(super) struct Owed {
    /// The commands and the times they were sent at, in the order sent; a place emptied held a command a later
    /// one of its kind replaced, and stays counted until the manager takes the list.
    sent: Vec<Option<Sent>>,
    /// The latest time in `sent`.
    time: Option<Duration>,
    /// The place in `sent` of the one command owed of each [`Latest`] kind.
    latest: [Option<usize>; Latest::COUNT],
    /// What `sent` holds, about: each place, and the text and lists each command points to.
    bytes: usize,
    /// The most `bytes` may reach: [`MAX_OWED_BYTES`], lower in a test ([`X11_OWED_BOUND`]).
    bound: usize,
    /// When the oldest command the manager has not taken was sent, replaced or not.
    untaken_since: Option<Instant>,
}

impl Owed {
    /// Nothing owed, bounded at `bound` bytes.
    pub(super) fn bounded_at(bound: usize) -> Owed {
        Owed {
            sent: Vec::new(),
            time: None,
            latest: [None; Latest::COUNT],
            bytes: 0,
            bound,
            untaken_since: None,
        }
    }

    /// Adds `command`, sent at `time` on Yuna's clock and `now` on the real one; a command of a [`Latest`] kind
    /// replaces the one owed. Refused, and nothing changed, when what is owed would pass its bound.
    pub(super) fn push(
        &mut self,
        command: Command,
        time: Duration,
        now: Instant,
    ) -> Result<(), OverBound> {
        let latest = Latest::of(&command);
        let replaced = latest.and_then(|kind| self.latest[kind as usize]);
        let freed = match replaced.and_then(|at| self.sent[at].as_ref()) {
            Some(Sent::Command(command)) => heap_bytes(command),
            _ => 0,
        };
        let is_later = self.time.is_none_or(|sent| sent < time);
        let places = if is_later { 2 * SLOT } else { SLOT };
        let bytes = self.bytes - freed + places + heap_bytes(&command);
        if bytes > self.bound {
            return Err(OverBound { bound: self.bound });
        }
        if let Some(at) = replaced {
            self.sent[at] = None;
        }
        if is_later {
            self.time = Some(time);
            self.sent.push(Some(Sent::Time(time)));
        }
        if let Some(kind) = latest {
            self.latest[kind as usize] = Some(self.sent.len());
        }
        self.sent.push(Some(Sent::Command(command)));
        self.bytes = bytes;
        self.untaken_since.get_or_insert(now);
        Ok(())
    }

    /// Every command owed, with the times they were sent at, in the order sent, the manager owing none from then
    /// on.
    pub(super) fn take(&mut self) -> impl Iterator<Item = Sent> + use<> {
        self.time = None;
        self.latest = [None; Latest::COUNT];
        self.bytes = 0;
        self.untaken_since = None;
        std::mem::take(&mut self.sent).into_iter().flatten()
    }

    /// When the oldest command the manager has not taken was sent; none when it owes none.
    pub(super) fn untaken_since(&self) -> Option<Instant> {
        self.untaken_since
    }
}

/// What `command` points to beyond its own size, about: text and lists.
fn heap_bytes(command: &Command) -> usize {
    let strings = |strings: &[String]| -> usize {
        strings
            .iter()
            .map(|text| size_of::<String>() + text.len())
            .sum()
    };
    let offer = |offered: &Offered| size_of::<Offered>() + strings(&offered.mime_types);
    match command {
        Command::Restack(windows) => windows.len() * size_of::<Window>(),
        Command::OwnSelection { offered, .. } => offered.as_deref().map_or(0, offer),
        Command::StartWaylandDrag { offered, .. } => offer(offered),
        Command::SendToWayland { mime_type, .. } | Command::SendX11Drag { mime_type, .. } => {
            mime_type.len()
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::NetState;

    /// Yuna's time at which the commands are sent, where it does not matter.
    const AT: Duration = Duration::from_secs(9);

    fn own(serial: u64, types: usize) -> Command {
        Command::OwnSelection {
            selection: Selection::Clipboard,
            serial,
            offered: Some(Box::new(Offered {
                client: None,
                mime_types: vec!["x".repeat(255); types],
            })),
        }
    }

    /// A short name for what is taken, in order.
    fn named(sent: &[Sent]) -> Vec<String> {
        sent.iter()
            .map(|sent| match sent {
                Sent::Command(Command::Map(window)) => format!("map {window}"),
                Sent::Command(Command::Focus(window)) => format!("focus {window:?}"),
                Sent::Command(Command::Restack(order)) => format!("restack {order:?}"),
                Sent::Command(Command::OwnSelection { serial, .. }) => format!("own {serial}"),
                Sent::Command(other) => format!("{other:?}"),
                Sent::Time(time) => format!("time {time:?}"),
            })
            .collect()
    }

    #[test]
    fn the_latest_of_a_kind_replaces_the_one_owed_and_takes_its_own_place() {
        let mut owed = Owed::bounded_at(MAX_OWED_BYTES);
        let now = Instant::now();
        let later = now + Duration::from_secs(1);
        owed.push(Command::Focus(Some(1)), AT, now).expect("owed");
        owed.push(Command::Map(2), AT, now).expect("owed");
        owed.push(Command::Restack(vec![1]), AT, now).expect("owed");
        owed.push(own(1, 64), AT, now).expect("owed");
        owed.push(Command::Focus(Some(2)), AT, later).expect("owed");
        owed.push(Command::Restack(vec![1, 2]), AT, later)
            .expect("owed");
        owed.push(own(2, 64), AT, later).expect("owed");
        // The primary selection is a kind of its own.
        owed.push(
            Command::OwnSelection {
                selection: Selection::Primary,
                serial: 3,
                offered: None,
            },
            AT,
            later,
        )
        .expect("owed");
        assert_eq!(owed.untaken_since, Some(now), "since the first, replaced");
        let taken: Vec<Sent> = owed.take().collect();
        assert_eq!(
            named(&taken)[..4],
            ["time 9s", "map 2", "focus Some(2)", "restack [1, 2]"]
        );
        assert_eq!(named(&taken[4..5]), ["own 2"]);
        assert_eq!(taken.len(), 6);
        assert_eq!(owed.untaken_since, None);
        assert!(owed.take().next().is_none());
    }

    #[test]
    fn a_clipboard_changed_again_and_again_stays_one_command() {
        let mut owed = Owed::bounded_at(MAX_OWED_BYTES);
        let now = Instant::now();
        for serial in 0..10_000 {
            owed.push(own(serial, 64), AT, now).expect("owed");
        }
        // One list of 64 types, and an emptied place for each change.
        assert!(
            owed.bytes < 10_000 * SLOT + 64 * 300,
            "{} bytes",
            owed.bytes
        );
        assert_eq!(
            named(&owed.take().collect::<Vec<Sent>>()),
            ["time 9s", "own 9999"]
        );
    }

    #[test]
    fn what_is_owed_stops_at_its_bound_and_refuses_the_rest_whole() {
        let mut owed = Owed::bounded_at(MAX_OWED_BYTES);
        let now = Instant::now();
        let mut sent = 0;
        while owed.push(Command::Map(sent), AT, now).is_ok() {
            sent += 1;
        }
        assert!(owed.bytes <= MAX_OWED_BYTES);
        assert!(owed.bytes + SLOT > MAX_OWED_BYTES);
        // All but the place of the time they were sent at.
        assert_eq!(sent as usize, MAX_OWED_BYTES / SLOT - 1);
        // Refused, a replacement changes nothing either.
        let over = Err(OverBound {
            bound: MAX_OWED_BYTES,
        });
        assert_eq!(owed.push(Command::Focus(None), AT, now), over);
        assert_eq!(owed.take().count(), sent as usize + 1);
        // Taken, the manager is owed anew.
        assert_eq!(owed.push(Command::Map(0), AT, now), Ok(()));
    }

    #[test]
    fn a_lower_bound_refuses_sooner() {
        let mut owed = Owed::bounded_at(4 * SLOT);
        let now = Instant::now();
        for window in 0..3 {
            owed.push(Command::Map(window), AT, now).expect("owed");
        }
        assert_eq!(
            owed.push(Command::Map(3), AT, now),
            Err(OverBound { bound: 4 * SLOT })
        );
    }

    #[test]
    fn the_bound_holds_five_rounds_telling_every_window_yuna_may_hold() {
        let round = 3 * MAX_WINDOWS_COMMANDED;
        assert!(
            5 * round * SLOT <= MAX_OWED_BYTES,
            "a command takes {SLOT} bytes"
        );
        let state = Command::State {
            window: 1,
            state: NetState::default(),
        };
        assert_eq!(heap_bytes(&state), 0);
    }

    #[test]
    fn each_command_goes_after_the_time_it_was_sent_at() {
        let mut owed = Owed::bounded_at(MAX_OWED_BYTES);
        let second = Duration::from_secs(1);
        let now = Instant::now();
        let sent = [
            (Command::Map(1), 5 * second),
            (Command::Focus(Some(1)), 5 * second),
            (Command::Map(2), 6 * second),
            // One of a kind replaced goes in its own place, after its own time.
            (Command::Focus(Some(2)), 7 * second),
            // Time never goes back.
            (Command::Map(3), 6 * second),
        ];
        for (command, time) in sent {
            owed.push(command, time, now).expect("owed");
        }
        let taken: Vec<Sent> = owed.take().collect();
        let order = [
            "time 5s",
            "map 1",
            "time 6s",
            "map 2",
            "time 7s",
            "focus Some(2)",
            "map 3",
        ];
        assert_eq!(named(&taken), order);
        assert_eq!(owed.bytes, 0);
    }
}
