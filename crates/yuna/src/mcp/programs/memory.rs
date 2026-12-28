//! The bound on the memory of a seat's programs: a program that asks for ever more ends, rather
//! than the machine's other programs.
//!
//! Each program has a bound, [`DEFAULT_BOUND_MB`] or half the machine's memory without one asked,
//! held in one of two ways, which its agent is told ([`HeldBy`]):
//!
//! - **By a control group of its own**, where the user's systemd gives the seat one to divide
//!   (`memory/scope.rs`). The kernel counts the memory of the program and of all it started
//!   together, what they share included, without swap; past the bound it ends them all, and them
//!   alone, by SIGKILL. The seat's init and the program's guardian are outside, so that the end is
//!   told as any other.
//!   Where Yuna itself runs in a group that is bound, the seat's group has that bound too, which its
//!   programs share: a program's own is never more, and one ended for either is told so.
//! - **By a limit on each of its processes** otherwise (`RLIMIT_DATA`): one that asks for more is
//!   refused, and most programs then end. Several processes may together pass the bound, and
//!   memory that they share is not counted.
//!
//! The seat's group is asked at its first bound program, and holds its init. In it, the init has a
//! group, `init`, and each program one, `program-<id>`, removed when its tree ends; systemd removes
//! the whole once the seat's last process has ended, however Yuna ended. Nothing is watched nor
//! polled: whether a bound was reached is read when the program ends.

mod scope;

use scope::Scope;

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::time::Instant;

use yuna_process::{MemoryHold, Seat};
use yuna_types::SeatId;

/// The bound of a program whose start gives none, in MiB, unless half the machine's memory is less:
/// Node and Chromium run under it, and a leak meets it before a machine of 8 GiB suffers.
pub const DEFAULT_BOUND_MB: u32 = 4096;

/// The least bound a start may ask, in MiB: under it, no toolkit starts.
pub const MIN_BOUND_MB: u32 = 16;

/// The group of the seat's own processes, its init and its guardians, in the seat's group.
const INIT_GROUP: &str = "init";

/// What holds a program to its bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldBy {
    /// A control group: the program and all it started, together.
    Group,
    /// The kernel's limit on each of its processes alone.
    Process,
}

/// A program's bound, as its agent is told it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProgramMemory {
    /// None for a program whose start lifted it.
    pub bound_mb: Option<u32>,
    /// None without a bound.
    pub held_by: Option<HeldBy>,
    /// Whether it was ended for its bound, or for the one its seat's programs share; none where
    /// nothing tells.
    pub bound_reached: Option<bool>,
    /// How often the groups around its own had reached a bound of theirs when it started.
    pub(super) shared_before: u64,
}

impl ProgramMemory {
    /// Reads whether program `id`, held in `group`, reached its bound, now that it, or what it left,
    /// ended.
    pub(super) fn look(&mut self, group: &SeatGroup, id: u64) {
        if self.held_by == Some(HeldBy::Group) && self.bound_reached != Some(true) {
            self.bound_reached = group.bound_reached(id, self.shared_before);
        }
    }
}

/// The bound of a program whose start asks `asked` MiB: none for 0, the default for none asked.
/// Refused, with why, under [`MIN_BOUND_MB`].
pub(super) fn bound_mb(asked: Option<u32>) -> Result<Option<u32>, String> {
    match asked {
        None => {
            let machine = rustix::system::sysinfo();
            let half = machine.totalram * u64::from(machine.mem_unit) / 2;
            let half_mb = u32::try_from(half >> 20).unwrap_or(u32::MAX);
            Ok(Some(half_mb.clamp(MIN_BOUND_MB, DEFAULT_BOUND_MB)))
        }
        Some(0) => Ok(None),
        Some(bound) if bound < MIN_BOUND_MB => Err(format!(
            "max_memory_mb is 0, for no bound, or at least {MIN_BOUND_MB}"
        )),
        Some(bound) => Ok(Some(bound)),
    }
}

/// How one program starts held: its group's list open for it to join, or the limit of each of its
/// processes.
#[derive(Debug)]
pub(super) enum Hold {
    Unbound,
    EachProcess {
        bound_mb: u32,
    },
    Group {
        bound_mb: u32,
        processes: File,
        /// [`ProgramMemory::shared_before`].
        shared_before: u64,
    },
}

impl Hold {
    /// It, as the seat's init takes it.
    pub(super) fn for_the_init(&self) -> MemoryHold<'_> {
        match self {
            Hold::Unbound => MemoryHold::Unbound,
            Hold::EachProcess { bound_mb } => MemoryHold::EachProcess(bytes(*bound_mb)),
            Hold::Group { processes, .. } => MemoryHold::Group(processes.as_fd()),
        }
    }

    /// It, as its agent is told it, the program just started.
    pub(super) fn told(&self) -> ProgramMemory {
        let (bound_mb, held_by, bound_reached) = match self {
            Hold::Unbound => (None, None, None),
            Hold::EachProcess { bound_mb } => (Some(*bound_mb), Some(HeldBy::Process), None),
            Hold::Group { bound_mb, .. } => (Some(*bound_mb), Some(HeldBy::Group), Some(false)),
        };
        let shared_before = match self {
            Hold::Group { shared_before, .. } => *shared_before,
            _ => 0,
        };
        ProgramMemory {
            bound_mb,
            held_by,
            bound_reached,
            shared_before,
        }
    }
}

