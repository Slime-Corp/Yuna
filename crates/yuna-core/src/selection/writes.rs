//! Yuna writing an agent's text into the pipes of those that read it: on the loop, at each reader's
//! pace, never waiting. [`MAX_CLIPBOARD_WRITES_PER_CLIENT`] run at once for a client, and
//! [`MAX_CLIPBOARD_WRITES`] on a seat, each ended once [`CLIPBOARD_TIMEOUT`] passes without progress.

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::io::Errno;
use yuna_loop::{After, LoopHandle, Ready, Rearm, SourceKey};
use yuna_types::SeatId;
use yuna_wayland::ClientId;

use crate::rest::{Source, Wake};
use crate::state::State;

/// How long one of Yuna's own transfers of a selection may wait on its peer. MCP's `clipboard
/// get` waits this long in all for the program that copied, then answers with what came: an
/// agent waits for that answer. Yuna's write of an agent's text into one reader's pipe ends once
/// this long passes with no byte taken, as an X11 transfer does
/// ([`X11_TRANSFER_TIMEOUT`](yuna_xwm::X11_TRANSFER_TIMEOUT), ADR-0091): a reader that drains a long
/// text slowly is never cut. A program answers a paste in milliseconds.
pub const CLIPBOARD_TIMEOUT: Duration = Duration::from_secs(5);

/// How many of Yuna's writes of an agent's text run at once for a client, one per read: a paste asks
/// for a type or two, a clipboard manager for a few more. A read past them is refused, its pipe
/// closed at once: the reader sees it end, empty. A seat's X11 programs, all together, are one client.
pub const MAX_CLIPBOARD_WRITES_PER_CLIENT: usize = 8;

/// How many run at once on a seat, for all its clients: each holds two descriptors and may keep a
/// text alive. Four clients that ask and read nothing, again each time their reads end, keep the others from
/// pasting: one program may open four connections. No program does so by accident.
pub const MAX_CLIPBOARD_WRITES: usize = 4 * MAX_CLIPBOARD_WRITES_PER_CLIENT;

/// Yuna's writes of its agent's texts.
#[derive(Default)]
pub(super) struct Writes {
    running: HashMap<u64, ClipboardWrite>,
    /// The last write's key: keys increase and are never reused.
    last_key: u64,
    /// The writes asked during the round, started at its end, where the loop's handle is.
    unstarted: Vec<Asked>,
    /// The writes whose pipe may take more, and those whose time is up or whose seat closed, by
    /// key: their sources only note them.
    writable: Vec<u64>,
    ended: Vec<u64>,
}

/// A write asked.
struct Asked {
    /// Who reads: a client, or X11's programs.
    reader: Option<ClientId>,
    /// The reader's pipe, non-blocking.
    pipe: OwnedFd,
    text: Arc<[u8]>,
}

/// Yuna writing an agent's text into one reader's pipe, at the reader's pace.
#[derive(Debug)]
struct ClipboardWrite {
    /// Who reads: a client, or X11's programs.
    reader: Option<ClientId>,
    /// The reader's pipe, non-blocking.
    pipe: OwnedFd,
    text: Arc<[u8]>,
    written: usize,
    /// When it last wrote a byte.
    progress: Instant,
    /// The source that wakes the loop when the pipe may take more, on a copy of the pipe.
    source: SourceKey,
    /// The timer that ends it once [`CLIPBOARD_TIMEOUT`] passes without progress.
    timer: SourceKey,
}

/// How far a write into a pipe went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Written {
    /// The whole text.
    All,
    /// Until the pipe was full.
    Partly,
    /// The pipe failed: its reader closed it, most often.
    Failed(Errno),
}

/// Writes what is left of `text` past `written` into `pipe`, non-blocking, until it is all
/// written or the pipe is full.
fn write_some(pipe: &OwnedFd, text: &[u8], written: &mut usize) -> Written {
    while *written < text.len() {
        match rustix::io::write(pipe, &text[*written..]) {
            // A pipe never takes nothing while writable; were it to, the timer ends the write.
            Ok(0) => return Written::Partly,
            Ok(count) => *written += count,
            Err(Errno::AGAIN) => return Written::Partly,
            Err(Errno::INTR) => {}
            // EPIPE most often, not SIGPIPE: Rust's runtime ignores that signal.
            Err(error) => return Written::Failed(error),
        }
    }
    Written::All
}
impl Writes {
    /// Ends every write at the round's end: the seat closes.
    pub(super) fn end_all(&mut self) {
        self.unstarted.clear();
        self.ended.extend(self.running.keys());
    }

    /// Who reads each write that runs or is about to start.
    fn readers(&self) -> impl Iterator<Item = Option<&ClientId>> {
        let running = self.running.values().map(|write| write.reader.as_ref());
        running.chain(self.unstarted.iter().map(|asked| asked.reader.as_ref()))
    }

