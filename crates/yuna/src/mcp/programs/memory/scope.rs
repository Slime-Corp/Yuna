//! A seat's control group, asked of the user's systemd: a scope, a unit made for processes that
//! run already, which the seat's init joins and Yuna divides.
//!
//! Only systemd may make a group where Yuna runs: the tree of groups has one writer. It gives a
//! scope to divide (`Delegate`), in the slice Yuna itself is in, so that what bounds that slice
//! bounds the programs too. The groups Yuna is in below its slice, a service's or a scope's, do not
//! hold it: the least memory they and the slice allow is written on the scope (`MemoryMax`), so
//! that a seat's programs are never let past it together. Yuna's own group and each seat's scope
//! may then take that much each, where the group held them all. The scope ends with its last process, whatever became of Yuna.
//!
//! This waits, once for each seat's init, as the init's own start does: 8 to 22 ms where systemd
//! answers, [`ANSWER_BOUND`] at most. Every failure is a reason, for which the caller holds the
//! programs otherwise: no bus, one without systemd (a headless run's own), a refusal, silence.

use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use serde::Serialize;
use zbus::wire::{OwnedObjectPath, Type, Variant};

use crate::dbus::{BUS_INTERFACE, BUS_NAME, BUS_PATH, Body, Connection, Kind, Message};

/// The most a seat's first bound program waits for its scope, the whole exchange included.
pub(super) const ANSWER_BOUND: Duration = Duration::from_secs(1);

const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";

/// Where the kernel shows the control groups.
const GROUPS: &str = "/sys/fs/cgroup";

/// The scope a seat was given.
#[derive(Debug)]
pub(in crate::mcp::programs) struct Scope {
    pub(super) folder: PathBuf,
    /// The most memory its processes may take together, in bytes, where Yuna's own group is bound.
    pub(super) bound: Option<u64>,
}

/// A new scope that holds `first` and `init`, a seat's first process and its init, the same one in
/// tree mode; or why there is none.
pub(super) fn ask(first: i32, init: i32) -> Result<Scope, String> {
    let bus = users_bus().ok_or("no session bus of the user's")?;
    let own_group = own_group("self").ok_or("this Yuna is in no group of the unified tree")?;
    let name = format!("yuna-seat-{first}.scope");
    let mut talk = Talk::with(&bus, Instant::now() + ANSWER_BOUND)?;
    talk.check_same_pids()?;
    let mut processes = vec![first];
    if init != first {
        processes.push(init);
    }
    let bound = least_bound(Path::new(GROUPS), &own_group);
    talk.start_scope(&name, &processes, slice_of(&own_group), bound)?;
    let group = own_group_of(first).ok_or("its init is in no group")?;
    if group.file_name().is_none_or(|last| last != name.as_str()) {
        return Err(format!(
            "systemd left its init in {}, not in {name}",
            group.display()
        ));
    }
    let folder = Path::new(GROUPS).join(group.strip_prefix("/").unwrap_or(&group));
    Ok(Scope { folder, bound })
}

fn own_group_of(pid: i32) -> Option<PathBuf> {
    own_group(&pid.to_string())
}

/// The group of `process`, a pid or `self`, in the unified tree.
fn own_group(process: &str) -> Option<PathBuf> {
    let groups = fs::read_to_string(format!("/proc/{process}/cgroup")).ok()?;
    let path = groups.lines().find_map(|line| line.strip_prefix("0::"))?;
    Some(PathBuf::from(path))
}

/// The least memory that `group` and those it is in may take, in bytes, of the groups shown in
/// `groups`; none when none is bound.
fn least_bound(groups: &Path, group: &Path) -> Option<u64> {
    let group = group.strip_prefix("/").unwrap_or(group);
    let bound = |one: &Path| {
        // Absent where memory is not counted, and `max` where it is and has no bound.
        let bound = fs::read_to_string(groups.join(one).join("memory.max")).ok()?;
        bound.trim().parse().ok()
    };
    group.ancestors().filter_map(bound).min()
}

/// The slice of the user's systemd that `group` is in, the deepest; none outside their systemd,
/// which then puts the scope in its default one.
fn slice_of(group: &Path) -> Option<&str> {
    let names: Vec<&str> = group.to_str()?.split('/').collect();
    let manager = names.iter().rposition(|name| {
        name.starts_with("user@") && Path::new(name).extension().is_some_and(|e| e == "service")
    })?;
    names[manager + 1..]
        .iter()
        .rfind(|name| Path::new(name).extension().is_some_and(|e| e == "slice"))
        .copied()
}

