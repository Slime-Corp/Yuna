//! One script of sources, wakes, timers and removals, played on calloop and on Yuna's loop.
//!
//! A [`Script`] is what is done between the rounds, and what each source's callback does when it runs. Both
//! loops play it through [`Side`], over the same [`World`], which writes down each callback that ran and in
//! which round. The kernel gives both their descriptors in the same order, since both ask the same of it.
//!
//! Where the two differ on purpose, a script leaves it out and a test of its own shows it:
//!
//! - calloop ends the source of a waker whose last handle is dropped, and wakes for it; Yuna's loop does neither. A script
//!   keeps every waker.
//! - calloop panics when a callback enables its own source, fails when a source is disabled twice, and runs a timer
//!   twice that another source disabled then enabled once it was due. Yuna's loop takes all three as they are meant. A
//!   script does none of them.
//! - A channel whose callback disables or removes its own source gives calloop's all the same the messages that wait;
//!   Yuna's gives none, until it is enabled again. In a script, a channel's callback does neither to its own.
//! - A message refused by a full channel wakes calloop all the same, and not Yuna's loop, which has those that fill it
//!   to take already. A script sends none to a full channel.
//! - Two timers due at the same time run in any order in calloop: a script's are due at times of their own.
//!
//! What a script does not reach, and `yuna-loop`'s own tests do: a wait, since each round only looks at what is ready
//! and every timer is due from the start; and other threads, since one feeds every source.

use std::collections::VecDeque;
use std::os::fd::OwnedFd;
use std::time::Duration;

use rustix::pipe::{PipeFlags, pipe_with};

mod calloops;
mod yunas;

pub use calloops::Calloops;
pub use yunas::Yunas;

/// The most messages that a script's channels hold.
pub const BOUND: usize = 2;

/// What a source is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A pipe, of which its callback reads one byte.
    Pipe,
    /// A wake from another thread.
    Wakes,
    /// A channel of [`BOUND`] messages.
    Channel,
    /// A timer, due since long before the script: the least number first.
    Timer(u8),
}

/// One thing done to the sources, each named by its rank among those inserted so far.
#[derive(Debug, Clone)]
pub enum Act {
    /// Inserts one, whose callback does each of these in turn, then leaves.
    Insert(Kind, Vec<Run>),
    /// Takes it out of the loop.
    Remove(usize),
    /// Has it wake the loop no more.
    Disable(usize),
    /// Has it wake the loop again.
    Enable(usize),
    /// Wakes it, writes it a byte or sends it a message.
    Feed(usize),
    /// Drops a channel's sender.
    Close(usize),
}

/// What a callback does when it runs.
#[derive(Debug, Clone)]
pub struct Run {
    /// Done in its callback.
    pub acts: Vec<Act>,
    /// What it answers.
    pub answer: Answer,
}

/// What a callback asks of its source, once it ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// It stays; a timer is due again at once.
    Stay,
    /// It is disabled: a pipe's alone, the others stay.
    Disable,
    /// It leaves: a pipe's and a timer's alone, the others stay.
    Leave,
}

/// What is done before each round.
pub type Script = Vec<Vec<Act>>;

/// A callback that ran: its round, its source, and what it was given.
pub type Ran = (usize, usize, &'static str);

/// A loop that plays a script.
pub trait Side: Sized + 'static {
    /// What names a source in it.
    type Key: Copy;

    /// Inserts source `id`; its callback calls [`World::run`].
    fn insert(&self, id: usize, kind: Kind) -> (Self::Key, Feed);
    /// Takes a source out.
    fn remove(&self, key: Self::Key);
    /// Disables a source.
    fn disable(&self, key: Self::Key);
    /// Enables a source.
    fn enable(&self, key: Self::Key);
}

/// What feeds a source from outside.
pub enum Feed {
    /// The write end of a pipe.
    Pipe(OwnedFd),
    /// Calls the waker.
    Wakes(Box<dyn Fn()>),
    /// Sends a message.
    Channel(Box<dyn Fn()>),
    /// Nothing: a timer, or a channel closed.
    None,
}

struct Placed<K> {
    key: K,
    kind: Kind,
    feed: Feed,
    runs: VecDeque<Run>,
    /// The messages sent and not received.
    waiting: usize,
    here: bool,
    enabled: bool,
}

/// What the callbacks of one side reach: its sources, and what ran.
pub struct World<S: Side> {
    side: S,
    sources: Vec<Placed<S::Key>>,
    running: Option<usize>,
    round: usize,
    /// Every callback that ran, in order.
    pub ran: Vec<Ran>,
    /// The sources that a loop said woke it, with their round.
    pub woken: Vec<(usize, usize)>,
}

