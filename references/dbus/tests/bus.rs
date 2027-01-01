//! Both clients on one real bus, the development shell's `dbus-daemon`, speaking to each other: each serves the other's
//! calls, answers them and signals, and each is told the same by the bus.

use std::io::{BufRead, BufReader};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use uwui_dbus::{Address, BUS_INTERFACE, BUS_NAME, BUS_PATH, Descriptors, ObjectPath, Variant};
use yuna_dbus_reference::{Reading, replaced};
use zbus::wire::{OwnedObjectPath, Variant as OldVariant};

/// A `dbus-daemon` of the test's own, in a folder of its own; killed when dropped.
struct Daemon {
    child: Child,
    folder: PathBuf,
}

impl Daemon {
    fn start() -> Daemon {
        let program = std::env::var_os("YUNA_DBUS_DAEMON").expect("the development shell sets it");
        let folder = std::env::temp_dir().join(format!("yuna-dbus-both-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&folder)
            .expect("a folder");
        let configuration = folder.join("bus.conf");
        let text = format!(
            "<busconfig><type>session</type><listen>{}</listen><auth>EXTERNAL</auth>\
             <policy context=\"default\"><allow send_destination=\"*\"/>\
             <allow eavesdrop=\"false\"/><allow own=\"*\"/></policy></busconfig>",
            Address::unix(folder.join("bus"))
        );
        std::fs::write(&configuration, text).expect("a configuration");
        let mut child = Command::new(program)
            .arg("--nofork")
            .arg(format!("--config-file={}", configuration.display()))
            .arg("--print-address")
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("dbus-daemon starts");
        let mut line = String::new();
        let output = child.stdout.take().expect("its output");
        BufReader::new(output)
            .read_line(&mut line)
            .expect("its address");
        assert!(line.starts_with("unix:path="), "{line}");
        Daemon { child, folder }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// Waits 50 ms at most for one of `sockets` to have something to read.
fn wait_for(sockets: [BorrowedFd<'_>; 2]) {
    let mut sockets = sockets.map(|socket| PollFd::from_borrowed_fd(socket, PollFlags::IN));
    let timeout = Timespec {
        tv_sec: 0,
        tv_nsec: 50_000_000,
    };
    poll(&mut sockets, Some(&timeout)).expect("a poll");
}

/// Serves with one client and calls with the other: what the caller was told, but for the serials and the names that the
/// bus gave; and what the server was asked.
macro_rules! dialogue {
    ($server:ident, $caller:ident, $server_is:ident, $caller_is:ident) => {{
        let until = Instant::now() + Duration::from_secs(10);
        let mut told: Vec<Reading> = Vec::new();
        let mut asked: Vec<Reading> = Vec::new();
        send!(
            $server_is,
            $server,
            call!($server_is, "RequestName", request_name!($server_is))
        );
        // The name first: a call to one that nobody holds is refused.
        while asked.is_empty() {
            pump!(
                $server_is,
                $server,
                |message| if message.reply_serial.is_some() {
                    asked.push(reading!($server_is, message));
                }
            );
            pump!($caller_is, $caller, |_message| {});
            wait_for([$server.as_fd(), $caller.as_fd()]);
            assert!(Instant::now() < until, "no name in 10 s");
        }
        send!(
            $caller_is,
            $caller,
            call!($caller_is, "AddMatch", rule!($caller_is))
        );
        for member in ["Reference", "Picture", "Missing"] {
            send!($caller_is, $caller, service!($caller_is, member));
        }
        while told.len() < 5 {
            pump!($server_is, $server, |message| if message.member.as_deref()
                != Some("NameAcquired")
            {
                let member = message.member.clone().unwrap_or_default();
                asked.push(reading!($server_is, message));
                for answer in answers!($server_is, message, member.as_str()) {
                    send!($server_is, $server, answer);
                }
            });
            pump!($caller_is, $caller, |message| if message.member.as_deref()
                != Some("NameAcquired")
            {
                told.push(reading!($caller_is, message));
            });
            wait_for([$server.as_fd(), $caller.as_fd()]);
            assert!(Instant::now() < until, "{told:?} alone in 10 s");
        }
        (asked, told)
    }};
}

macro_rules! send {
    (old, $connection:ident, $message:expr) => {
        $connection.send($message).expect("sent")
    };
    (new, $connection:ident, $message:expr) => {
        $connection.send(&$message).expect("sent")
    };
}

macro_rules! pump {
    ($_side:ident, $connection:ident, |$message:ident| $take:expr) => {
        $connection.flush().expect("a write");
        for $message in $connection.read().expect("a read") {
            $take;
        }
        $connection.flush().expect("a write");
    };
}

macro_rules! reading {
    (old, $message:ident) => {
        without_names(Reading::of_replaced(&$message))
    };
    (new, $message:ident) => {
        without_names(Reading::of_uwui(&$message))
    };
}

macro_rules! call {
    (old, $member:literal, $body:expr) => {
        replaced::Message::method_call(BUS_NAME, BUS_PATH, BUS_INTERFACE, $member, $body)
    };
    (new, $member:literal, $body:expr) => {
        uwui_dbus::Message::method_call(BUS_NAME, BUS_PATH, BUS_INTERFACE, $member, $body)
    };
}

macro_rules! request_name {
    (old) => {
        replaced::Body::new("su", &(SERVICE, 4_u32)).expect("a body")
    };
    (new) => {
        uwui_dbus::Body::new((SERVICE, 4_u32)).expect("a body")
    };
}

macro_rules! rule {
    (old) => {
        replaced::Body::new("s", RULE).expect("a body")
    };
    (new) => {
        uwui_dbus::Body::new((RULE,)).expect("a body")
    };
}

macro_rules! service {
    (old, $member:ident) => {{
        let body = replaced::Body::new("ss", &("a", "b")).expect("a body");
        replaced::Message::method_call(SERVICE, "/a", SERVICE, $member, body)
    }};
    (new, $member:ident) => {{
        let body = uwui_dbus::Body::new(("a", "b")).expect("a body");
        uwui_dbus::Message::method_call(SERVICE, "/a", SERVICE, $member, body)
    }};
}

/// What the service answers: a structure, a dictionary and a signal, or an error.
macro_rules! answers {
    (old, $call:ident, $member:expr) => {{
        use replaced::{Body, Message};
        match $member {
            "Reference" => {
                let path = OwnedObjectPath::try_from("/a/b").expect("a path");
                let body = Body::new("(so)", &(":1.4", path)).expect("a body");
                vec![Message::method_return(&$call, body)]
            }
            "Picture" => {
                let values = std::collections::HashMap::from([("width", OldVariant::from(3_u32))]);
                let body = Body::new("a{sv}", &values).expect("a body");
                let changed = Body::new("v", &OldVariant::from(1.5_f64)).expect("a body");
                vec![
                    Message::method_return(&$call, body),
                    Message::signal("/a", SERVICE, "Changed", changed),
                ]
            }
            _ => vec![Message::error(&$call, "a.b.Missing", "nothing here")],
        }
    }};
    (new, $call:ident, $member:expr) => {{
        use uwui_dbus::{Body, Message};
        match $member {
            "Reference" => {
                let path = ObjectPath::new("/a/b").expect("a path");
                let body = Body::new(((":1.4", path),)).expect("a body");
                vec![Message::method_return(&$call, body)]
            }
            "Picture" => {
                let values = std::collections::HashMap::from([("width", Variant::new(3_u32))]);
                let body = Body::new((values,)).expect("a body");
                let changed = Body::new((Variant::new(1.5_f64),)).expect("a body");
                vec![
                    Message::method_return(&$call, body),
                    Message::signal("/a", SERVICE, "Changed", changed),
                ]
            }
            _ => vec![Message::error(&$call, "a.b.Missing", "nothing here")],
        }
    }};
}

const SERVICE: &str = "org.yuna.Both";
const RULE: &str = "type='signal',interface='org.yuna.Both'";

/// `reading` without the names that the bus gave its connections, which differ from one run to the next.
fn without_names(mut reading: Reading) -> Reading {
    reading.header.truncate(2);
    // The serials too: each side counts its own.
    reading.header[0] = reading.header[0]
        .rsplitn(2, ' ')
        .last()
        .unwrap_or_default()
        .to_owned();
    reading
}

#[test]
fn each_client_serves_and_calls_the_other_alike() {
    let bus = Daemon::start();
    let socket = bus.folder.join("bus");
    let old = || replaced::Connection::connect(&socket).expect("a connection");
    let new = || {
        let address = Address::unix(&socket);
        uwui_dbus::Connection::connect(&address, Descriptors::Refused).expect("a connection")
    };
    let alone = {
        let (mut server, mut caller) = (old(), old());
        dialogue!(server, caller, old, old)
    };
    let serves = {
        let (mut server, mut caller) = (new(), old());
        dialogue!(server, caller, new, old)
    };
    let calls = {
        let (mut server, mut caller) = (old(), new());
        dialogue!(server, caller, old, new)
    };
    let both = {
        let (mut server, mut caller) = (new(), new());
        dialogue!(server, caller, new, new)
    };
    assert_eq!(alone.1.len(), 5);
    assert_eq!(serves, alone);
    assert_eq!(calls, alone);
    assert_eq!(both, alone);
}
