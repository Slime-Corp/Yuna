//! The socket where clients come.
//!
//! Its name is held by a lock on a file beside it, `wayland-1.lock` for `wayland-1`, as libwayland does: neither takes a
//! name that the other holds. A lock ends with its program, however that ends: the socket of one that died is taken
//! again.
//!
//! It watches nothing, starts no thread, and reads no variable of the environment.

use std::ffi::OsString;
use std::fs::{self, File, Metadata, OpenOptions, TryLockError};
use std::io;
use std::ops::Range;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::os::unix::net::{SocketAddr, UnixListener};
use std::path::{Path, PathBuf};

/// Why there is no socket under a name.
#[derive(Debug)]
pub enum NotListening {
    /// Another program listens there. For a range of names, one does at each.
    Taken,
    /// The system refused.
    Failed(io::Error),
}

impl std::fmt::Display for NotListening {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Taken => to.write_str("another program listens there"),
            Self::Failed(error) => error.fmt(to),
        }
    }
}

impl std::error::Error for NotListening {}

impl From<io::Error> for NotListening {
    fn from(error: io::Error) -> Self {
        Self::Failed(error)
    }
}

/// A socket that listens. Dropped, it takes its file away, and leaves the lock's, empty, which holds nothing then.
#[derive(Debug)]
pub struct Listening {
    listener: UnixListener,
    // Dropped in this order: the name is free once the socket's file is gone.
    file: SocketFile,
    _lock: File,
}

impl Listening {
    /// Listens at `path`. The socket of a program that died is replaced; another kind of file there is left, and the
    /// name refused.
    pub fn at(path: &Path) -> Result<Self, NotListening> {
        // First, so that a path that no socket may have leaves nothing behind.
        let address = SocketAddr::from_pathname(path)?;
        let lock = lock(path)?;
        match fs::symlink_metadata(path) {
            Ok(known) if known.file_type().is_socket() => fs::remove_file(path)?,
            Ok(_) => {
                let message = format!("{} is there, and is no socket", path.display());
                let error = io::Error::new(io::ErrorKind::AlreadyExists, message);
                return Err(NotListening::Failed(error));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let listener = UnixListener::bind_addr(&address)?;
        let file = SocketFile {
            path: path.to_owned(),
            identity: identity(&fs::symlink_metadata(path)?),
        };
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            file,
            _lock: lock,
        })
    }

    /// Listens at the first free name of `folder` among `wayland-1`, `wayland-2` and the others whose number is in
    /// `numbers`. A name that the system refuses is passed over: the first refusal is told if no name is left.
    pub fn first_free(folder: &Path, numbers: Range<u32>) -> Result<Self, NotListening> {
        let mut refused = None;
        for number in numbers {
            match Self::at(&folder.join(format!("wayland-{number}"))) {
                Ok(listening) => return Ok(listening),
                Err(NotListening::Taken) => {}
                Err(failed) => {
                    refused.get_or_insert(failed);
                }
            }
        }
        Err(refused.unwrap_or(NotListening::Taken))
    }

    /// Where it listens. A client is given its name, `WAYLAND_DISPLAY`.
    pub fn path(&self) -> &Path {
        &self.file.path
    }

    /// The next client's socket, if one waits. Never waits itself.
    ///
    /// # Errors
    ///
    /// The system's, such as no descriptor left: the client waits still, and so the socket stays readable.
    pub fn accept(&self) -> io::Result<Option<OwnedFd>> {
        match self.listener.accept() {
            Ok((client, _)) => Ok(Some(client.into())),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// To watch: readable when a client waits.
impl AsFd for Listening {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.listener.as_fd()
    }
}

/// What tells a file from another that takes its name.
fn identity(file: &Metadata) -> (u64, u64) {
    (file.dev(), file.ino())
}

/// The socket's file, taken away when dropped.
#[derive(Debug)]
struct SocketFile {
    path: PathBuf,
    identity: (u64, u64),
}

impl Drop for SocketFile {
    fn drop(&mut self) {
        // Someone who took the lock's file away let another program take the name: its socket stays.
        if fs::symlink_metadata(&self.path).is_ok_and(|there| identity(&there) == self.identity) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Locks the name of a socket, until the file is closed.
///
/// The lock's file is never taken away: libwayland opens it, then locks it, and never looks whether it is still there.
/// Between the two, it would lock a file without a name, and the next program would take the same one.
fn lock(socket: &Path) -> Result<File, NotListening> {
    let mut path = OsString::from(socket);
    path.push(".lock");
    let path = PathBuf::from(path);
    loop {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o660)
            .open(&path)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(NotListening::Taken),
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
        // libwayland takes the file away as it ends, perhaps between the two calls.
        let held = file.metadata()?;
        // Through a link, as it was opened.
        match fs::metadata(&path) {
            Ok(there) if identity(&there) == identity(&held) => return Ok(file),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
}
