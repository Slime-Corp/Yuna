//! The configuration file as a user has it: `yuna --headless --config` started on a file, on a damaged one
//! and on none, what it does with it and what it tells of it; and `yuna --check-config`
//! ([the rules](../../../docs/rules/configuration.md)). What the file's words mean is `yuna-config`'s,
//! tested there.

#![allow(
    clippy::disallowed_methods,
    reason = "a test's threads are not Yuna's tasks (ADR-0152)"
)]

#[path = "common/first_configure.rs"]
mod first_configure;
#[path = "common/folders.rs"]
mod folders;
#[path = "common/renderer.rs"]
mod renderer;
#[path = "common/socket_contract.rs"]
#[allow(dead_code, reason = "shared with the socket's tests")]
mod socket_contract;
#[path = "common/yuna_run.rs"]
#[allow(dead_code, reason = "shared with the applications' runs")]
mod yuna_run;

use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

use first_configure::first_configure_at;
use folders::fresh_folder;
use renderer::draw_on_the_processor;
use serde_json::Value;
use yuna_run::{end_run, log_tail, stop_on_sigterm};

/// A folder that stands for a user's home, the runtime folder beside it.
struct Home {
    folder: PathBuf,
}

impl Home {
    fn new(name: &str) -> Home {
        let folder = fresh_folder(name);
        fs::create_dir_all(folder.join("home/.config/yuna")).expect("a home");
        Home { folder }
    }

    /// The user's own configuration.
    fn file(&self) -> PathBuf {
        self.folder.join("home/.config/yuna/config.kdl")
    }

    fn write(&self, text: &str) {
        fs::write(self.file(), text).expect("the configuration is written");
    }

    /// The program, for this home alone.
    fn yuna(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_yuna"));
        command
            .args(arguments)
            .env("HOME", self.folder.join("home"))
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_STATE_HOME")
            .env("XDG_RUNTIME_DIR", &self.folder)
            .env("YUNA_LOG", "info");
        command
    }

    fn check(&self, arguments: &[&str]) -> Output {
        self.yuna(arguments).output().expect("the yuna binary runs")
    }

    /// Yuna started, once it said where its sockets are.
    fn start(&self, arguments: &[&str]) -> Running<'_> {
        let log = self.folder.join("yuna.log");
        let mut command = self.yuna(&["--headless"]);
        command
            .args(arguments)
            .stdout(Stdio::piped())
            .stderr(File::create(&log).expect("a log"));
        draw_on_the_processor(&mut command);
        let mut child = command.spawn().expect("the yuna binary runs");
        let printed = BufReader::new(child.stdout.take().expect("its standard output"));
        let mut running = Running {
            home: self,
            child,
            log,
            display: PathBuf::new(),
            socket: String::new(),
        };
        for line in printed.lines().map_while(Result::ok) {
            if let Some(display) = line.strip_prefix("WAYLAND_DISPLAY=") {
                running.display = self.folder.join(display);
            } else if let Some(socket) = line.strip_prefix("YUNA_SOCKET=") {
                running.socket = socket.to_owned();
                return running;
            }
        }
        panic!("no socket: {}", log_tail(&running.log));
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }
}

struct Running<'h> {
    home: &'h Home,
    child: Child,
    log: PathBuf,
    /// Its Wayland socket.
    display: PathBuf,
    /// Its IPC socket.
    socket: String,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        end_run(&mut self.child, Path::new("/nonexistent"), false);
    }
}

impl Running<'_> {
    /// What `yuna msg` prints for `arguments`.
    fn msg(&self, arguments: &[&str]) -> String {
        let output = self
            .home
            .yuna(&["msg"])
            .args(arguments)
            .env("YUNA_SOCKET", &self.socket)
            .output()
            .expect("yuna msg runs");
        assert!(output.status.success(), "{arguments:?}: {output:?}");
        String::from_utf8(output.stdout).expect("UTF-8")
    }

    fn asked(&self, kind: &str) -> Value {
        let reply = self.msg(&["--json", kind]);
        serde_json::from_str(&reply).expect("a reply is JSON")
    }

    /// The `configuration` read's answer, in the contract's shape.
    fn configuration(&self) -> Value {
        let reply = self.asked("configuration");
        socket_contract::assert_reply_held("configuration", &reply);
        reply["ok"]["configuration"].clone()
    }

    /// The workspaces' names, and whether each is shown, output by output.
    fn workspaces(&self) -> Vec<(String, bool)> {
        let reply = self.asked("workspaces");
        let outputs = reply["ok"]["outputs"].as_array().expect("outputs").clone();
        outputs
            .iter()
            .flat_map(|output| output["workspaces"].as_array().expect("workspaces").clone())
            .map(|workspace| {
                (
                    workspace["name"].as_str().unwrap_or("-").to_owned(),
                    workspace["shown"] == true,
                )
            })
            .collect()
    }

    fn stop(mut self) {
        stop_on_sigterm(&mut self.child, &self.log).unwrap_or_else(|why| panic!("{why}"));
    }
}

