//! The socket where clients come: its name, what is there already, and its end.
#![allow(
    clippy::disallowed_methods,
    reason = "the tests' threads are not Yuna's"
)]

use std::io::ErrorKind;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Barrier;
use std::sync::atomic::{AtomicU32, Ordering};

use yuna_wayland::listening::{Listening, NotListening};

/// A folder of the test's own, taken away at its end.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static MADE: AtomicU32 = AtomicU32::new(0);
        let number = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("yuna-listening-{}-{number}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir(&folder).expect("a new folder");
        Self(folder)
    }

    fn files(&self) -> Vec<String> {
        let entries = std::fs::read_dir(&self.0).expect("the folder");
        let names = entries.map(|entry| entry.expect("an entry").file_name());
        let mut files: Vec<_> = names
            .map(|name| name.into_string().expect("UTF-8"))
            .collect();
        files.sort();
        files
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn name(listening: &Listening) -> &str {
    let name = listening.path().file_name().expect("a name");
    name.to_str().expect("UTF-8")
}

#[test]
fn a_client_comes_and_the_socket_goes_with_its_program() {
    let folder = Folder::new();
    let listening = Listening::first_free(&folder.0, 1..33).expect("a free name");
    assert_eq!(name(&listening), "wayland-1");
    assert_eq!(folder.files(), ["wayland-1", "wayland-1.lock"]);
    assert!(listening.accept().expect("no error").is_none());
    let _client = UnixStream::connect(listening.path()).expect("connected");
    assert!(listening.accept().expect("no error").is_some());
    assert!(listening.accept().expect("no error").is_none());
    drop(listening);
    assert_eq!(
        folder.files(),
        ["wayland-1.lock"],
        "a lock that nobody holds"
    );
}

#[test]
fn a_name_taken_is_left_and_free_once_its_holder_ends() {
    let folder = Folder::new();
    let first = Listening::first_free(&folder.0, 1..3).expect("a free name");
    let second = Listening::first_free(&folder.0, 1..3).expect("a free name");
    assert_eq!(name(&second), "wayland-2");
    let third = Listening::first_free(&folder.0, 1..3);
    assert!(matches!(third, Err(NotListening::Taken)), "{third:?}");
    let same = Listening::at(first.path());
    assert!(matches!(same, Err(NotListening::Taken)), "{same:?}");
    assert!(
        UnixStream::connect(first.path()).is_ok(),
        "it still listens"
    );
    drop(first);
    let first = Listening::first_free(&folder.0, 1..3).expect("free again");
    assert_eq!(name(&first), "wayland-1");
}

/// A program that died leaves both files, and no lock.
#[test]
fn the_socket_of_a_program_that_died_is_taken_again() {
    let folder = Folder::new();
    let path = folder.0.join("wayland-1");
    drop(UnixListener::bind(&path).expect("bound"));
    std::fs::write(folder.0.join("wayland-1.lock"), "").expect("written");
    assert!(UnixStream::connect(&path).is_err(), "nobody listens");
    let listening = Listening::at(&path).expect("taken again");
    assert!(UnixStream::connect(listening.path()).is_ok());
}

#[test]
fn what_is_no_socket_is_left_there() {
    let folder = Folder::new();
    let path = folder.0.join("wayland-1");
    std::fs::write(&path, "precious").expect("written");
    let refused = Listening::at(&path);
    assert!(
        matches!(&refused, Err(NotListening::Failed(error)) if error.kind() == ErrorKind::AlreadyExists),
        "{refused:?}"
    );
    let next = Listening::first_free(&folder.0, 1..3).expect("the next name");
    assert_eq!(name(&next), "wayland-2");
    let none_left = Listening::first_free(&folder.0, 1..3);
    assert!(
        matches!(&none_left, Err(NotListening::Failed(error)) if error.kind() == ErrorKind::AlreadyExists),
        "what refused a name is told: {none_left:?}"
    );
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "precious");
}

/// libwayland opens the lock's file, then locks it, and looks no more: here, a Yuna ends between the two.
#[test]
fn the_name_of_a_program_that_looks_once_is_never_taken() {
    let folder = Folder::new();
    let path = folder.0.join("wayland-1");
    let ours = Listening::at(&path).expect("a free name");
    let opened = std::fs::File::open(folder.0.join("wayland-1.lock")).expect("the lock");
    drop(ours);
    opened.try_lock().expect("free");
    let _theirs = UnixListener::bind(&path).expect("bound");
    let refused = Listening::at(&path);
    assert!(matches!(refused, Err(NotListening::Taken)), "{refused:?}");
    assert!(UnixStream::connect(&path).is_ok(), "it still listens");
}

/// Two folders may share a lock by a link: it holds the name in both, and is no other file.
#[test]
fn a_lock_that_is_a_link_is_the_file_it_leads_to() {
    let folder = Folder::new();
    let path = folder.0.join("wayland-1");
    std::os::unix::fs::symlink(folder.0.join("elsewhere"), folder.0.join("wayland-1.lock"))
        .expect("linked");
    let ours = Listening::at(&path).expect("a free name");
    let same = Listening::at(&path);
    assert!(matches!(same, Err(NotListening::Taken)), "{same:?}");
    assert!(UnixStream::connect(ours.path()).is_ok());
}

/// The lock's file was taken away by someone: another program has the name.
#[test]
fn an_end_leaves_the_socket_of_another() {
    let folder = Folder::new();
    let path = folder.0.join("wayland-1");
    let first = Listening::at(&path).expect("a free name");
    std::fs::remove_file(folder.0.join("wayland-1.lock")).expect("removed");
    let second = Listening::at(&path).expect("a name without a lock");
    drop(first);
    assert!(UnixStream::connect(second.path()).is_ok());
}

#[test]
fn a_path_that_no_socket_can_have_is_refused() {
    let folder = Folder::new();
    let long = folder.0.join("x".repeat(108));
    assert!(matches!(Listening::at(&long), Err(NotListening::Failed(_))));
    assert!(folder.files().is_empty(), "no lock is left");
    let nowhere = Path::new("/nowhere/wayland-1");
    assert!(matches!(
        Listening::at(nowhere),
        Err(NotListening::Failed(_))
    ));
}

/// Programs that start and end at once: a name never has two.
#[test]
fn many_at_once_never_share_a_name() {
    const PROGRAMS: usize = 8;
    let folder = Folder::new();
    let holders: Vec<_> = (0..PROGRAMS).map(|_| AtomicU32::new(0)).collect();
    let start = Barrier::new(PROGRAMS);
    std::thread::scope(|scope| {
        for _ in 0..PROGRAMS {
            scope.spawn(|| {
                start.wait();
                for _ in 0..500 {
                    let last = u32::try_from(PROGRAMS).expect("a few");
                    let listening = Listening::first_free(&folder.0, 0..last).expect("one each");
                    let number = name(&listening).strip_prefix("wayland-").expect("a name");
                    let holder = &holders[number.parse::<usize>().expect("a number")];
                    assert_eq!(holder.fetch_add(1, Ordering::SeqCst), 0, "{number}");
                    assert!(UnixStream::connect(listening.path()).is_ok(), "{number}");
                    holder.fetch_sub(1, Ordering::SeqCst);
                }
            });
        }
    });
    let left = folder.files();
    assert!(left.iter().all(|file| file.ends_with(".lock")), "{left:?}");
}
