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
//! It is asked once for each seat's init, and answers in 8 to 22 ms. An [`Asking`] never waits: it takes
//! each answer as it comes, and its caller, which watches the bus in Yuna's loop, gives it up after
//! [`ANSWER_BOUND`]. Every failure is a reason, for which the caller holds the programs otherwise: no
//! bus, one without systemd (a headless run's own), a refusal, silence.

use std::fs;
use std::os::fd::BorrowedFd;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use zbus::wire::{OwnedObjectPath, Type, Variant};

use crate::dbus::{BUS_INTERFACE, BUS_NAME, BUS_PATH, Body, Connection, Kind, Message};

/// The most a seat's first bound program waits for its scope, the whole exchange included.
pub(in crate::programs) const ANSWER_BOUND: Duration = Duration::from_secs(1);

const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";

/// Where the kernel shows the control groups.
const GROUPS: &str = "/sys/fs/cgroup";

/// The scope a seat was given.
#[derive(Debug)]
pub(in crate::programs) struct Scope {
    pub(super) folder: PathBuf,
    /// The most memory its processes may take together, in bytes, where Yuna's own group is bound.
    pub(super) bound: Option<u64>,
}

/// What a scope is asked for.
#[derive(Debug)]
struct Wanted {
    name: String,
    /// The processes it starts with.
    processes: Vec<i32>,
    /// The slice it goes in; systemd's default one without.
    slice: Option<String>,
    /// The most memory its processes may take together, in bytes.
    bound: Option<u64>,
}

/// What an [`Asking`] waits for: each call's answer, in this order, then the job's end.
#[derive(Debug)]
enum Step {
    /// The bus's welcome.
    Welcome,
    /// The pid that the bus sees Yuna under.
    OwnPid,
    /// The bus's word that it passes on the ends of systemd's jobs.
    Watched,
    /// The bus's word that systemd is there, waited for when it still joins.
    Present,
    /// The name of systemd's own connection, which the bus writes in all that it sends.
    Owner,
    /// systemd's word that it tells its jobs' ends.
    Told,
    /// The job that starts the scope.
    Job,
    /// The end of this job.
    Ended(OwnedObjectPath),
}

/// A call made: its serial, who was called, and what.
#[derive(Debug, Default)]
struct Called {
    serial: u32,
    called: String,
    member: &'static str,
}

/// A scope asked of systemd, over a bus of its own.
#[derive(Debug)]
pub(in crate::programs) struct Asking {
    bus: Connection,
    wanted: Wanted,
    step: Step,
    /// The call whose answer the step waits for.
    call: Called,
    /// systemd's own connection, once the bus named it.
    systemd: String,
    /// What came and no step took yet: a job may be told ended before its call is answered.
    came: Vec<Message>,
}

impl Asking {
    /// Asks for a scope that holds `first` and `init`, a seat's first process and its init, the same one
    /// in tree mode; or says why there can be none.
    pub(in crate::programs) fn begin(first: i32, init: i32) -> Result<Asking, String> {
        let bus = users_bus().ok_or("no session bus of the user's")?;
        let own_group = own_group("self").ok_or("this Yuna is in no group of the unified tree")?;
        let mut processes = vec![first];
        if init != first {
            processes.push(init);
        }
        let wanted = Wanted {
            name: format!("yuna-seat-{first}.scope"),
            processes,
            slice: slice_of(&own_group).map(str::to_owned),
            bound: least_bound(Path::new(GROUPS), &own_group),
        };
        Asking::on(&bus, wanted)
    }

    /// Asks for `wanted` on the bus listening at `socket`.
    fn on(socket: &Path, wanted: Wanted) -> Result<Asking, String> {
        let bus = Connection::connect(socket)
            .map_err(|error| format!("{}: {error}", socket.display()))?;
        Ok(Asking {
            bus,
            wanted,
            step: Step::Welcome,
            call: Called::default(),
            systemd: String::new(),
            came: Vec::new(),
        })
    }