    /// Starts `asked`, a write of an agent's selection of `seat`: as much
    /// as the pipe takes now, then, while some is left, as it takes more. The pipe closes once
    /// the text is written, [`CLIPBOARD_TIMEOUT`] passes without progress, or it fails.
    fn start_write(&mut self, seat: SeatId, asked: Asked, handle: &LoopHandle<State>) {
        let Asked { reader, pipe, text } = asked;
        let mut written = 0;
        match write_some(&pipe, &text, &mut written) {
            Written::All => return,
            Written::Failed(error) => {
                tracing::debug!(%error, seat = seat.0, "a reader of an agent's selection left");
                return;
            }
            Written::Partly => {}
        }
        self.last_key += 1;
        let key = self.last_key;
        let watched = match pipe.try_clone() {
            Ok(watched) => watched,
            Err(error) => {
                tracing::warn!(%error, "an agent's selection is not written: no descriptor");
                return;
            }
        };
        let source = handle.watch(
            Wake::of_seat(Source::SelectionWrite, seat),
            watched,
            Ready::ToWrite,
            move |_, state| {
                if !state.serving.selections.writes.writable.contains(&key) {
                    state.serving.selections.writes.writable.push(key);
                }
                After::Continue
            },
        );
        let timer = handle.timer(
            Wake::of_seat(Source::SelectionWriteTimeout, seat),
            CLIPBOARD_TIMEOUT,
            move |state| {
                let writes = &state.serving.selections.writes.running;
                match writes.get(&key).map(|write| write.progress.elapsed()) {
                    // It wrote since: its limit runs from then.
                    Some(idle) if idle < CLIPBOARD_TIMEOUT => {
                        Rearm::After(CLIPBOARD_TIMEOUT - idle)
                    }
                    Some(_) => {
                        state.serving.selections.writes.ended.push(key);
                        Rearm::Never
                    }
                    None => Rearm::Never,
                }
            },
        );
        match (source, timer) {
            (Ok(source), Ok(timer)) => {
                self.running.insert(
                    key,
                    ClipboardWrite {
                        reader,
                        pipe,
                        text,
                        written,
                        progress: Instant::now(),
                        source,
                        timer,
                    },
                );
            }
            (source, timer) => {
                if let Ok(source) = source {
                    handle.remove(source);
                }
                if let Ok(timer) = timer {
                    handle.remove(timer);
                }
                tracing::warn!("an agent's selection is not written whole: the loop refused it");
            }
        }
    }

    /// Ends write `key`, if it runs: its pipe closes, and its reader sees it end.
    fn end_write(&mut self, key: u64, handle: &LoopHandle<State>) -> Option<usize> {
        let write = self.running.remove(&key)?;
        handle.remove(write.source);
        // A timer that fired has dropped itself: its token is then stale, and nothing happens.
        handle.remove(write.timer);
        Some(write.written)
    }
}

impl State {
    /// Writes an agent's `text` into `pipe`, of `reader`, a client of the seat or X11's programs, from
    /// the round's end; refused, the pipe closed, past [`MAX_CLIPBOARD_WRITES_PER_CLIENT`] or
    /// [`MAX_CLIPBOARD_WRITES`], or when it cannot be made non-blocking.
    pub(super) fn write_agent_selection(
        &mut self,
        reader: Option<ClientId>,
        pipe: OwnedFd,
        text: Arc<[u8]>,
    ) -> bool {
        let writes = &mut self.serving.selections.writes;
        let its_own = |of: &Option<&ClientId>| *of == reader.as_ref();
        if writes.readers().count() >= MAX_CLIPBOARD_WRITES
            || writes.readers().filter(its_own).count() >= MAX_CLIPBOARD_WRITES_PER_CLIENT
        {
            tracing::debug!("a read of an agent's selection is refused: too many writes run");
            return false;
        }
        let non_blocking =
            fcntl_getfl(&pipe).and_then(|flags| fcntl_setfl(&pipe, flags | OFlags::NONBLOCK));
        if let Err(error) = non_blocking {
            tracing::debug!(%error, "a read of an agent's selection is refused: its pipe");
            return false;
        }
        writes.unstarted.push(Asked { reader, pipe, text });
        true
    }

    /// Yuna's writes of agents' selections, at a round's end: ends those that made no progress
    /// for [`CLIPBOARD_TIMEOUT`] or whose seat went, goes on with those whose pipe takes more,
    /// and starts those asked. Each writes until its pipe is full, and never waits.
    pub(crate) fn run_clipboard_writes(&mut self, handle: &LoopHandle<State>) {
        let seat = self.seat_id();
        let writes = &mut self.serving.selections.writes;
        for key in std::mem::take(&mut writes.ended) {
            if let Some(written) = writes.end_write(key, handle) {
                tracing::debug!(
                    written,
                    "a reader of an agent's selection stopped reading, or its seat went: its pipe \
                     closes"
                );
            }
        }
        for key in std::mem::take(&mut writes.writable) {
            let Some(write) = writes.running.get_mut(&key) else {
                continue;
            };
            let before = write.written;
            let written = write_some(&write.pipe, &write.text, &mut write.written);
            if write.written > before {
                write.progress = Instant::now();
            }
            match written {
                Written::Partly => {}
                Written::All => {
                    writes.end_write(key, handle);
                }
                Written::Failed(error) => {
                    tracing::debug!(%error, "a reader of an agent's selection left");
                    writes.end_write(key, handle);
                }
            }
        }
        for asked in std::mem::take(&mut writes.unstarted) {
            writes.start_write(seat, asked, handle);
        }
    }
}