/// The user's file is applied as Yuna starts: its workspaces are there, each on its output, the first of each
/// shown, and a window has the gaps that it asks. An error in it stops nothing: the log and `yuna msg` tell it.
#[test]
fn a_file_is_applied_and_its_errors_are_told() {
    let home = Home::new("cfg-applied");
    home.write(
        "layout { gaps 10; preset-column-widths { proportion 1; }; gasp 6; }\n\
         workspace \"1\"\n\
         workspace \"2\" { open-on-output \"HEADLESS-2\"; }\n\
         workspace \"3\"\n\
         workspace \"4\" { open-on-output \"HEADLESS-2\"; }\n",
    );
    let output = "1280x720@60,1";
    let yuna = home.start(&["--config", "--output", output, "--output", output]);
    let expected = [("1", true), ("3", false), ("2", true), ("4", false)];
    let expected: Vec<_> = expected
        .into_iter()
        .map(|(name, shown)| (name.to_owned(), shown))
        .collect();
    assert_eq!(yuna.workspaces(), expected);
    // A window alone fills the output, less the file's gaps.
    assert_eq!(first_configure_at(&yuna.display), (1260, 700));

    let configuration = yuna.configuration();
    assert_eq!(configuration["source"], "file");
    let file = home.file().display().to_string();
    assert_eq!(configuration["file"], file.as_str());
    let [message] = &configuration["messages"].as_array().expect("messages")[..] else {
        panic!("{configuration}");
    };
    assert_eq!(message["severity"], "error");
    assert_eq!(
        (&message["line"], &message["column"]),
        (&1.into(), &59.into())
    );
    assert_eq!(message["fix"], "write `gaps`");

    let text = yuna.msg(&["configuration"]);
    assert!(
        text.starts_with(&format!("{file} is read\n{file}:1:59: error: ")),
        "{text}"
    );
    let log = fs::read_to_string(&yuna.log).expect("its log");
    let told = log
        .lines()
        .find(|line| line.contains("gasp"))
        .expect("the error is logged");
    assert!(
        told.contains("ERROR") && told.contains("write `gaps`"),
        "{told}"
    );
    yuna.stop();
}

/// A file damaged after a good start: Yuna starts on the last one that could be read, and says so. Without
/// one, on its own defaults.
#[test]
fn a_damaged_file_starts_the_last_one_that_could_be_read() {
    let home = Home::new("cfg-damaged");
    home.write("workspace \"mine\" {");
    let yuna = home.start(&["--config"]);
    assert_eq!(yuna.configuration()["source"], "defaults");
    yuna.stop();

    home.write("workspace \"mine\"\n");
    home.start(&["--config"]).stop();

    home.write("");
    let yuna = home.start(&["--config"]);
    let configuration = yuna.configuration();
    assert_eq!(configuration["source"], "last_read");
    assert_eq!(configuration["messages"][0]["severity"], "error");
    assert_eq!(yuna.workspaces()[0].0, "mine");
    yuna.stop();
    assert_eq!(
        fs::read_to_string(home.file()).expect("the file"),
        "",
        "Yuna never writes the user's file"
    );
}

/// Without `--config`, a headless Yuna reads no file, wherever one is: a test's run never depends on its
/// user's.
#[test]
fn no_file_is_read_unasked() {
    let home = Home::new("cfg-unasked");
    home.write("workspace \"mine\"\n");
    let yuna = home.start(&[]);
    let configuration = yuna.configuration();
    assert_eq!(configuration["source"], "none");
    assert_eq!(configuration["file"], Value::Null);
    assert!(yuna.workspaces().iter().all(|(name, _)| name != "mine"));
    assert!(!home.folder.join("home/.local").exists());
    yuna.stop();
}

/// `--check-config` says what is wrong without starting, and fails for an error alone.
#[test]
fn a_file_is_checked_without_starting() {
    let home = Home::new("cfg-checked");
    let run = |arguments: &[&str]| {
        let output = home.check(arguments);
        let text = String::from_utf8(output.stdout).expect("UTF-8");
        (output.status.code(), text)
    };
    let file = home.file().display().to_string();

    let (status, text) = run(&["--check-config"]);
    assert_eq!(status, Some(1), "no file: {text}");
    assert!(text.contains("there is no such file"), "{text}");

    home.write("layout { gaps 6; }\n");
    let nothing = format!("{file}: 0 errors, 0 warnings\n");
    assert_eq!(run(&["--check-config"]), (Some(0), nothing));

    home.write("binds { Mod+L { lock; } }\n");
    let (status, text) = run(&["--check-config"]);
    assert_eq!(status, Some(0), "warnings alone: {text}");
    assert!(
        text.contains(": warning: ") && text.ends_with("0 errors, 2 warnings\n"),
        "{text}"
    );

    let example = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/example.kdl");
    let (status, text) = run(&[&format!("--check-config={example}")]);
    assert_eq!(status, Some(0), "{text}");
    assert!(text.contains(": 0 errors, "), "{text}");

    home.write("layout { gaps -6; }\n");
    let (status, text) = run(&["--check-config"]);
    assert_eq!(status, Some(1), "{text}");
    assert!(text.starts_with(&format!("{file}:1:15: error: ")), "{text}");
    assert!(text.contains("\n  fix: "), "{text}");
    assert!(
        !home.folder.join("home/.local").exists(),
        "a check keeps no copy"
    );
}
