//! What the manager shares with Yuna's side of it: its time, what Yuna owes it and what it posts, and what wakes
//! Yuna's loop for it.
//!
//! The manager is a future that Yuna's loop moves (`lib.rs`), on the loop's own thread: the two never run at
//! once, so that nothing here is locked, and neither keeps a borrow while the other runs. It gives the loop its
//! turn back in two ways: to go on at once, once the loop did what else is due ([`Shared::pause`]), or once
//! something woke the loop for it ([`Shared::sleep`]). Whatever wakes it, it looks again at all it waits for:
//! no wake says what it is for, and one too many costs a look.
//!
//! **Its time** is that of the turn it was given: Yuna's clock, real or manual, as it was read then. A command of
//! Yuna's that it takes later than it was sent, X11 having kept it waiting, is carried out at the time it was sent at,
//! so that a time limit runs from the same moment either way.

use std::cell::{Cell, RefCell};
use std::future::poll_fn;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::task::Poll;
use std::time::Duration;

use rustix::event::Timespec;
use rustix::event::epoll::{self, CreateFlags, EventData, EventFlags};
use rustix::io::Errno;

use super::messages::ManagerEvent;
use super::owed::Owed;

/// See the module's documentation.
#[derive(Debug)]
pub(crate) struct Shared {
    /// Yuna's time at this turn.
    turn: Cell<Duration>,
    /// The time that the commands it carries out now were sent at.
    behind: Cell<Option<Duration>>,
    /// What Yuna owes it.
    pub(super) owed: RefCell<Owed>,
    /// What it posted in this turn.
    events: RefCell<Vec<ManagerEvent>>,
    /// Its earliest time limit, as it last slept.
    pub(super) limit: Cell<Option<Duration>>,
    /// Whether it gave its turn back to go on at once.
    pub(super) goes_on: Cell<bool>,
    pub(super) wakes: Wakes,
}

impl Shared {
    pub(super) fn new(owed: Owed, now: Duration, wakes: Wakes) -> Shared {
        Shared {
            turn: Cell::new(now),
            behind: Cell::new(None),
            owed: RefCell::new(owed),
            events: RefCell::default(),
            limit: Cell::new(None),
            goes_on: Cell::new(false),
            wakes,
        }
    }

    /// Its time, on `CLOCK_MONOTONIC`'s scale.
    pub(crate) fn now(&self) -> Duration {
        self.behind.get().unwrap_or(self.turn.get())
    }

    /// Makes its time the one that the commands it carries out were sent at, or, with none, its turn's again.
    pub(super) fn carry_out_at(&self, sent: Option<Duration>) {
        self.behind.set(sent);
    }

    /// Gives it a turn at `now`; never back.
    pub(super) fn turn_at(&self, now: Duration) {
        self.turn.set(self.turn.get().max(now));
        self.goes_on.set(false);
    }

    /// Posts `event`, which Yuna takes at the turn's end.
    pub(crate) fn post(&self, event: ManagerEvent) {
        self.events.borrow_mut().push(event);
    }

    pub(super) fn take_events(&self) -> Vec<ManagerEvent> {
        self.events.take()
    }

    /// Gives the turn back, to go on at the next: what takes long is cut so, and Yuna's loop ends it when a
    /// frame is due.
    pub(super) async fn pause(&self) {
        self.goes_on.set(true);
        self.sleep().await;
    }

    /// Gives the turn back until something wakes Yuna's loop for the manager: what [`Wakes`] watches, a command
    /// of Yuna's, or its time limit.
    pub(super) async fn sleep(&self) {
        let mut slept = false;
        poll_fn(|_| {
            if std::mem::replace(&mut slept, true) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
    }
}

/// What wakes Yuna's loop for the manager: its connection, always, and the pipes that its transfers wait on, each
/// once for each sleep, so that one ready while the manager waits for X11 does not wake the loop again and again.
/// One descriptor, an epoll's, stands for them all in Yuna's loop.
#[derive(Debug)]
pub(crate) struct Wakes {
    epoll: OwnedFd,
    /// Whether the connection has bytes to write that its socket did not take.
    to_write: Cell<bool>,
}

impl Wakes {
    /// Watches `connection` for what comes.
    pub(super) fn on(connection: &UnixStream) -> io::Result<Wakes> {
        let epoll = epoll::create(CreateFlags::CLOEXEC)?;
        epoll::add(&epoll, connection, EventData::new_u64(0), EventFlags::IN)?;
        Ok(Wakes {
            epoll,
            to_write: Cell::new(false),
        })
    }

    /// Watches `connection`, the same, for room too while there are bytes `to_write`.
    pub(super) fn when_writable(&self, connection: &UnixStream, to_write: bool) -> io::Result<()> {
        if self.to_write.replace(to_write) == to_write {
            return Ok(());
        }
        let wanted = if to_write {
            EventFlags::IN | EventFlags::OUT
        } else {
            EventFlags::IN
        };
        Ok(epoll::modify(
            &self.epoll,
            connection,
            EventData::new_u64(0),
            wanted,
        )?)
    }

    /// Watches `pipe` until it is `ready`, once. A pipe that closes leaves by itself; one that its client still
    /// holds stays until the client closes it too, and wakes the loop once at most.
    pub(super) fn once(&self, pipe: BorrowedFd<'_>, ready: EventFlags) -> io::Result<()> {
        let wanted = ready | EventFlags::ONESHOT;
        match epoll::modify(&self.epoll, pipe, EventData::new_u64(0), wanted) {
            Err(Errno::NOENT) => epoll::add(&self.epoll, pipe, EventData::new_u64(0), wanted)?,
            watched => watched?,
        }
        Ok(())
    }

    /// Takes the wakes that came: a pipe's wakes no more until it is watched again. Those left past the most taken
    /// wake the loop again at once.
    pub(super) fn take(&self) -> io::Result<()> {
        const MOST: usize = 32;
        const NO_WAIT: Timespec = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let mut woken = [const { MaybeUninit::uninit() }; MOST];
        match epoll::wait(&self.epoll, &mut woken[..], Some(&NO_WAIT)) {
            Ok(_) | Err(Errno::INTR) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

impl AsFd for Wakes {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.epoll.as_fd()
    }
}