/// The socket of the user's session bus: the one the environment names, else the one systemd's
/// users have.
fn users_bus() -> Option<PathBuf> {
    match std::env::var("DBUS_SESSION_BUS_ADDRESS") {
        Ok(address) => socket_of(&address),
        Err(_) => std::env::var_os("XDG_RUNTIME_DIR").map(|folder| Path::new(&folder).join("bus")),
    }
}

/// The socket of the first `unix:path=` of a bus's `address`, a list separated by semicolons.
fn socket_of(address: &str) -> Option<PathBuf> {
    let path = address
        .split(';')
        .filter_map(|one| one.strip_prefix("unix:"))
        .flat_map(|keys| keys.split(','))
        .find_map(|key| key.strip_prefix("path="))?;
    let mut bytes = Vec::new();
    let mut rest = path.bytes();
    while let Some(byte) = rest.next() {
        if byte == b'%' {
            let digit = |byte: u8| char::from(byte).to_digit(16);
            let value = digit(rest.next()?)? * 16 + digit(rest.next()?)?;
            bytes.push(u8::try_from(value).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

/// A scope's property, as `StartTransientUnit` takes it.
#[derive(Serialize, Type)]
struct Property<'a>(&'a str, Variant<'a>);

/// A conversation with the bus, waited for until `until`.
struct Talk {
    bus: Connection,
    until: Instant,
    /// What came and was not asked for yet: a job may be told ended before its call is answered.
    came: Vec<Message>,
}

impl Talk {
    /// Joins the bus listening at `socket`.
    fn with(socket: &Path, until: Instant) -> Result<Talk, String> {
        let bus = Connection::connect(socket)
            .map_err(|error| format!("{}: {error}", socket.display()))?;
        let mut talk = Talk {
            bus,
            until,
            came: Vec::new(),
        };
        while talk.bus.unique_name().is_none() {
            talk.wait()?;
        }
        Ok(talk)
    }

    /// Checks that the bus sees Yuna under the pid Yuna has: in a PID namespace of its own, the
    /// pids Yuna would give systemd are other processes'.
    fn check_same_pids(&mut self) -> Result<(), String> {
        let name = self.bus.unique_name().unwrap_or_default().to_owned();
        let body = body("s", &name)?;
        let answer = self.call_bus("GetConnectionUnixProcessID", body)?;
        let seen: u32 = answer.body("u").map_err(|error| error.to_string())?;
        if seen == std::process::id() {
            Ok(())
        } else {
            Err("this Yuna is in a PID namespace of its own, which systemd is not in".to_owned())
        }
    }

    /// Has systemd start the scope `name` in `slice`, with `processes`, held to `bound` bytes of
    /// memory together if given, and waits until it has.
    fn start_scope(
        &mut self,
        name: &str,
        processes: &[i32],
        slice: Option<&str>,
        bound: Option<u64>,
    ) -> Result<(), String> {
        let ended = format!(
            "type='signal',sender='{SYSTEMD}',path='{SYSTEMD_PATH}',interface='{MANAGER}',\
             member='JobRemoved'"
        );
        self.call_bus("AddMatch", body("s", &ended)?)?;
        // systemd tells its jobs' ends to a bus on which someone asked for them.
        self.call(SYSTEMD, SYSTEMD_PATH, MANAGER, "Subscribe", Body::empty())?;

        let pids: Vec<u32> = processes.iter().map(|pid| pid.cast_unsigned()).collect();
        let mut properties = vec![
            Property("Description", Variant::from("The programs of a Yuna seat")),
            Property("PIDs", Variant::from(pids)),
            Property("Delegate", Variant::from(true)),
            Property("CollectMode", Variant::from("inactive-or-failed")),
        ];
        if let Some(slice) = slice {
            properties.push(Property("Slice", Variant::from(slice)));
        }
        if let Some(bound) = bound {
            properties.push(Property("MemoryMax", Variant::from(bound)));
        }
        let none: [(&str, Vec<Property<'_>>); 0] = [];
        let asked = body("ssa(sv)a(sa(sv))", &(name, "fail", properties, none))?;
        let job = self.call(SYSTEMD, SYSTEMD_PATH, MANAGER, "StartTransientUnit", asked)?;
        let job: OwnedObjectPath = job.body("o").map_err(|error| error.to_string())?;
        loop {
            for message in std::mem::take(&mut self.came) {
                if message.member.as_deref() != Some("JobRemoved") {
                    continue;
                }
                let told = message.body::<(u32, OwnedObjectPath, String, String)>("uoss");
                match told {
                    Ok((_, ended, _, result)) if ended == job => {
                        return if result == "done" {
                            Ok(())
                        } else {
                            Err(format!("systemd did not start {name}: {result}"))
                        };
                    }
                    _ => {}
                }
            }
            self.wait()?;
        }
    }

    /// Calls the bus itself.
    fn call_bus(&mut self, member: &str, body: Body) -> Result<Message, String> {
        self.call(BUS_NAME, BUS_PATH, BUS_INTERFACE, member, body)
    }

    /// Calls `member`, and waits for its answer: its reply, or its error as the reason.
    fn call(
        &mut self,
        destination: &str,
        path: &str,
        interface: &str,
        member: &str,
        body: Body,
    ) -> Result<Message, String> {
        let call = Message::method_call(destination, path, interface, member, body);
        let serial = self.bus.send(call).map_err(|error| error.to_string())?;
        loop {
            let answer = self
                .came
                .iter()
                .position(|message| message.reply_serial == Some(serial));
            if let Some(index) = answer {
                let answer = self.came.remove(index);
                return match answer.kind {
                    Kind::Error => Err(format!("{member}: {}", answer.error_text())),
                    _ => Ok(answer),
                };
            }
            self.wait()?;
        }
    }

    /// Writes what waits, and waits for something to come, within the bound.
    fn wait(&mut self) -> Result<(), String> {
        self.bus.flush().map_err(|error| error.to_string())?;
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(format!("no answer from systemd within {ANSWER_BOUND:?}"));
        }
        let mut events = PollFlags::IN;
        if self.bus.wants_write() {
            events |= PollFlags::OUT;
        }
        let timeout = Timespec::try_from(left).ok();
        let fd = self.bus.fd();
        match poll(
            &mut [PollFd::from_borrowed_fd(fd, events)],
            timeout.as_ref(),
        ) {
            Ok(_) | Err(Errno::INTR) => {}
            Err(error) => return Err(error.to_string()),
        }
        let came = self.bus.read().map_err(|error| error.to_string())?;
        self.came.extend(came);
        Ok(())
    }
}

/// `value` as a body of `signature`.
fn body<T: Serialize>(signature: &str, value: &T) -> Result<Body, String> {
    Body::new(signature, value).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_buss_socket_is_read_from_its_address() {
        let socket = |address| socket_of(address);
        assert_eq!(
            socket("unix:path=/run/user/1000/bus,guid=0a"),
            Some(PathBuf::from("/run/user/1000/bus"))
        );
        assert_eq!(
            socket("tcp:host=localhost;unix:guid=0a,path=/a%20b"),
            Some(PathBuf::from("/a b"))
        );
        for none in ["", "unix:abstract=/tmp/bus", "unix:path=/a%2", "path=/a"] {
            assert_eq!(socket(none), None, "{none:?}");
        }
    }

    #[test]
    fn a_scope_goes_in_the_deepest_slice_of_the_users_systemd() {
        let slice = |group: &str| slice_of(Path::new(group)).map(str::to_owned);
        let manager = "/user.slice/user-1000.slice/user@1000.service";
        assert_eq!(
            slice(&format!("{manager}/app.slice/app-a.slice/b.service/shell")),
            Some("app-a.slice".to_owned())
        );
        assert_eq!(slice(&format!("{manager}/init.scope")), None);
        // A session of the system's: its slices are not the user's systemd's.
        assert_eq!(slice("/user.slice/user-1000.slice/session-3.scope"), None);
        assert_eq!(slice("/"), None);
    }

    #[test]
    fn the_least_bound_of_the_groups_above_counts() {
        let groups = std::env::temp_dir().join(format!("yuna-groups-{}", std::process::id()));
        let yuna = groups.join("user.slice/app.slice/yuna.service");
        fs::create_dir_all(&yuna).expect("folders");
        let least = || least_bound(&groups, Path::new("/user.slice/app.slice/yuna.service"));
        assert_eq!(least(), None, "memory is not counted");
        fs::write(yuna.join("memory.max"), "max\n").expect("a bound");
        assert_eq!(least(), None);
        fs::write(groups.join("user.slice/memory.max"), "5000\n").expect("a bound");
        assert_eq!(least(), Some(5000));
        fs::write(yuna.join("memory.max"), "300\n").expect("a bound");
        fs::write(groups.join("user.slice/app.slice/memory.max"), "4000\n").expect("a bound");
        assert_eq!(least(), Some(300));
        fs::remove_dir_all(&groups).expect("removed");
    }
}