    /// The bus's socket, to watch until it can be read, and written while
    /// [`Asking::wants_write`].
    pub(in crate::programs) fn fd(&self) -> BorrowedFd<'_> {
        self.bus.fd()
    }

    pub(in crate::programs) fn wants_write(&self) -> bool {
        self.bus.wants_write()
    }

    /// Takes what came and asks for what follows, without waiting: the scope once its seat is in it,
    /// none before; or why there is none.
    pub(in crate::programs) fn advance(&mut self) -> Result<Option<Scope>, String> {
        if !self.started()? {
            return Ok(None);
        }
        let first = self.wanted.processes[0];
        let name = &self.wanted.name;
        let group = own_group(&first.to_string()).ok_or("its init is in no group")?;
        if group.file_name().is_none_or(|last| last != name.as_str()) {
            return Err(format!(
                "systemd left its init in {}, not in {name}",
                group.display()
            ));
        }
        let folder = Path::new(GROUPS).join(group.strip_prefix("/").unwrap_or(&group));
        Ok(Some(Scope {
            folder,
            bound: self.wanted.bound,
        }))
    }

    /// As [`Asking::advance`], up to systemd's word that the scope runs.
    fn started(&mut self) -> Result<bool, String> {
        self.bus.flush().map_err(|error| error.to_string())?;
        let came = self.bus.read().map_err(|error| error.to_string())?;
        self.came.extend(came);
        loop {
            match self.take_step()? {
                Taken::Nothing => break,
                Taken::Step => {}
                Taken::Started => return Ok(true),
            }
        }
        self.bus.flush().map_err(|error| error.to_string())?;
        Ok(false)
    }

    /// Takes the answer that the step waits for, if it came, and makes the call that follows.
    fn take_step(&mut self) -> Result<Taken, String> {
        if let Step::Welcome = self.step {
            let Some(name) = self.bus.unique_name().map(str::to_owned) else {
                return Ok(Taken::Nothing);
            };
            let body = body("s", &name)?;
            self.call_bus("GetConnectionUnixProcessID", body)?;
            self.step = Step::OwnPid;
            return Ok(Taken::Step);
        }
        if let Step::Ended(job) = &self.step {
            for message in std::mem::take(&mut self.came) {
                match job_result(&message, &self.systemd, job).as_deref() {
                    Some("done") => return Ok(Taken::Started),
                    Some(result) => {
                        return Err(format!(
                            "systemd did not start {}: {result}",
                            self.wanted.name
                        ));
                    }
                    None => {}
                }
            }
            return Ok(Taken::Nothing);
        }
        let Some(answer) = take_answer(&mut self.came, self.call.serial, &self.call.called) else {
            return Ok(Taken::Nothing);
        };
        // Refused where nothing can start systemd, though it may be there: the next call tells.
        if answer.kind == Kind::Error && !matches!(self.step, Step::Present) {
            return Err(format!("{}: {}", self.call.member, answer.error_text()));
        }
        self.step = match self.step {
            Step::Welcome | Step::Ended(_) => return Ok(Taken::Nothing),
            Step::OwnPid => {
                // In a PID namespace of its own, the pids Yuna would give systemd are other processes'.
                if answer.body::<u32>("u").map_err(|error| error.to_string())? != std::process::id()
                {
                    return Err(
                        "this Yuna is in a PID namespace of its own, which systemd is not in"
                            .to_owned(),
                    );
                }
                let ended = format!(
                    "type='signal',sender='{SYSTEMD}',path='{SYSTEMD_PATH}',\
                     interface='{MANAGER}',member='JobRemoved'"
                );
                self.call_bus("AddMatch", body("s", &ended)?)?;
                Step::Watched
            }
            Step::Watched => {
                self.call_bus("StartServiceByName", body("su", &(SYSTEMD, 0_u32))?)?;
                Step::Present
            }
            Step::Present => {
                self.call_bus("GetNameOwner", body("s", &SYSTEMD)?)?;
                Step::Owner
            }
            Step::Owner => {
                self.systemd = answer.body("s").map_err(|error| error.to_string())?;
                self.call_systemd("Subscribe", Body::empty())?;
                Step::Told
            }
            Step::Told => {
                let asked = self.wanted.body()?;
                self.call_systemd("StartTransientUnit", asked)?;
                Step::Job
            }
            Step::Job => Step::Ended(answer.body("o").map_err(|error| error.to_string())?),
        };
        Ok(Taken::Step)
    }

    /// Calls the bus itself.
    fn call_bus(&mut self, member: &'static str, body: Body) -> Result<(), String> {
        self.call(BUS_NAME, BUS_PATH, BUS_INTERFACE, member, body)
    }

    /// Calls systemd's manager, by its connection's own name.
    fn call_systemd(&mut self, member: &'static str, body: Body) -> Result<(), String> {
        let systemd = self.systemd.clone();
        self.call(&systemd, SYSTEMD_PATH, MANAGER, member, body)
    }

    /// Calls `member` of `destination`, whose answer the next step waits for.
    fn call(
        &mut self,
        destination: &str,
        path: &str,
        interface: &str,
        member: &'static str,
        body: Body,
    ) -> Result<(), String> {
        let call = Message::method_call(destination, path, interface, member, body);
        let serial = self.bus.send(call).map_err(|error| error.to_string())?;
        self.call = Called {
            serial,
            called: destination.to_owned(),
            member,
        };
        Ok(())
    }
}

