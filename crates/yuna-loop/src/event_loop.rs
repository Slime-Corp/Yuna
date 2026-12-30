//! The loop: its table of sources, and its rounds.

use std::cell::RefCell;
use std::fmt;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::rc::Rc;
use std::time::Duration;

use rustix::buffer::spare_capacity;
use rustix::event::Timespec;
use rustix::event::epoll::{self, CreateFlags, EventData, EventFlags};
use rustix::io::Errno;
use rustix::time::{
    ClockId, Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, clock_gettime,
    timerfd_create, timerfd_settime,
};
use yuna_clock::{Clock, ClockMode};

use crate::messages::{Messages, Received, Wakes};
use crate::sources::{After, OnMessage, OnWake, Outcome, Ready, Rearm, Source, Timer, Watched};

/// What the loop drives: the data that every callback is given.
pub trait Woken: 'static {
    /// What a source is called.
    type Name: Copy + 'static;

    /// The source `name` woke the loop: told once a round for each, before its callback.
    fn woken_by(&mut self, name: Self::Name);
}

/// The most descriptors that one round serves. The kernel gives those left first in the next.
const MOST_READY: usize = 1024;

/// What epoll gives back for the timerfd, which is no source: no [`SourceKey`] has it, since a table never
/// holds that many.
const TIMER_FD: u64 = u64::MAX;

/// Names a source in its loop, for as long as it is there. One that left names nothing any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SourceKey {
    slot: u32,
    /// How many sources had this slot before.
    generation: u32,
}

impl SourceKey {
    fn to_u64(self) -> u64 {
        u64::from(self.generation) << 32 | u64::from(self.slot)
    }

    fn from_u64(data: u64) -> SourceKey {
        SourceKey {
            slot: data as u32,
            generation: (data >> 32) as u32,
        }
    }
}

/// The event loop of one thread. See the crate's documentation.
pub struct EventLoop<D: Woken> {
    sources: Rc<Sources<D>>,
    timer: OwnedFd,
    /// The time that `timer` is set to, none while it is not.
    timer_set: Option<Duration>,
    /// The sources ready in a round, then its timers due: kept for their memory.
    ready: Vec<epoll::Event>,
    due: Vec<SourceKey>,
}

/// Inserts sources in a loop, and changes those there, from its callbacks too. Its clones reach the same loop.
/// Once the loop is dropped, it takes no source any more, and finds none.
pub struct LoopHandle<D: Woken> {
    sources: Rc<Sources<D>>,
}

/// The sources, which the loop shares with its handles. No borrow is held while a callback runs, nor
/// while what a source holds is dropped: both may come back here.
struct Sources<D: Woken> {
    epoll: OwnedFd,
    table: RefCell<Table<D>>,
}

struct Table<D: Woken> {
    slots: Vec<Slot<D>>,
    free: Vec<u32>,
    /// Every timer armed, on real time.
    timers: Clock<SourceKey>,
    /// Whether the loop was dropped: its handles may outlive it.
    closed: bool,
}

struct Slot<D: Woken> {
    generation: u32,
    entry: Option<Entry<D>>,
}

struct Entry<D: Woken> {
    name: D::Name,
    waits_for: WaitsFor,
    /// Whether it may wake the loop, as was last asked.
    enabled: bool,
    /// Whether epoll watches its descriptor, or the clock holds its time.
    armed: bool,
    /// None while it runs.
    source: Option<Box<dyn Source<D>>>,
}

#[derive(Clone, Copy)]
enum WaitsFor {
    File(Ready),
    /// The time it is due at.
    Time(Duration),
}

impl<D: Woken> EventLoop<D> {
    /// A loop without any source. Fails out of descriptors.
    pub fn new() -> io::Result<EventLoop<D>> {
        let epoll = epoll::create(CreateFlags::CLOEXEC)?;
        let timer = timerfd_create(
            TimerfdClockId::Monotonic,
            TimerfdFlags::CLOEXEC | TimerfdFlags::NONBLOCK,
        )?;
        epoll::add(&epoll, &timer, EventData::new_u64(TIMER_FD), EventFlags::IN)?;
        let table = Table {
            slots: Vec::new(),
            free: Vec::new(),
            timers: Clock::new(ClockMode::Real, monotonic_now),
            closed: false,
        };
        Ok(EventLoop {
            sources: Rc::new(Sources {
                epoll,
                table: RefCell::new(table),
            }),
            timer,
            timer_set: None,
            ready: Vec::with_capacity(MOST_READY),
            due: Vec::new(),
        })
    }