impl<S: Side> World<S> {
    fn new(side: S) -> World<S> {
        World {
            side,
            sources: Vec::new(),
            running: None,
            round: 0,
            ran: Vec::new(),
            woken: Vec::new(),
        }
    }

    /// Source `id` runs, given `what`: does what its script says, and gives its answer.
    fn run(&mut self, id: usize, what: &'static str) -> Answer {
        self.ran.push((self.round, id, what));
        let source = &mut self.sources[id];
        if source.kind == Kind::Channel {
            source.waiting = source.waiting.saturating_sub(1);
        }
        if what == "closed" {
            source.here = false;
        }
        let run = source.runs.pop_front().unwrap_or(Run {
            acts: Vec::new(),
            answer: Answer::Leave,
        });
        self.running = Some(id);
        for act in run.acts {
            self.act(act);
        }
        self.running = None;
        let source = &mut self.sources[id];
        if !source.here || !source.enabled {
            // Its callback removed it or disabled it already.
            return Answer::Stay;
        }
        match (run.answer, source.kind) {
            (Answer::Disable, Kind::Pipe) => source.enabled = false,
            (Answer::Leave, Kind::Pipe | Kind::Timer(_)) => source.here = false,
            _ => return Answer::Stay,
        }
        run.answer
    }

    fn act(&mut self, act: Act) {
        match act {
            Act::Insert(kind, runs) => {
                let (key, feed) = self.side.insert(self.sources.len(), kind);
                self.sources.push(Placed {
                    key,
                    kind,
                    feed,
                    runs: runs.into(),
                    waiting: 0,
                    here: true,
                    enabled: true,
                });
            }
            Act::Remove(which) => {
                if let Some(id) = self.here(which)
                    && !self.is_own_channel(id)
                {
                    self.sources[id].here = false;
                    self.side.remove(self.sources[id].key);
                }
            }
            Act::Disable(which) => {
                if let Some(id) = self.here(which)
                    && self.sources[id].enabled
                    && !self.is_own_channel(id)
                {
                    self.sources[id].enabled = false;
                    self.side.disable(self.sources[id].key);
                }
            }
            Act::Enable(which) => {
                if let Some(id) = self.here(which)
                    && !self.sources[id].enabled
                    && self.running != Some(id)
                    && !(self.running.is_some() && matches!(self.sources[id].kind, Kind::Timer(_)))
                {
                    self.sources[id].enabled = true;
                    self.side.enable(self.sources[id].key);
                }
            }
            Act::Feed(which) => {
                if let Some(id) = self.here(which) {
                    let source = &mut self.sources[id];
                    match &source.feed {
                        Feed::Pipe(end) => {
                            rustix::io::write(end, b"x").expect("a pipe with room");
                        }
                        Feed::Wakes(wake) => wake(),
                        Feed::Channel(send) if source.waiting < BOUND => {
                            source.waiting += 1;
                            send();
                        }
                        Feed::Channel(_) | Feed::None => {}
                    }
                }
            }
            Act::Close(which) => {
                if let Some(id) = self.here(which)
                    && let Feed::Channel(_) = self.sources[id].feed
                {
                    self.sources[id].feed = Feed::None;
                }
            }
        }
    }

    /// Whether source `id` is a channel whose callback runs now.
    fn is_own_channel(&self, id: usize) -> bool {
        self.running == Some(id) && self.sources[id].kind == Kind::Channel
    }

    /// The source of rank `which`, counted round and round, if it is still in the loop.
    fn here(&self, which: usize) -> Option<usize> {
        let id = which.checked_rem(self.sources.len())?;
        self.sources[id].here.then_some(id)
    }

    /// Plays `script`, `round` running each round of the loop, then the rounds that what is left needs.
    fn play(&mut self, script: &Script, mut round: impl FnMut(&mut World<S>)) {
        for acts in script {
            for act in acts.clone() {
                self.act(act);
            }
            self.round += 1;
            round(self);
        }
        for _ in 0..ROUNDS_AFTER {
            self.round += 1;
            round(self);
        }
    }
}

/// How many rounds follow a script.
const ROUNDS_AFTER: usize = 3;

/// When a timer of rank `rank` is due, on `CLOCK_MONOTONIC`: long ago, at a time that no other source of rank
/// `id` has.
fn due(rank: u8, id: usize) -> Duration {
    Duration::from_micros(1 + u64::from(rank) * 1000 + id as u64)
}

fn pipe() -> (OwnedFd, OwnedFd) {
    pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK).expect("a pipe")
}

fn read_one(file: &OwnedFd) {
    let _ = rustix::io::read(file, &mut [0]);
}
