//! Reading the keymap that a client gives, in a process of its own: `yuna-keymap`, which Yuna
//! starts for each and which ends at once.
//!
//! The process reads it, compiles it, writes it out as libxkbcommon does, and compiles that again.
//! Yuna takes this text alone ([`GivenKeymap::from_reader`]): it opens no file of a client's, and what
//! a keymap costs to read is not taken from the other clients' time. A process that writes no whole
//! text, or that takes too long, has that one keymap refused.

use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;
use std::process::ExitCode;

use rustix::process::{DumpableBehavior, Resource, Rlimit, set_dumpable_behavior, setrlimit};

use crate::given::{GivenKeymap, KeymapRefusal, MAX_GIVEN_KEYMAP, MAX_WRITTEN_KEYMAP};
use crate::xkb::{Context, Keymap};

/// What the process may take. Reading four layouts together takes some 10 ms of processor and
/// 10 MiB; past a bound the kernel ends it.
const PROCESSOR_SECONDS: u64 = 1;
const MEMORY: u64 = 256 << 20;
const OPEN_FILES: u64 = 32;

/// Reads the keymap of `size` bytes in `given`, and writes it out as clients are given it.
///
/// What `yuna-keymap` does with it. The file is read, never mapped: one shorter than its client says,
/// or cut while it is read, is refused.
pub fn read_keymap(given: &File, size: usize) -> Result<String, KeymapRefusal> {
    if size == 0 || size > MAX_GIVEN_KEYMAP {
        return Err(KeymapRefusal::Size);
    }
    let mut bytes = vec![0; size];
    given
        .read_exact_at(&mut bytes, 0)
        .map_err(|_| KeymapRefusal::Unread)?;
    // The text ends at its first NUL, which the protocol's size counts.
    if let Some(end) = bytes.iter().position(|&byte| byte == 0) {
        bytes.truncate(end);
    }
    let text = String::from_utf8(bytes).map_err(|_| KeymapRefusal::Malformed)?;
    if !includes_only_xkbs_files(&text) {
        return Err(KeymapRefusal::Include);
    }
    let context = Context::new().ok_or(KeymapRefusal::Malformed)?.quiet();
    let keymap = Keymap::from_text(&context, text.as_bytes()).ok_or(KeymapRefusal::Malformed)?;
    let written = keymap.text().ok_or(KeymapRefusal::Malformed)?;
    if written.len() > MAX_WRITTEN_KEYMAP {
        return Err(KeymapRefusal::Size);
    }
    GivenKeymap::written(written.clone())?;
    Ok(written)
}

/// What `yuna-keymap` does: reads the keymap on its standard input, of the size its one argument
/// says, and writes it on its standard output, then the mark of its end.
///
/// It exits with [`KeymapRefusal::code`] for a keymap that it refuses.
pub fn run_yuna_keymap() -> ExitCode {
    let size = std::env::args().nth(1).and_then(|size| size.parse().ok());
    let Some(size) = size else {
        eprintln!("yuna-keymap: Yuna starts it, for a client's keymap; it is not run by hand");
        return ExitCode::from(USAGE);
    };
    if let Err(error) = hold() {
        eprintln!("yuna-keymap: its bounds are not set: {error}");
        return ExitCode::from(USAGE);
    }
    let done = descriptor(io::stdin())
        .map_err(|_| KeymapRefusal::Unread)
        .and_then(|given| read_keymap(&given, size))
        .and_then(|text| write(&text).map_err(|_| KeymapRefusal::Unwritten));
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(refusal) => ExitCode::from(refusal.code()),
    }
}

/// The exit status of a process that Yuna did not start.
const USAGE: u8 = 2;

/// Bounds what this process may take, and has the kernel keep no image of it.
fn hold() -> io::Result<()> {
    let written = MAX_WRITTEN_KEYMAP as u64 + 1;
    for (resource, bound) in [
        (Resource::Cpu, PROCESSOR_SECONDS),
        (Resource::As, MEMORY),
        (Resource::Nofile, OPEN_FILES),
        (Resource::Fsize, written),
    ] {
        let bound = Rlimit {
            current: Some(bound),
            maximum: Some(bound),
        };
        setrlimit(resource, bound)?;
    }
    set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
    Ok(())
}