/// What a look at what came gave an [`Asking`].
enum Taken {
    Nothing,
    Step,
    /// systemd started the scope.
    Started,
}

impl Wanted {
    /// It, as `StartTransientUnit` takes it.
    fn body(&self) -> Result<Body, String> {
        let pids: Vec<u32> = self
            .processes
            .iter()
            .map(|pid| pid.cast_unsigned())
            .collect();
        let mut properties = vec![
            Property("Description", Variant::from("The programs of a Yuna seat")),
            Property("PIDs", Variant::from(pids)),
            Property("Delegate", Variant::from(true)),
            Property("CollectMode", Variant::from("inactive-or-failed")),
        ];
        if let Some(slice) = &self.slice {
            properties.push(Property("Slice", Variant::from(slice.as_str())));
        }
        if let Some(bound) = self.bound {
            properties.push(Property("MemoryMax", Variant::from(bound)));
        }
        let none: [(&str, Vec<Property<'_>>); 0] = [];
        body(
            "ssa(sv)a(sa(sv))",
            &(self.name.as_str(), "fail", properties, none),
        )
    }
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

/// Takes from `came` the answer to the call `serial` made to `called`: from `called`, or from the bus,
/// which answers for a connection that left.
fn take_answer(came: &mut Vec<Message>, serial: u32, called: &str) -> Option<Message> {
    let answer = came.iter().position(|message| {
        let sender = message.sender.as_deref();
        message.reply_serial == Some(serial) && (sender == Some(called) || sender == Some(BUS_NAME))
    })?;
    Some(came.remove(answer))
}

/// How `job` ended, `done` when all went well, if `message` is `systemd` telling it.
fn job_result(message: &Message, systemd: &str, job: &OwnedObjectPath) -> Option<String> {
    if message.sender.as_deref() != Some(systemd) || message.member.as_deref() != Some("JobRemoved")
    {
        return None;
    }
    let told = message.body::<(u32, OwnedObjectPath, String, String)>("uoss");
    let (_, ended, _, result) = told.ok()?;
    (ended == *job).then_some(result)
}

/// `value` as a body of `signature`.
fn body<T: Serialize>(signature: &str, value: &T) -> Result<Body, String> {
    Body::new(signature, value).map_err(|error| error.to_string())
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "a test's threads are not Yuna's tasks (ADR-0152)"
)]
mod tests {
    use std::time::Instant;

    use rustix::event::{PollFd, PollFlags, Timespec, poll};

    use super::*;
    use crate::dbus::tests::Daemon;

    /// Waits until `fd` can be read, until `until` at most: whether it can.
    fn readable(fd: BorrowedFd<'_>, until: Instant) -> bool {
        let left = until.saturating_duration_since(Instant::now());
        let timeout = Timespec::try_from(left).expect("a timeout");
        let mut fds = [PollFd::from_borrowed_fd(fd, PollFlags::IN)];
        matches!(poll(&mut fds, Some(&timeout)), Ok(1..))
    }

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

    /// As it comes from the bus, which writes who sent it.
    fn from(sender: &str, mut message: Message) -> Message {
        message.sender = Some(sender.to_owned());
        message
    }

    #[test]
    fn an_answer_comes_from_who_was_called() {
        let mut call =
            Message::method_call(BUS_NAME, BUS_PATH, BUS_INTERFACE, "Any", Body::empty());
        call.serial = 7;
        let reply = || Message::method_return(&call, Body::empty());
        let mut came = vec![from(":1.66", reply()), from(":1.66", reply())];
        assert!(take_answer(&mut came, 7, ":1.2").is_none());
        came.insert(1, from(":1.2", reply()));
        assert!(take_answer(&mut came, 8, ":1.2").is_none());
        let answer = take_answer(&mut came, 7, ":1.2").expect("its answer");
        assert_eq!(answer.sender.as_deref(), Some(":1.2"));
        assert_eq!(came.len(), 2);
    }

    #[test]
    fn a_jobs_end_is_told_by_systemd() {
        let job = |path: &str| OwnedObjectPath::try_from(path).expect("a path");
        let ended = job("/org/freedesktop/systemd1/job/5");
        let told = |sender: &str, result: &str| {
            let told = body("uoss", &(5_u32, &ended, "a.scope", result)).expect("a body");
            from(
                sender,
                Message::signal(SYSTEMD_PATH, MANAGER, "JobRemoved", told),
            )
        };
        let result = |message: Message| job_result(&message, ":1.2", &ended);
        assert_eq!(result(told(":1.66", "failed")), None);
        assert_eq!(result(told(":1.2", "failed")).as_deref(), Some("failed"));
        assert_eq!(result(told(":1.2", "done")).as_deref(), Some("done"));
        let another = job("/org/freedesktop/systemd1/job/6");
        assert_eq!(job_result(&told(":1.2", "done"), ":1.2", &another), None);
    }

    /// What a systemd of the test's does when it is asked for a scope.
    #[derive(Clone, Copy)]
    enum Asked {
        Starts,
        Leaves,
    }

    /// What the test's systemd answers `call` with; none when it leaves the bus.
    fn answers(call: &Message, asked: Asked) -> Option<Vec<Message>> {
        match (call.member.as_deref(), asked) {
            (Some("Subscribe"), _) => Some(vec![Message::method_return(call, Body::empty())]),
            (Some("StartTransientUnit"), Asked::Leaves) => None,
            (Some("StartTransientUnit"), Asked::Starts) => {
                let job = OwnedObjectPath::try_from("/org/freedesktop/systemd1/job/5");
                let job = job.expect("a path");
                let ended = body("uoss", &(5_u32, &job, "a.scope", "done")).expect("a body");
                Some(vec![
                    Message::method_return(call, body("o", &job).expect("a body")),
                    Message::signal(SYSTEMD_PATH, MANAGER, "JobRemoved", ended),
                ])
            }
            _ => Some(Vec::new()),
        }
    }

    /// Serves as the systemd of the bus at `socket`, joined after `late`, until the bus ends.
    fn serve_as_systemd(socket: &Path, late: Duration, asked: Asked, until: Instant) {
        std::thread::sleep(late);
        let mut bus = Connection::connect(socket).expect("the bus");
        let named = body("su", &(SYSTEMD, 0_u32)).expect("a body");
        let name = Message::method_call(BUS_NAME, BUS_PATH, BUS_INTERFACE, "RequestName", named);
        bus.send(name).expect("sent");
        while bus.flush().is_ok() && readable(bus.fd(), until) {
            for call in bus.read().unwrap_or_default() {
                let Some(answers) = answers(&call, asked) else {
                    return;
                };
                for answer in answers {
                    bus.send(answer).expect("sent");
                }
            }
        }
    }

    /// Asks a scope of a systemd that joins the bus after `late`: no look at what came waits.
    fn scope_from(name: &str, late: Duration, asked: Asked) -> Result<(), String> {
        let bus = Daemon::expecting(name, SYSTEMD);
        // Longer than Yuna's own bound, for a loaded machine.
        let until = Instant::now() + Duration::from_secs(10);
        let wanted = Wanted {
            name: "a.scope".to_owned(),
            processes: vec![1],
            slice: None,
            bound: None,
        };
        let mut yuna = Asking::on(&bus.socket, wanted).expect("the bus");
        let socket = bus.socket.clone();
        std::thread::scope(|threads| {
            threads.spawn(move || serve_as_systemd(&socket, late, asked, until));
            let started = loop {
                match yuna.started() {
                    Ok(true) => break Ok(()),
                    Ok(false) => assert!(readable(yuna.fd(), until), "at {:?}", yuna.step),
                    Err(error) => break Err(error),
                }
            };
            drop(bus);
            started
        })
    }

    #[test]
    fn a_systemd_that_still_joins_the_bus_is_waited_for() {
        let late = Duration::from_millis(200);
        assert_eq!(scope_from("late", late, Asked::Starts), Ok(()));
    }

    #[test]
    fn a_systemd_that_leaves_is_told_by_the_bus() {
        let told = scope_from("leaves", Duration::ZERO, Asked::Leaves).expect_err("no scope");
        assert!(told.contains("NoReply"), "{told}");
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

    #[test]
    fn a_scope_is_asked_as_recorded() {
        let ask = |slice: Option<&str>, bound| {
            let wanted = Wanted {
                name: "yuna-seat-42.scope".to_owned(),
                processes: vec![42, 43],
                slice: slice.map(str::to_owned),
                bound,
            };
            let body = wanted.body().expect("a body");
            Message::method_call(":1.2", SYSTEMD_PATH, MANAGER, "StartTransientUnit", body)
        };
        crate::dbus::tests::assert_sent_as_recorded(&[
            ("scope bare".to_owned(), ask(None, None)),
            (
                "scope bound".to_owned(),
                ask(Some("app.slice"), Some(5 << 30)),
            ),
        ]);
    }
}
