//! What Yuna sends, compared with the bytes recorded before its client was uwui's; what this module adds to
//! that client; and a bus of the tests' own. The client itself is tested in uwui's repository, and beside the
//! one that Yuna had in `references/dbus`.

use std::io::{BufRead, BufReader};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use super::*;

/// What Yuna sent before it took uwui's D-Bus, of its registry's answers, its session bus's, a walk's
/// questions and a scope's: a label, then the message's bytes, escaped as Rust writes them, each on a line.
/// Its calls to the bus itself are not here: the tests over a real one make them.
const SENT: &str = include_str!("sent.txt");

/// Whether each of `messages` goes as it was recorded under its label, byte for byte, the bytes of its
/// serial, 11, among them, and nothing recorded under the same first word is left out. A program reads what
/// comes from these bytes alone.
pub(crate) fn assert_sent_as_recorded(messages: &[(String, Message)]) {
    let recorded = |label: &str| {
        SENT.lines()
            .find_map(|line| line.strip_prefix(label)?.strip_prefix(": "))
    };
    let mut others = String::new();
    for (label, message) in messages {
        let bytes = message
            .encode(11)
            .expect("encoded")
            .escape_ascii()
            .to_string();
        if recorded(label) != Some(&bytes) {
            others.push_str(&format!("{label}: {bytes}\n"));
        }
    }
    assert!(others.is_empty(), "sent, and not as recorded:\n{others}");
    let kind = |label: &str| label.split(' ').next().map(str::to_owned);
    let compared = messages.first().and_then(|(label, _)| kind(label));
    let recorded = SENT.lines().filter(|line| kind(line) == compared).count();
    assert_eq!(
        recorded,
        messages.len(),
        "of {compared:?}, recorded and compared"
    );
}

/// zbus writes the fields of a structure given alone as so many arguments: they are read all
/// the same, and nothing else is.
#[test]
fn a_structure_is_read_in_both_ways_that_programs_write_it() {
    type Reference = (String, ObjectPath);
    let reference = || (":1.4".to_owned(), ObjectPath::new("/a").expect("a path"));
    let signal =
        |body: Result<Body, MessageError>| Message::signal("/a", "a.b", "c", body.expect("a body"));
    let whole = signal(Body::new((reference(),)));
    let fields = signal(Body::new(reference()));
    assert_eq!((whole.signature(), fields.signature()), ("(so)", "so"));
    assert_eq!(structure::<Reference>(&whole), Ok(reference()));
    assert_eq!(structure::<Reference>(&fields), Ok(reference()));
    for other in [
        signal(Body::new((":1.4",))),
        signal(Body::new(((1_i32, 2_i32),))),
    ] {
        assert!(structure::<Reference>(&other).is_err(), "{other:?}");
    }
}

/// Why a bus cannot be reached is told whole: uwui's error names its cause apart.
#[test]
fn an_error_is_explained_with_its_cause() {
    let nowhere = Address::unix("/nowhere/bus");
    let error = connect(&nowhere).expect_err("no bus there");
    assert_eq!(
        explained(&error),
        "the bus's socket failed: No such file or directory (os error 2)"
    );
}

/// A `dbus-daemon` of the test's own, on a socket in a folder of its own; killed when dropped.
pub(crate) struct Daemon {
    child: Child,
    folder: PathBuf,
    pub(crate) socket: PathBuf,
}

impl Daemon {
    /// A bus that `service` may still join, as systemd does its user's: a call to its name waits for it.
    pub(crate) fn expecting(name: &str, service: &str) -> Daemon {
        let program = find_daemon().expect("the development shell gives dbus-daemon");
        let folder = std::env::temp_dir().join(format!("yuna-dbus-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&folder)
            .expect("a folder");
        let socket = folder.join("bus");
        let configuration = folder.join("bus.conf");
        std::fs::write(&configuration, format!(
            "<busconfig><type>session</type><listen>{}</listen><auth>EXTERNAL</auth>\
             <servicedir>{}</servicedir>\
             <policy context=\"default\"><allow send_destination=\"*\"/><allow eavesdrop=\"false\"/>\
             <allow own=\"*\"/></policy></busconfig>",
            Address::unix(&socket),
            folder.display()
        )).expect("a configuration");
        // The bus waits for the name, and never runs the program.
        let file = format!("[D-BUS Service]\nName={service}\nExec=/bin/false\n");
        std::fs::write(folder.join(format!("{service}.service")), file).expect("a service");
        let mut child = Command::new(program)
            .arg("--systemd-activation")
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
        BufReader::new(child.stdout.take().expect("its output"))
            .read_line(&mut line)
            .expect("its address");
        assert!(line.starts_with("unix:path="), "{line}");
        Daemon {
            child,
            folder,
            socket,
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}