fn bytes(mb: u32) -> u64 {
    u64::from(mb) << 20
}

/// A seat's control group, asked at its first bound program.
#[derive(Debug, Default)]
pub(super) enum SeatGroup {
    #[default]
    NotAsked,
    /// The scope, whose folder Yuna divides.
    Given(Scope),
    /// None to have: each process is held alone.
    Refused,
}

impl SeatGroup {
    /// How program `id` of `seat`, whose init is `init`, starts held to `bound_mb`: in a group of
    /// its own, or by a limit on each of its processes where it cannot have one, which is logged.
    /// The seat's first bound program waits for systemd, [`scope::ANSWER_BOUND`] at most.
    pub(super) fn hold(
        &mut self,
        seat: SeatId,
        init: &Seat,
        id: u64,
        bound_mb: Option<u32>,
    ) -> Hold {
        let Some(bound_mb) = bound_mb else {
            return Hold::Unbound;
        };
        if matches!(self, SeatGroup::NotAsked) {
            *self = SeatGroup::ask(seat, init);
        }
        let SeatGroup::Given(scope) = self else {
            return Hold::EachProcess { bound_mb };
        };
        let shared_mb = scope
            .bound
            .map(|bound| u32::try_from(bound >> 20).unwrap_or(u32::MAX));
        let bound_mb = shared_mb.map_or(bound_mb, |shared| bound_mb.min(shared));
        match program_group(&scope.folder, id, bound_mb) {
            Ok(processes) => Hold::Group {
                bound_mb,
                processes,
                shared_before: reached_around(&scope.folder),
            },
            Err(error) => {
                tracing::warn!(
                    seat = seat.0, program = id, %error,
                    "a program's control group cannot be made: each of its processes is bound alone"
                );
                self.remove(id);
                Hold::EachProcess { bound_mb }
            }
        }
    }

    /// Asks for `seat`'s group, and makes it ready to be divided.
    fn ask(seat: SeatId, init: &Seat) -> SeatGroup {
        let asked = Instant::now();
        let given = scope::ask(init.first_pid(), init.init_pid()).and_then(|scope| {
            let folder = scope.folder.display();
            divide(&scope.folder)
                .map_err(|error| format!("{folder} cannot be divided: {error}"))?;
            Ok(scope)
        });
        match given {
            Ok(scope) => {
                tracing::info!(
                    seat = seat.0, group = %scope.folder.display(), bound = ?scope.bound, took = ?asked.elapsed(),
                    "a seat's programs are each held in a control group"
                );
                SeatGroup::Given(scope)
            }
            Err(reason) => {
                tracing::info!(
                    seat = seat.0, %reason, took = ?asked.elapsed(),
                    "a seat has no control group: each process of its programs is bound alone"
                );
                SeatGroup::Refused
            }
        }
    }

    /// Whether program `id`'s group was ended for its bound, or for one of the groups it is in,
    /// which had been reached `shared_before` times when it started; none where nothing tells.
    pub(super) fn bound_reached(&self, id: u64, shared_before: u64) -> Option<bool> {
        let SeatGroup::Given(scope) = self else {
            return None;
        };
        let own = program_folder(&scope.folder, id).join("memory.events");
        let shared = reached_around(&scope.folder) > shared_before;
        reached_in(&fs::read_to_string(own).ok()?, shared)
    }

    /// Removes program `id`'s group, if it has one, its whole tree ended.
    pub(super) fn remove(&self, id: u64) {
        if let SeatGroup::Given(scope) = self {
            // One that a process left by a killed guardian still holds goes with the seat's.
            let _ = fs::remove_dir(program_folder(&scope.folder, id));
        }
    }
}

/// The count that `events`, a group's `memory.events`, gives as `name`.
fn count(events: &str, name: &str) -> Option<u64> {
    let counted = |line: &str| {
        line.strip_prefix(name)?
            .strip_prefix(' ')?
            .trim()
            .parse()
            .ok()
    };
    events.lines().find_map(counted)
}

/// How often `seat`, a seat's group, and each group it is in, reached a bound of its own with nothing
/// to reclaim: the seat's, or that of a slice Yuna is in too, whichever is met first.
fn reached_around(seat: &Path) -> u64 {
    let reached = |group: &Path| {
        // A group's own alone: `memory.events` counts those in it too.
        let events = fs::read_to_string(group.join("memory.events.local")).ok()?;
        count(&events, "oom")
    };
    seat.ancestors().filter_map(reached).sum()
}

