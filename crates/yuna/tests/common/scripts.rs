//! A script that a test writes, then has Yuna run.

use std::path::Path;
use std::process::Command;

/// Writes `text`, its `#!` line included, at `path`, an executable. A shell writes it: written
/// here, the file would be open in any child that another test starts meanwhile, until that child
/// runs its own program, and Linux runs no program that is still open for writing.
pub fn write_script(path: &Path, text: &str) {
    let written = Command::new("sh")
        .args(["-c", r#"printf %s "$1" > "$0" && chmod 755 "$0""#])
        .arg(path)
        .arg(text)
        .status()
        .expect("the shell runs");
    assert!(written.success(), "{}: {written}", path.display());
}
