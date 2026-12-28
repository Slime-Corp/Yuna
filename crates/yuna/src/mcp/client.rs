//! MCP's client as the server holds it: its input, read into lines, and its output, on which the
//! replies wait for it to read them. A server that serves scripts alone, `yuna --headless
//! --agent-seat`'s, has none.
//!
//! The bounds are the server's (`mod.rs`): while more than [`MAX_QUEUED_OUTPUT`] of replies wait,
//! no further request is answered and the input is not read, and the answer of a call that waited
//! is held, as its line, until the client has read enough.

use std::collections::VecDeque;
use std::os::fd::OwnedFd;

use calloop::generic::Generic;
use calloop::{Interest, LoopHandle, Mode, PostAction, RegistrationToken};
use rustix::fs::OFlags;

use super::protocol::{ClientLog, Session};
use super::{MAX_QUEUED_OUTPUT, Noted, READ_SIZE, Stop, is_not_pollable};
use crate::Error;
use crate::ipc::MAX_LINE;
use crate::ipc::lines::{LineReader, LineTooLong, OutputQueue};
use crate::rest::{Source, Wake, insert_source};
use crate::state::State;

/// MCP's client: its two ends, what it sent and what it has not read.
pub(super) struct Client {
    pub(super) session: Session,
    pub(super) log: ClientLog,
    handle: LoopHandle<'static, State>,
    input: OwnedFd,
    input_source: RegistrationToken,
    input_paused: bool,
    output: OwnedFd,
    /// The flags of `output` before Yuna made it non-blocking, given back when it stops.
    output_flags: OFlags,
    /// The source that wakes the loop when `output` can take more; none for a file.
    output_source: Option<RegistrationToken>,
    output_watched: bool,
    reader: LineReader,
    /// Lines read and not yet answered, while too many replies wait.
    lines: VecDeque<Vec<u8>>,
    read_buffer: Vec<u8>,
    queue: OutputQueue,
    /// The answers of calls that waited, held as their lines, their newlines apart, oldest
    /// first, while too many replies wait. No request is answered while one is held, so that no
    /// call starts meanwhile. Each fits what its call reserved, takes no more memory than its
    /// length ([`tools::reserved_line`](super::tools::reserved_line)), and they count with the
    /// calls waiting against [`MAX_PROMISED`](super::MAX_PROMISED) (`Server::promised`).
    held: VecDeque<String>,
}

impl Client {
    /// The client that writes its requests on `input` and reads `output`, its sources in
    /// `handle`'s loop, which note in `noted` what came. It leaves `output` as it was: blocking,
    /// until [`Client::start`].
    pub(super) fn new(
        handle: LoopHandle<'static, State>,
        noted: &Noted,
        input: OwnedFd,
        output: OwnedFd,
    ) -> Result<Client, Error> {
        let failed = |what: &str, error: &dyn std::fmt::Display| {
            Error::EventLoop(format!("the MCP server's {what}: {error}"))
        };
        let output_flags = rustix::fs::fcntl_getfl(&output).map_err(|e| failed("output", &e))?;
        let watch = |fd: &OwnedFd, interest: Interest, source: Source, reads: bool| {
            let fd = fd.try_clone().map_err(|e| failed("descriptors", &e))?;
            let noted = noted.clone();
            let inserted = insert_source(
                &handle,
                Wake::of(source),
                Generic::new(fd, interest, Mode::Level),
                move |_, _, _| {
                    // Writable only wakes the loop: each round writes what waits.
                    noted.borrow_mut().input_readable |= reads;
                    Ok(PostAction::Continue)
                },
            );
            match inserted {
                Ok(token) => Ok(Some(token)),
                // A descriptor that cannot be watched, a regular file or `/dev/null`.
                Err(error) if is_not_pollable(&error.error) => Ok(None),
                Err(error) => Err(failed("event loop", &error.error)),
            }
        };
        let input_source =
            watch(&input, Interest::READ, Source::McpInput, true)?.ok_or_else(|| {
                Error::EventLoop(
                    "the MCP server reads a pipe or a socket, an MCP client's, not a file"
                        .to_owned(),
                )
            })?;
        // A file is never watched: a write to it does not wait.
        let output_source = watch(&output, Interest::WRITE, Source::McpOutput, false)?;
        if let Some(source) = &output_source {
            handle
                .disable(source)
                .map_err(|e| failed("event loop", &e))?;
        }
        Ok(Client {
            session: Session::default(),
            log: ClientLog::default(),
            handle,
            input,
            input_source,
            input_paused: false,
            output,
            output_flags,
            output_source,
            output_watched: false,
            reader: LineReader::default(),
            lines: VecDeque::new(),
            read_buffer: vec![0; READ_SIZE],
            queue: OutputQueue::default(),
            held: VecDeque::new(),
        })
    }

    /// Makes its output non-blocking, until [`Client::finish`]: the last step of a server's start,
    /// so that one that fails leaves its caller's output as it was.
    pub(super) fn start(&self) -> Result<(), Error> {
        rustix::fs::fcntl_setfl(&self.output, self.output_flags | OFlags::NONBLOCK)
            .map_err(|error| Error::EventLoop(format!("the MCP server's output: {error}")))
    }

