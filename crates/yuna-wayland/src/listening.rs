//! The socket where clients come.
//!
//! Its name is held by a lock on a file beside it, `wayland-1.lock` for `wayland-1`, as libwayland does: neither takes a
//! name that the other holds. A lock ends with its program, however that ends: the socket of one that died is taken
//! again.
//!
//! It watches nothing, starts no thread, and reads no variable of the environment.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::ops::Range;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixListener;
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

/// A socket that listens. Dropped, it takes its files away.
#[derive(Debug)]
pub struct Listening {
    listener: UnixListener,
    // Dropped in this order: the name is free once the socket's file is gone.
    file: SocketFile,
    _lock: Lock,
}

impl Listening {
    /// Listens at `path`. The socket of a program that died is replaced; another kind of file there is left, and the
    /// name refused.
    pub fn at(path: &Path) -> Result<Self, NotListening> {
        let lock = Lock::take(path)?;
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
        let listener = UnixListener::bind(path)?;
        let file = SocketFile(path.to_owned());
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            file,
            _lock: lock,
        })
    }

    /// Listens at the first free name of `folder` among `wayland-1`, `wayland-2` and the others whose number is in
    /// `numbers`.
    pub fn first_free(folder: &Path, numbers: Range<u32>) -> Result<Self, NotListening> {
        for number in numbers {
            match Self::at(&folder.join(format!("wayland-{number}"))) {
                Err(NotListening::Taken) => {}
                listening => return listening,
            }
        }
        Err(NotListening::Taken)
    }

    /// Where it listens. A client is given its name, `WAYLAND_DISPLAY`.
    pub fn path(&self) -> &Path {
        &self.file.0
    }

    /// The next client's socket, if one waits. Never waits itself.
    ///
    /// # Errors
    ///
    /// The system's, such as no descriptor left: the client waits still, and so the socket stays readable.
    pub fn accept(&self) -> io::Result<Option<OwnedFd>> {
        match self.listener.accept() {
            Ok((client, _)) => Ok(Some(client.into())),
            Err(error) => match error.kind() {
                // The second is a client that left before its turn.
                io::ErrorKind::WouldBlock | io::ErrorKind::ConnectionAborted => Ok(None),
                _ => Err(error),
            },
        }
    }
}

/// To watch: readable when a client waits.
impl AsFd for Listening {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.listener.as_fd()
    }
}

/// The socket's file, taken away when dropped.
#[derive(Debug)]
struct SocketFile(PathBuf);

impl Drop for SocketFile {
    fn drop(&mut self) {
        // One that someone took away already is no matter.
        let _ = fs::remove_file(&self.0);
    }
}

/// The lock of a name, whose file is taken away when dropped.
#[derive(Debug)]
struct Lock {
    path: PathBuf,
    /// Locked until it is closed, after the file is taken away.
    _file: File,
}

impl Lock {
    fn take(socket: &Path) -> Result<Self, NotListening> {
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
            // Its last holder took the file away between the two calls, perhaps: a lock on it then holds no name.
            let held = file.metadata()?;
            match fs::symlink_metadata(&path) {
                Ok(there) if (there.dev(), there.ino()) == (held.dev(), held.ino()) => {
                    return Ok(Self { path, _file: file });
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