/// Whether a program was ended for a bound on its memory, by the `memory.events` of its group,
/// `own`: its bound was reached with nothing to reclaim (`oom`); or one of the groups around was
/// meanwhile, `shared`, and the kernel chose this program (`oom_kill`), which a shortage of the
/// whole machine counts too.
fn reached_in(own: &str, shared: bool) -> Option<bool> {
    let reached = count(own, "oom")? > 0;
    let killed = count(own, "oom_kill").unwrap_or(0) > 0;
    Some(reached || (killed && shared))
}

/// Makes `folder`, a seat's group, ready to hold a group for each program: a group with processes
/// of its own cannot divide its memory, so those there go to [`INIT_GROUP`].
fn divide(folder: &Path) -> io::Result<()> {
    let init = folder.join(INIT_GROUP);
    fs::create_dir(&init)?;
    let list = init.join("cgroup.procs");
    for pid in fs::read_to_string(folder.join("cgroup.procs"))?.lines() {
        match write(&list, pid) {
            // It ended meanwhile.
            Err(error) if error.raw_os_error() == Some(rustix::io::Errno::SRCH.raw_os_error()) => {}
            moved => moved?,
        }
    }
    write(&folder.join("cgroup.subtree_control"), "+memory")
}

fn program_folder(folder: &Path, id: u64) -> PathBuf {
    folder.join(format!("program-{id}"))
}

/// Makes program `id`'s group in the seat's, `folder`, bound to `bound_mb`: its list, open for the
/// program to join.
fn program_group(folder: &Path, id: u64, bound_mb: u32) -> io::Result<File> {
    let group = program_folder(folder, id);
    fs::create_dir(&group)?;
    write(&group.join("memory.max"), &bytes(bound_mb).to_string())?;
    write(&group.join("memory.oom.group"), "1")?;
    match write(&group.join("memory.swap.max"), "0") {
        // A kernel without swap accounts for none.
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        written => written?,
    }
    OpenOptions::new()
        .write(true)
        .open(group.join("cgroup.procs"))
}

/// Writes `value` to the kernel's file `path`, never creating it.
fn write(path: &Path, value: &str) -> io::Result<()> {
    use std::io::Write as _;
    OpenOptions::new()
        .write(true)
        .open(path)?
        .write_all(value.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bound_is_the_default_none_or_at_least_the_least() {
        let default = bound_mb(None).expect("a default").expect("a bound");
        assert!((MIN_BOUND_MB..=DEFAULT_BOUND_MB).contains(&default));
        assert_eq!(bound_mb(Some(0)), Ok(None));
        assert_eq!(bound_mb(Some(MIN_BOUND_MB)), Ok(Some(MIN_BOUND_MB)));
        assert_eq!(bound_mb(Some(u32::MAX)), Ok(Some(u32::MAX)));
        assert!(bound_mb(Some(MIN_BOUND_MB - 1)).is_err());
        assert_eq!(bytes(u32::MAX), 4_503_599_626_321_920, "no overflow");
    }

    #[test]
    fn a_bound_reached_is_told_from_the_machines_shortage() {
        let events = |oom, killed| {
            format!("low 0\nhigh 0\nmax 12\noom {oom}\noom_kill {killed}\noom_group_kill 0\n")
        };
        let own = |oom, killed| reached_in(&events(oom, killed), false);
        assert_eq!(own(1, 3), Some(true));
        assert_eq!(own(0, 1), Some(false), "the whole machine's");
        assert_eq!(own(0, 0), Some(false));
        // A bound its seat's programs share.
        assert_eq!(reached_in(&events(0, 2), true), Some(true));
        assert_eq!(reached_in(&events(0, 0), true), Some(false), "another's");
        assert_eq!(reached_in("", true), None);
        assert_eq!(reached_in("oom many\n", true), None);
    }

    /// The bound of a slice that holds both Yuna and the seat's group is met before the seat's.
    #[test]
    fn a_bound_reached_around_the_seats_group_is_counted() {
        let slice = std::env::temp_dir().join(format!("yuna-around-{}.slice", std::process::id()));
        let seat = slice.join("yuna-seat-1.scope");
        fs::create_dir_all(&seat).expect("folders");
        assert_eq!(reached_around(&seat), 0, "memory is not counted");
        fs::write(
            slice.join("memory.events.local"),
            "max 9\noom 2\noom_kill 0\n",
        )
        .expect("events");
        assert_eq!(reached_around(&seat), 2);
        fs::write(
            seat.join("memory.events.local"),
            "max 3\noom 1\noom_kill 1\n",
        )
        .expect("events");
        assert_eq!(reached_around(&seat), 3);

        // Killed, a program is told of a bound reached since it started alone.
        let own = program_folder(&seat, 1);
        fs::create_dir_all(&own).expect("folders");
        fs::write(own.join("memory.events"), "oom 0\noom_kill 1\n").expect("events");
        let group = SeatGroup::Given(Scope {
            folder: seat,
            bound: None,
        });
        assert_eq!(group.bound_reached(1, 2), Some(true));
        assert_eq!(group.bound_reached(1, 3), Some(false), "before it started");
        fs::remove_dir_all(&slice).expect("removed");
    }
}