/// A stream's own file, without the library's buffer.
fn descriptor(stream: impl AsFd) -> io::Result<File> {
    stream.as_fd().try_clone_to_owned().map(File::from)
}

fn write(text: &str) -> io::Result<()> {
    let mut out = descriptor(io::stdout())?;
    out.write_all(text.as_bytes())?;
    out.write_all(&[END])
}

/// What follows the text once it is whole: a text holds no NUL.
pub(crate) const END: u8 = 0;

/// The words after which a string names files.
const INCLUDING: [&str; 5] = ["include", "augment", "override", "replace", "alternate"];

/// Whether `text` includes XKB's own files alone, as short keymaps do ("complete", "pc+us"): any
/// other file is not a keymap's to open, nor to wait for.
///
/// It is cut into words as the compiler cuts it (libxkbcommon 1.13, `src/xkbcomp/scanner.c`); what does
/// not end is refused, since an include could hide there.
fn includes_only_xkbs_files(text: &str) -> bool {
    let mut rest = text;
    // Whether the last word says that the string after it names files.
    let mut includes = false;
    while let Some(first) = rest.chars().next() {
        let length = match first {
            '#' => line_of(rest),
            '/' if rest.starts_with("//") => line_of(rest),
            '"' => {
                let Some(end) = rest[1..].find(['"', '\n']) else {
                    return false;
                };
                let string = &rest[1..=end];
                // A quote that is escaped does not end it: no name of a file or of a key has one.
                if rest[1 + end..].starts_with('\n') || string.ends_with('\\') {
                    return false;
                }
                if std::mem::take(&mut includes) && !names_xkbs_files(string) {
                    return false;
                }
                end + 2
            }
            // A key's name, which holds any mark.
            '<' => {
                let name = &rest[1..];
                match name.find(|c: char| c == '>' || !c.is_ascii_graphic()) {
                    Some(end) if name[end..].starts_with('>') => end + 2,
                    _ => return false,
                }
            }
            _ if first.is_ascii_alphabetic() || first == '_' => {
                let ends_it = |c: char| !(c.is_ascii_alphanumeric() || c == '_');
                let length = rest.find(ends_it).unwrap_or(rest.len());
                let word = &rest[..length];
                includes = INCLUDING.iter().any(|it| word.eq_ignore_ascii_case(it));
                length
            }
            // Between two words, as the marks of a text's direction are.
            _ if first.is_whitespace() || !first.is_ascii() => first.len_utf8(),
            _ => {
                includes = false;
                1
            }
        };
        rest = &rest[length..];
    }
    true
}

/// The length of the first line of `text`, a comment.
fn line_of(text: &str) -> usize {
    text.find('\n').unwrap_or(text.len())
}

/// Whether an include names files under XKB's own folders only, by plain names.
fn names_xkbs_files(include: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || " _-+|^():./,".contains(c);
    include.chars().all(is_plain)
        && include
            .split(['+', '|', '^'])
            .all(|part| !part.trim_start().starts_with('/') && !part.contains(".."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keymap_includes_xkbs_files_by_their_names_alone() {
        let own = [
            r#"xkb_types { include "complete" };"#,
            r#"xkb_symbols { include "pc+us+fr(oss):2+inet(evdev)" };"#,
            r#"xkb_symbols { augment "sharp/keyboard" };"#,
            // None of these is an include.
            "// include \"/a\"\nkey <include> { [ a ] };",
            r#"name[1] = "/a"; key </a> { [ slash ] };"#,
        ];
        for text in own {
            assert!(includes_only_xkbs_files(text), "{text}");
        }
        let others = [
            r#"include "/a""#,
            r#"include "us+ /a""#,
            r#"include "../a""#,
            r#"INCLUDE "%H/a""#,
            r#"include // "us"
               "/a""#,
            r#"include "us"#,
            r#"replace "us|../../a""#,
            r#"key <A { include "us" }"#,
        ];
        for text in others {
            assert!(!includes_only_xkbs_files(text), "{text}");
        }
    }
}
