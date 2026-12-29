//! The protocols that Yuna has the code of, and the files that hold it.

use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::model::Protocol;
use crate::write::{write, write_test};

/// A protocol whose code is in the repository.
#[derive(Debug)]
pub struct Official {
    /// The variable of the environment that names the folder of its description, which the development shell sets.
    pub folder: &'static str,
    /// Its description there.
    pub description: &'static str,
    /// The file of its code, from the repository's root.
    pub code: &'static str,
}

/// The protocols that Yuna has the code of. One names the interfaces of itself and of the others.
pub const OFFICIAL: [Official; 2] = [
    Official {
        folder: "YUNA_WAYLAND_XML",
        description: "wayland.xml",
        code: "crates/yuna-wayland/src/protocol/wayland.rs",
    },
    Official {
        folder: "YUNA_WAYLAND_PROTOCOLS",
        description: "stable/xdg-shell/xdg-shell.xml",
        code: "crates/yuna-wayland/src/protocol/xdg_shell.rs",
    },
];

/// The file that the tests share, from the repository's root.
const TEST: &str = "crates/yuna-wayland/tests/wire/typed.rs";

/// Every file of the repository that this crate writes: its path from the repository's root, and what it holds.
///
/// # Errors
///
/// In words, what kept a file from being read, understood or laid out.
pub fn generate() -> Result<Vec<(&'static str, String)>, String> {
    let mut protocols = Vec::new();
    for official in &OFFICIAL {
        let folder = std::env::var(official.folder)
            .map_err(|_| format!("{} is not set: `nix develop` sets it", official.folder))?;
        let path = Path::new(&folder).join(official.description);
        let place = path.display();
        let text = std::fs::read_to_string(&path).map_err(|error| format!("{place}: {error}"))?;
        protocols.push(Protocol::read(&text).map_err(|error| format!("{place}: {error}"))?);
    }
    let protocols: Vec<_> = protocols.iter().collect();
    let mut files = Vec::new();
    for (official, protocol) in OFFICIAL.iter().zip(&protocols) {
        let code = write(protocol, &protocols).map_err(|error| error.to_string())?;
        files.push((official.code, format(&code)?));
    }
    files.push((TEST, format(&write_test(&protocols))?));
    Ok(files)
}

/// Code laid out by `rustfmt`, as `cargo fmt` lays the repository's.
///
/// # Errors
///
/// In words, why `rustfmt` did not.
pub fn format(code: &str) -> Result<String, String> {
    let failed = |error: std::io::Error| format!("rustfmt: {error}");
    let mut rustfmt = Command::new("rustfmt")
        .args(["--edition", "2024", "--emit", "stdout"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    // It reads everything before it writes anything.
    let mut input = rustfmt.stdin.take().expect("asked for above");
    let written = input.write_all(code.as_bytes());
    drop(input);
    let output = rustfmt.wait_with_output().map_err(failed)?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        return Err(format!("rustfmt refused the code: {said}"));
    }
    written.map_err(failed)?;
    String::from_utf8(output.stdout).map_err(|error| format!("rustfmt: {error}"))
}