    /// Bytes of replies waiting for it.
    pub(super) fn queued_output(&self) -> usize {
        self.queue.len()
    }

    /// Whether its input is not read, while its replies wait.
    pub(super) fn input_paused(&self) -> bool {
        self.input_paused
    }

    /// How many answers are held, and the bytes of their lines.
    pub(super) fn held(&self) -> (usize, usize) {
        let bytes = self.held.iter().map(|line| line.len() + 1).sum();
        (self.held.len(), bytes)
    }

    /// Whether lines it sent wait to be answered.
    pub(super) fn has_lines(&self) -> bool {
        !self.lines.is_empty()
    }

    /// Its oldest line not answered.
    pub(super) fn next_line(&mut self) -> Option<Vec<u8>> {
        self.lines.pop_front()
    }

    /// Whether a reply may be queued now: fewer than [`MAX_QUEUED_OUTPUT`] bytes wait, and no
    /// answer held waits before it.
    pub(super) fn has_room(&self) -> bool {
        self.held.is_empty() && self.queue.len() < MAX_QUEUED_OUTPUT
    }

    /// Queues `line`, a reply that did not wait.
    pub(super) fn queue(&mut self, line: &str) {
        self.queue.push_line(line);
    }

    /// Queues `line`, the answer of a call that waited, when there is room, else holds it until
    /// the client has read enough. A burst of answers, 64 waiting calls answered in one round,
    /// never passes the replies that may wait by more than one answer.
    pub(super) fn queue_or_hold(&mut self, line: String) {
        if self.has_room() {
            self.queue.push_line(&line);
        } else {
            self.held.push_back(line);
        }
    }

    /// Reads what it sent, once, into its lines. Gives why the server stops, when it must: its
    /// input closed or failed, or a line passed [`MAX_LINE`].
    pub(super) fn read(&mut self) -> Result<(), Stop> {
        let read = match rustix::io::read(&self.input, &mut self.read_buffer) {
            Ok(0) => {
                if self.reader.has_partial_line() {
                    tracing::warn!("the client's input ends inside a line");
                }
                self.handle.remove(self.input_source);
                return Err(Stop::InputClosed);
            }
            Ok(read) => read,
            Err(rustix::io::Errno::AGAIN | rustix::io::Errno::INTR) => return Ok(()),
            Err(error) => return Err(Stop::Broken(format!("its input failed: {error}"))),
        };
        let mut lines = Vec::new();
        let pushed = self.reader.push(&self.read_buffer[..read], &mut lines);
        self.lines.extend(lines);
        pushed.map_err(|LineTooLong| {
            tracing::error!(limit = MAX_LINE, "a line from the client is too long");
            Stop::Broken(format!("a line passed {MAX_LINE} bytes"))
        })
    }

    /// Queues the answers held, oldest first, while fewer than [`MAX_QUEUED_OUTPUT`] bytes
    /// wait.
    fn release_held(&mut self) {
        while self.queue.len() < MAX_QUEUED_OUTPUT
            && let Some(line) = self.held.pop_front()
        {
            self.queue.push_line(&line);
        }
    }

    /// Writes what waits, the answers held as room comes, and watches the output while some is
    /// left. Fails when the output does.
    pub(super) fn write(&mut self) -> std::io::Result<()> {
        loop {
            self.release_held();
            self.queue.write_to(&self.output)?;
            // A file takes every byte at once and never wakes the loop: what is held goes now.
            if self.held.is_empty() || !self.queue.is_empty() {
                break;
            }
        }
        let watch = !self.queue.is_empty();
        if watch != self.output_watched
            && let Some(source) = &self.output_source
        {
            let changed = if watch {
                self.handle.enable(source)
            } else {
                self.handle.disable(source)
            };
            if changed.is_ok() {
                self.output_watched = watch;
            }
        }
        Ok(())
    }

    /// Stops reading its input, or reads it again.
    pub(super) fn pause_input(&mut self, pause: bool) {
        if pause == self.input_paused {
            return;
        }
        let changed = if pause {
            self.handle.disable(&self.input_source)
        } else {
            self.handle.enable(&self.input_source)
        };
        if changed.is_ok() {
            self.input_paused = pause;
            tracing::debug!(paused = pause, "the client's input");
        }
    }

    /// Reads and writes nothing more through the loop: what is left is [`Client::finish`]'s.
    pub(super) fn leave_loop(&self) {
        let _ = self.handle.disable(&self.input_source);
        if let Some(source) = &self.output_source {
            let _ = self.handle.disable(source);
        }
    }

    /// Writes the replies it has not read, those held included, for [`LAST_WRITE_WAIT`](super::LAST_WRITE_WAIT) at most:
    /// the last thing a server that stops writes; then gives its output back its flags.
    pub(super) fn finish(&mut self) {
        for line in std::mem::take(&mut self.held) {
            self.queue.push_line(&line);
        }
        super::write_last(&mut self.queue, &self.output);
        let _ = rustix::fs::fcntl_setfl(&self.output, self.output_flags);
    }
}