    /// Reaches the loop from anywhere on its thread.
    pub fn handle(&self) -> LoopHandle<D> {
        LoopHandle {
            sources: self.sources.clone(),
        }
    }

    /// Runs one round: waits for a source, for `timeout` at most (`None`: as long as it takes), then runs those
    /// that are ready.
    ///
    /// `deadline` is the next time that `data` waits for by itself, on the monotonic clock, and what it is for:
    /// the round ends then, `data` told its name, and it is `data`'s to act on. It is the same time as the
    /// loop's timers', which `data`'s own clock holds rather than the loop ([`Clock::next_due`]).
    ///
    /// Fails with the kernel's error if the wait does, nothing having run, or with the first of the sources', once
    /// every one that was ready has run. A callback that panics leaves the loop
    /// unfit for another round.
    pub fn round(
        &mut self,
        data: &mut D,
        timeout: Option<Duration>,
        deadline: Option<(Duration, D::Name)>,
    ) -> io::Result<()> {
        let next_timer = self.sources.table.borrow().timers.next_deadline();
        let next = [next_timer, deadline.map(|(at, _)| at)]
            .into_iter()
            .flatten()
            .min();
        self.wait(timeout, next)?;
        // Before anything runs: a timer that a callback arms waits for the next round, already due or not.
        let now = next.map(|_| monotonic_now());
        if let Some(now) = now {
            let timers = &mut self.sources.table.borrow_mut().timers;
            while let Some((_, key)) = timers.take_due(now) {
                self.due.push(key);
            }
        }
        let mut result = Ok(());
        for event in self.ready.drain(..) {
            let key = event.data.u64();
            if key != TIMER_FD {
                result = result.and(self.sources.run(SourceKey::from_u64(key), data));
            }
        }
        for key in self.due.drain(..) {
            result = result.and(self.sources.run(key, data));
        }
        if let (Some(now), Some((at, name))) = (now, deadline)
            && at <= now
        {
            data.woken_by(name);
        }
        result
    }

