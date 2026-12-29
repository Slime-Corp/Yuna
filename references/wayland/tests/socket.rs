//! Yuna's listening socket and libwayland's, in one folder: neither takes a name that the other holds.

use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use yuna_wayland::listening::{Listening, NotListening};
use yuna_wayland_reference::libwayland::Libwayland;

/// A folder of the test's own, taken away at its end.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let name = format!("yuna-judged-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir(&folder).expect("a new folder");
        Self(folder)
    }

    /// Whether nobody left a socket.
    fn is_silent(&self) -> bool {
        let mut entries = std::fs::read_dir(&self.0).expect("the folder");
        entries.all(|entry| {
            entry
                .expect("an entry")
                .path()
                .extension()
                .is_some_and(|it| it == "lock")
        })
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn is_heard(path: &Path) -> bool {
    UnixStream::connect(path).is_ok()
}

#[test]
fn a_name_is_held_by_one_of_the_two() {
    let folder = Folder::new("held");
    let first = folder.0.join("wayland-1");

    let mut libwayland = Libwayland::new(1 << 20);
    assert!(libwayland.listen(&first));
    assert!(matches!(Listening::at(&first), Err(NotListening::Taken)));
    let ours = Listening::first_free(&folder.0, 1..3).expect("the second name");
    assert_eq!(ours.path(), folder.0.join("wayland-2"));
    assert!(is_heard(&first) && is_heard(ours.path()));

    let mut other = Libwayland::new(1 << 20);
    assert!(!other.listen(ours.path()), "libwayland takes Yuna's name");
    assert!(is_heard(ours.path()));

    drop(libwayland);
    let again = Listening::at(&first).expect("libwayland gave it back");
    assert!(!other.listen(&first));
    drop(again);
    assert!(other.listen(&first), "Yuna gave it back");
    drop((ours, other));
    assert!(folder.is_silent());
}

/// Each takes again what a program of the other's left as it died: the two files, with nobody behind.
#[test]
fn what_one_left_as_it_died_the_other_takes() {
    let folder = Folder::new("died");
    let (left, other) = (folder.0.join("wayland-1"), folder.0.join("wayland-2"));
    let copy = |from: &Path, to: &Path| {
        // The same socket under another name: its program ends, and takes only its own names away.
        std::fs::hard_link(from, to).expect("linked");
        let lock = |path: &Path| path.with_extension("lock");
        std::fs::write(lock(to), "").expect("written");
        assert!(lock(from).exists(), "both name their lock the same way");
    };

    let mut libwayland = Libwayland::new(1 << 20);
    assert!(libwayland.listen(&other));
    copy(&other, &left);
    drop(libwayland);
    assert!(left.exists() && !is_heard(&left));
    let ours = Listening::at(&left).expect("taken again");
    assert!(is_heard(&left));
    drop(ours);

    let ours = Listening::at(&other).expect("a free name");
    copy(&other, &left);
    drop(ours);
    assert!(left.exists() && !is_heard(&left));
    let mut libwayland = Libwayland::new(1 << 20);
    assert!(libwayland.listen(&left));
    assert!(is_heard(&left));
}
