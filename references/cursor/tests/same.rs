//! `yuna-cursor` reads what libXcursor reads, and finds what it finds.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use proptest::prelude::*;
use yuna_cursor::{Theme, read_pictures};

#[path = "../../../crates/yuna-cursor/tests/common/mod.rs"]
mod common;

/// The tests' two folders of themes, made once: libXcursor reads `XCURSOR_PATH` at its first search and never again.
fn folders() -> &'static [PathBuf; 2] {
    static FOLDERS: OnceLock<[PathBuf; 2]> = OnceLock::new();
    FOLDERS.get_or_init(|| {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cursor-themes");
        // Those of the last run.
        let _ = fs::remove_dir_all(&root);
        let folders = [root.join("a"), root.join("b")];
        for folder in &folders {
            fs::create_dir_all(folder).unwrap();
        }
        let path = std::env::join_paths(&folders).unwrap();
        // SAFETY: the standard library locks the environment while Rust reads or writes it, as proptest does in the other
        // test; libXcursor alone reads it otherwise, once, on this thread and after this.
        unsafe { std::env::set_var("XCURSOR_PATH", path) };
        folders
    })
}

/// Whether an entry of the file is a picture for the size 0, where both differ on purpose (`read_pictures`).
fn has_the_size_0(bytes: &[u8]) -> bool {
    let number = |at: usize| Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?));
    let header = number(4).unwrap_or(0) as usize;
    let count = number(12).unwrap_or(0) as usize;
    let mut entries = (0..count).map_while(|entry| {
        let at = header.checked_add(entry * 12)?;
        Some((number(at)?, number(at + 4)?))
    });
    entries.any(|entry| entry == (0xfffd_0002, 0))
}

/// A theme: in each folder, the names of the cursors it has, and its description, if it has one.
type Made = [(BTreeSet<usize>, Option<Description>); 2];

/// The later themes that a description names, how it begins its line, and what it writes between two names.
type Description = (Vec<usize>, &'static str, &'static str);

const NAMES: [&str; 3] = ["x", "y", "z"];

fn themes() -> impl Strategy<Value = Vec<Made>> {
    let cursors = prop::collection::btree_set(0..NAMES.len(), 0..2);
    let begins = [
        "Inherits=",
        "Inherits  =  ",
        "Inheritsnot=x\nInherits=",
        "# Inherits=x\nInherits=;",
    ];
    let between = [",", ";", ", ", " ; ", " ", "\t", ";;"];
    let description = (
        prop::collection::vec(1..5usize, 1..4),
        prop::sample::select(begins.to_vec()),
        prop::sample::select(between.to_vec()),
    );
    let part = (cursors, prop::option::of(description));
    prop::collection::vec([part.clone(), part], 1..7)
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn the_same_file_gives_the_same_pictures(
        entries in prop::collection::vec(common::entry(), 0..6),
        faults in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 0..3),
        kept in prop::option::weighted(0.2, any::<prop::sample::Index>()),
        size in 0..64u32,
    ) {
        let mut bytes = common::file(&entries);
        for (at, byte) in faults {
            let at = at.index(bytes.len());
            bytes[at] = byte;
        }
        if let Some(kept) = kept {
            bytes.truncate(kept.index(bytes.len()));
        }
        prop_assume!(!has_the_size_0(&bytes));
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("a-cursor");
        fs::write(&path, &bytes).unwrap();
        let ours = read_pictures(&mut File::open(&path).unwrap(), size);
        prop_assert_eq!(ours.ok(), yuna_cursor_reference::read(&path, size));
    }

    #[test]
    fn the_same_folders_give_the_same_cursor(themes in themes()) {
        static CASE: AtomicU32 = AtomicU32::new(0);
        let case = CASE.fetch_add(1, Ordering::Relaxed);
        let folders = folders();
        // The last is `default`, where every search ends.
        let name = |theme: usize| match theme + 1 == themes.len() {
            true => "default".to_owned(),
            false => format!("{case}-{theme}"),
        };
        // What a case that failed left: every case has its own.
        for folder in folders {
            let _ = fs::remove_dir_all(folder.join("default"));
        }
        for (at, theme) in themes.iter().enumerate() {
            for (part, (folder, (cursors, inherited))) in folders.iter().zip(theme).enumerate() {
                let folder = folder.join(name(at));
                fs::create_dir_all(folder.join("cursors")).unwrap();
                for &cursor in cursors {
                    let mark = (at * 2 + part) as u8;
                    let file = common::file(&[common::Entry::picture(24, common::picture(mark))]);
                    fs::write(folder.join("cursors").join(NAMES[cursor]), file).unwrap();
                }
                if let Some((inherited, begins, between)) = inherited {
                    // Later themes alone: libXcursor ends its whole search at some of the loops.
                    let inherited: Vec<_> = inherited.iter().map(|by| name(at + by)).collect();
                    let description = format!("[Icon Theme]\n{begins}{}\nInherits=x\n", inherited.join(between));
                    fs::write(folder.join("index.theme"), description).unwrap();
                }
            }
        }
        let ours = Theme::new(name(0), 24, folders.to_vec());
        for cursor in NAMES {
            let pictures = ours.cursor(cursor, 24).pictures;
            let theirs = yuna_cursor_reference::find(&name(0), cursor, 24);
            prop_assert_eq!(pictures, theirs.unwrap_or_default(), "{}", cursor);
        }
        for (folder, at) in folders.iter().flat_map(|it| (0..themes.len()).map(move |at| (it, at))) {
            fs::remove_dir_all(folder.join(name(at))).unwrap();
        }
    }
}