    /// Fills `ready`, once a source is ready, `timeout` passed or `next` came.
    fn wait(&mut self, timeout: Option<Duration>, next: Option<Duration>) -> io::Result<()> {
        // A look without a wait leaves the timerfd as it is: the next wait sets it.
        let at_once = timeout == Some(Duration::ZERO);
        if !at_once {
            let until = timeout.map(|timeout| monotonic_now().saturating_add(timeout));
            self.set_timer([until, next].into_iter().flatten().min())?;
        }
        let no_wait = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        loop {
            let found = epoll::wait(
                &self.sources.epoll,
                spare_capacity(&mut self.ready),
                at_once.then_some(&no_wait),
            );
            match found {
                Ok(_) => return Ok(()),
                // A signal: the time to wake at is the timerfd's, and stands.
                Err(Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }

    /// Has the timerfd wake the loop at `at`, or never. It is not read: setting it again takes back what it told.
    fn set_timer(&mut self, at: Option<Duration>) -> io::Result<()> {
        if at == self.timer_set {
            return Ok(());
        }
        let zero = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let value = at.map_or(zero, |at| Timespec {
            // Past what the kernel counts, it is as never.
            tv_sec: i64::try_from(at.as_secs()).unwrap_or(i64::MAX),
            // Never 0 in all, which would unset it.
            tv_nsec: i64::from(at.subsec_nanos()).max(1),
        });
        let once = Itimerspec {
            it_interval: zero,
            it_value: value,
        };
        timerfd_settime(&self.timer, TimerfdTimerFlags::ABSTIME, &once)?;
        self.timer_set = at;
        Ok(())
    }
}

impl<D: Woken> Drop for EventLoop<D> {
    /// Drops every source: a callback that holds a handle of its own loop would keep both for ever.
    fn drop(&mut self) {
        let slots = {
            let mut table = self.sources.table.borrow_mut();
            // What is dropped below may insert a source: it is refused.
            table.closed = true;
            table.free.clear();
            std::mem::take(&mut table.slots)
        };
        drop(slots);
    }
}

impl<D: Woken> LoopHandle<D> {
    /// Watches `file` until it is `ready`, then runs `callback` with it, in each round while it stays so. Fails if
    /// the kernel cannot watch it: a regular file is always ready, and refused as `EPERM`.
    ///
    /// `callback` bounds what it does in one round: the other sources wait for it. It cannot watch the same descriptor
    /// anew: the kernel refuses it (`EEXIST`) until this source has left, once the callback ends.
    ///
    /// `file` gives the same descriptor for as long as it is watched.
    pub fn watch<F: AsFd + 'static>(
        &self,
        name: D::Name,
        file: F,
        ready: Ready,
        callback: impl FnMut(&F, &mut D) -> After + 'static,
    ) -> io::Result<SourceKey> {
        let source = Box::new(Watched { file, callback });
        self.sources.insert(name, WaitsFor::File(ready), source)
    }

    /// Runs `callback` in `after`, on real time.
    pub fn timer(
        &self,
        name: D::Name,
        after: Duration,
        callback: impl FnMut(&mut D) -> Rearm + 'static,
    ) -> io::Result<SourceKey> {
        self.timer_at(name, monotonic_now().saturating_add(after), callback)
    }

    /// Runs `callback` once `CLOCK_MONOTONIC` reaches `at`: in the next round if it has already. For the
    /// comparison with calloop, whose timers have to be due at the very same time.
    #[doc(hidden)]
    pub fn timer_at(
        &self,
        name: D::Name,
        at: Duration,
        callback: impl FnMut(&mut D) -> Rearm + 'static,
    ) -> io::Result<SourceKey> {
        let source = Box::new(Timer { callback });
        self.sources.insert(name, WaitsFor::Time(at), source)
    }

    /// Runs `callback` in each round that `wakes`'s [`Waker`](crate::Waker) woke.
    pub fn on_wake(
        &self,
        name: D::Name,
        wakes: Wakes,
        callback: impl FnMut(&mut D) + 'static,
    ) -> io::Result<SourceKey> {
        let source = Box::new(OnWake { wakes, callback });
        self.sources
            .insert(name, WaitsFor::File(Ready::ToRead), source)
    }

    /// Runs `callback` with each of `messages`, then once with [`Received::Closed`], after which it leaves
    /// the loop. The messages left when `callback` disables its own source wait until it is enabled again; when it
    /// removes it, they are dropped.
    pub fn on_message<T: 'static>(
        &self,
        name: D::Name,
        messages: Messages<T>,
        callback: impl FnMut(Received<T>, &mut D) + 'static,
    ) -> io::Result<SourceKey> {
        let source = Box::new(OnMessage { messages, callback });
        self.sources
            .insert(name, WaitsFor::File(Ready::ToRead), source)
    }

    /// Has a source wake the loop again; one that does already is left as it is. A timer keeps its time, even if it
    /// has passed. Fails for a source that left the loop.
    pub fn enable(&self, key: SourceKey) -> io::Result<()> {
        self.sources.set_enabled(key, true)
    }

    /// Has a source wake the loop no more, from now on, until it is enabled again. Fails for a source that left
    /// the loop.
    pub fn disable(&self, key: SourceKey) -> io::Result<()> {
        self.sources.set_enabled(key, false)
    }

    /// Takes a source out of the loop, and drops what it holds; one that runs, once its callback ends. Nothing for one
    /// that left already.
    pub fn remove(&self, key: SourceKey) {
        self.sources.remove(key);
    }
}

impl<D: Woken> Clone for LoopHandle<D> {
    fn clone(&self) -> LoopHandle<D> {
        LoopHandle {
            sources: self.sources.clone(),
        }
    }
}

impl<D: Woken> fmt::Debug for LoopHandle<D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LoopHandle")
    }
}

impl<D: Woken> Sources<D> {
    fn insert(
        &self,
        name: D::Name,
        waits_for: WaitsFor,
        source: Box<dyn Source<D>>,
    ) -> io::Result<SourceKey> {
        let entry = Entry {
            name,
            waits_for,
            enabled: true,
            armed: false,
            source: Some(source),
        };
        let key = {
            let mut table = self.table.borrow_mut();
            if table.closed {
                drop(table);
                // `entry` is dropped with no borrow held: what it holds may come back here.
                return Err(io::Error::other("the event loop is gone"));
            }
            table.put(entry)
        };
        if let Err(error) = self.settle(key) {
            self.remove(key);
            return Err(error);
        }
        Ok(key)
    }

