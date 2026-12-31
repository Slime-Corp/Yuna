//! Reads every cursor of the themes that this machine has, at several sizes, with `yuna-cursor` and with libXcursor, and
//! compares them. It writes nothing.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::BufReader;
use std::process::ExitCode;

fn main() -> ExitCode {
    let path = std::env::var_os("XCURSOR_PATH").unwrap_or_else(|| "/usr/share/icons".into());
    let folders = std::env::split_paths(&path).filter_map(|folder| fs::read_dir(folder).ok());
    let themes = folders.flatten().flatten().map(|theme| theme.path());
    let (mut compared, mut different) = (0, 0);
    for theme in themes.collect::<BTreeSet<_>>() {
        let Ok(cursors) = fs::read_dir(theme.join("cursors")) else {
            continue;
        };
        let (before, mut sizes) = (compared, BTreeSet::new());
        for cursor in cursors.flatten().map(|cursor| cursor.path()) {
            let Ok(file) = File::open(&cursor) else {
                continue;
            };
            let mut file = BufReader::new(file);
            for size in [1, 24, 30, 36, 48, 72, 96, 200] {
                let ours = yuna_cursor::read_pictures(&mut file, size).ok();
                if let Some(picture) = ours.iter().flatten().next() {
                    sizes.insert(picture.width.max(picture.height));
                }
                compared += 1;
                if ours != yuna_cursor_reference::read(&cursor, size) {
                    different += 1;
                    println!("{} at {size}: not the same", cursor.display());
                }
            }
        }
        let count = compared - before;
        println!(
            "{}: {count} readings, pictures of {sizes:?}",
            theme.display()
        );
    }
    println!("{compared} readings, {different} different");
    if compared > 0 && different == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