    fn set_enabled(&self, key: SourceKey, enabled: bool) -> io::Result<()> {
        match self.table.borrow_mut().entry(key) {
            Some(entry) => entry.enabled = enabled,
            None => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "the source left the event loop",
                ));
            }
        }
        self.settle(key)
    }

    /// Arms the source or disarms it, as was last asked. One that runs is settled once its callback ends.
    fn settle(&self, key: SourceKey) -> io::Result<()> {
        let table = &mut *self.table.borrow_mut();
        let Some(entry) = entry_in(&mut table.slots, key) else {
            return Ok(());
        };
        let Some(source) = &entry.source else {
            return Ok(());
        };
        if entry.enabled == entry.armed {
            return Ok(());
        }
        match (entry.waits_for, source.file()) {
            (WaitsFor::Time(at), _) if entry.enabled => table.timers.arm(key, at),
            (WaitsFor::Time(_), _) => table.timers.disarm(key),
            (WaitsFor::File(ready), Some(file)) if entry.enabled => epoll::add(
                &self.epoll,
                file,
                EventData::new_u64(key.to_u64()),
                ready.flags(),
            )?,
            (WaitsFor::File(_), Some(file)) => epoll::delete(&self.epoll, file)?,
            (WaitsFor::File(_), None) => {}
        }
        entry.armed = entry.enabled;
        Ok(())
    }

    /// Runs a source that was ready as the round began, unless one before it in the round removed or disabled it.
    fn run(&self, key: SourceKey, data: &mut D) -> io::Result<()> {
        let taken = {
            let table = &mut *self.table.borrow_mut();
            let Some(entry) = entry_in(&mut table.slots, key).filter(|entry| entry.enabled) else {
                return Ok(());
            };
            if let WaitsFor::Time(_) = entry.waits_for {
                // Its time is used, even if another source armed it again in this round.
                table.timers.disarm(key);
                entry.armed = false;
            }
            entry.source.take().map(|source| (entry.name, source))
        };
        // Never without: nothing runs inside a callback.
        let Some((name, mut source)) = taken else {
            return Ok(());
        };
        let wanted = || {
            let table = &mut *self.table.borrow_mut();
            entry_in(&mut table.slots, key).is_some_and(|entry| entry.enabled)
        };
        let outcome = source.run(name, data, &wanted);
        let removed = {
            let table = &mut *self.table.borrow_mut();
            match entry_in(&mut table.slots, key) {
                // Its callback removed it: what is left of it is `source`.
                None => Some(source),
                Some(entry) => {
                    entry.source = Some(source);
                    None
                }
            }
        };
        if let Some(source) = removed {
            if let Some(file) = source.file() {
                // Still watched even when its callback disabled it before: `settle` waited for its end.
                let _ = epoll::delete(&self.epoll, file);
            }
            return Ok(());
        }
        match outcome {
            Outcome::File(After::Continue) => {}
            Outcome::File(After::Disable) => return self.set_enabled(key, false),
            Outcome::File(After::Remove) | Outcome::Timer(Rearm::Never) => {
                self.remove(key);
                return Ok(());
            }
            Outcome::Timer(Rearm::After(after)) => {
                let at = monotonic_now().saturating_add(after);
                if let Some(entry) = self.table.borrow_mut().entry(key) {
                    entry.waits_for = WaitsFor::Time(at);
                }
            }
        }
        self.settle(key)
    }

    fn remove(&self, key: SourceKey) {
        let entry = {
            let mut table = self.table.borrow_mut();
            table.timers.disarm(key);
            table.take(key)
        };
        // Told to epoll before it is closed: a copy of the descriptor would keep it watched.
        if let Some(entry) = &entry
            && entry.armed
            && let Some(source) = &entry.source
            && let Some(file) = source.file()
        {
            let _ = epoll::delete(&self.epoll, file);
        }
        drop(entry);
    }
}

fn entry_in<D: Woken>(slots: &mut [Slot<D>], key: SourceKey) -> Option<&mut Entry<D>> {
    slots
        .get_mut(key.slot as usize)
        .filter(|slot| slot.generation == key.generation)
        .and_then(|slot| slot.entry.as_mut())
}

impl<D: Woken> Table<D> {
    fn entry(&mut self, key: SourceKey) -> Option<&mut Entry<D>> {
        entry_in(&mut self.slots, key)
    }

    fn put(&mut self, entry: Entry<D>) -> SourceKey {
        let slot = self.free.pop().unwrap_or_else(|| {
            self.slots.push(Slot {
                generation: 0,
                entry: None,
            });
            (self.slots.len() - 1) as u32
        });
        let place = &mut self.slots[slot as usize];
        place.entry = Some(entry);
        SourceKey {
            slot,
            generation: place.generation,
        }
    }

    fn take(&mut self, key: SourceKey) -> Option<Entry<D>> {
        let entry = {
            let slot = self
                .slots
                .get_mut(key.slot as usize)
                .filter(|slot| slot.generation == key.generation)?;
            let entry = slot.entry.take()?;
            slot.generation = slot.generation.wrapping_add(1);
            entry
        };
        self.free.push(key.slot);
        Some(entry)
    }
}

/// `CLOCK_MONOTONIC`'s time, which the timers and the timerfd count in.
fn monotonic_now() -> Duration {
    // Never negative: it counts from the boot.
    Duration::try_from(clock_gettime(ClockId::Monotonic)).unwrap_or_default()
}
