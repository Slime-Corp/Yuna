//! Captures from their frame's end to their answer: the copies the GPU makes of an output's image,
//! given to it as the frame ends, before the output is drawn again, and finished off the loop by the
//! captures' task (`capture_task.rs`), so that no frame waits for a capture.
//!
//! What the loop does of a capture is to give the copy, to take its answer, and to tell its client.
//! Clients' captures of one part of an output at one refresh share a copy.
//!
//! A client that stops waiting for its frame meanwhile has its buffer back at once: nothing more is
//! written into it ([`Abandoned`]), but for a dmabuf, which the GPU was already told to write. The
//! copy still counts among what the client keeps until it ends, so that one that asks frames and
//! destroys them has no more of them made than one that waits.

use std::sync::Arc;
use std::time::{Duration, Instant};

use wayland_server::backend::ClientId;
use wayland_server::protocol::wl_buffer::WlBuffer;
use yuna_clock::ClockMode;
use yuna_loop::Waker;
use yuna_output::RefreshAt;
use yuna_render::{Readback, RenderError, Renderer, Submission};
use yuna_types::{FrameId, OutputId, PixelRect, WindowId};

use crate::Error;
use crate::dmabuf::ClientDmabuf;
use crate::drawing::Captures;
use crate::drawing::at_pointer::Shown;
use crate::drawing::capture::{
    Area, Asker, CaptureTicket, CapturedFrame, Destination, Failure, Memory, PendingCapture,
    WatchedFrame,
};
use crate::drawing::capture_task::{
    Abandoned, Answer, CaptureTask, CopiedInto, EndedCopy, GivenCopy, Job, SPARES_KEPT, ShmWrite,
};
use crate::drawing::changes::Watch;
use crate::drawing::recovery::CAPTURE_AGAIN;
use crate::drawing::render::vulkan::frame_bound;
use crate::screencopy::ClientFrame;
use crate::state::State;
use crate::wlr_screencopy::{WlrBuffer, WlrFrame};

/// The most copies made at once for agents' captures, those cancelled included.
const MAX_AGENT_COPIES: usize = 4;

/// The copies the GPU makes, and the task that finishes them.
#[derive(Debug)]
pub(crate) struct CapturesOut {
    task: CaptureTask,
    /// Wakes the loop at each of the task's answers; none before [`State::finish_captures_apart`].
    answered: Option<Waker>,
    /// The next capture's or copy's number.
    next: u64,
    out: Vec<CopyOut>,
    /// Empty but while captures are copied: their room is kept, so that a recorder has none made at
    /// each frame.
    pub(crate) due: Vec<PendingCapture>,
    shared: Vec<SharedCopy>,
    /// The copies a test keeps from ending
    /// ([`Compositor::hold_captures`](crate::Compositor::hold_captures)).
    held: Option<Vec<GivenCopy>>,
    /// When an agent last gave back a capture's memory: a second one soon after keeps its memory
    /// as a spare, while a single capture gives it back at once so nothing wakes later.
    last_agent_memory: Option<Duration>,
}

impl CapturesOut {
    /// Copies of `renderer`'s, which the loop finishes until [`State::finish_captures_apart`].
    pub(crate) fn new(renderer: &Renderer) -> CapturesOut {
        CapturesOut {
            task: CaptureTask::inline(renderer.waiter(), frame_bound(renderer)),
            answered: None,
            next: 0,
            out: Vec::new(),
            due: Vec::new(),
            shared: Vec::new(),
            held: None,
            last_agent_memory: None,
        }
    }

    /// What finishes the copies `renderer` makes, by a clock of `mode`: a task, or the loop on the
    /// manual one.
    pub(crate) fn task_of(
        &self,
        renderer: &Renderer,
        mode: ClockMode,
    ) -> Result<CaptureTask, Error> {
        let (waiter, bound) = (renderer.waiter(), frame_bound(renderer));
        match &self.answered {
            Some(answered) if mode == ClockMode::Real => {
                CaptureTask::start(waiter, bound, answered.clone())
                    .map_err(|e| Error::Renderer(format!("no thread to finish captures on: {e}")))
            }
            _ => Ok(CaptureTask::inline(waiter, bound)),
        }
    }

    /// Has `task` finish the copies given from now on; none is out.
    pub(crate) fn replace_task(&mut self, task: CaptureTask) {
        self.task = task;
    }

    fn number(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// The clients of the frames copied now that count among what each keeps beside its sessions:
    /// `wlr-screencopy`'s, those abandoned, and those whose session `is_over`.
    pub(crate) fn clients(
        &self,
        is_over: impl Fn(&ClientFrame) -> bool,
    ) -> impl Iterator<Item = &ClientId> {
        let copies = self.out.iter().flat_map(|out| match &out.to {
            CopiedTo::Clients(copies) => copies.as_slice(),
            CopiedTo::Agent(_) => &[],
        });
        copies
            .filter(move |copy| match &copy.waiting {
                Some(ClientEnd::Ext(frame)) => is_over(frame),
                _ => true,
            })
            .map(|copy| &copy.client)
    }

    /// The pictures of this manager's region still being copied, the newest last.
    pub(crate) fn copied_for(&self, request: &WlrFrame) -> impl DoubleEndedIterator<Item = &Shown> {
        let copies = self.out.iter().flat_map(|out| match &out.to {
            CopiedTo::Clients(copies) => copies.as_slice(),
            CopiedTo::Agent(_) => &[],
        });
        let its = copies.filter(|copy| {
            matches!(&copy.waiting, Some(ClientEnd::Wlr(frame)) if frame.same_region(request))
        });
        its.map(|copy| &copy.copied.shown)
    }

    /// Abandons the clients' frames that `are_they` names, and gives them: their buffers are
    /// their clients' again.
    pub(crate) fn abandon(&mut self, are_they: impl Fn(&ClientEnd) -> bool) -> Vec<ClientEnd> {
        let copies = self.out.iter_mut().filter_map(|out| match &mut out.to {
            CopiedTo::Clients(copies) => Some(copies),
            CopiedTo::Agent(_) => None,
        });
        let mut abandoned = Vec::new();
        for copy in copies.flatten() {
            if let Some(end) = copy.waiting.take_if(|end| are_they(end)) {
                copy.abandoned.abandon();
                abandoned.push(end);
            }
        }
        abandoned
    }
}

impl Captures {
    /// The clients of the frames that count among what each keeps beside its sessions, waiting or
    /// copied now: `wlr-screencopy`'s, those abandoned, and those whose session `is_over`.
    pub(crate) fn clients(
        &self,
        is_over: impl Fn(&ClientFrame) -> bool + Copy,
    ) -> impl Iterator<Item = &ClientId> {
        let waiting = self.pending.iter();
        let waiting = waiting.filter_map(move |pending| match &pending.destination {
            Destination::Client(frame) => is_over(frame).then(|| frame.client()),
            Destination::Wlr(frame, _) => Some(frame.client()),
            Destination::Nobody(Asker::Client(client)) => Some(client),
            Destination::Agent { .. } | Destination::Nobody(Asker::Agent) => None,
        });
        waiting.chain(self.out.clients(is_over))
    }
}

/// A copy the GPU makes, or whose pixels are being written.
#[derive(Debug)]
struct CopyOut {
    copy: u64,
    output: OutputId,
    /// When the frame copied is presented.
    presented_at: Duration,
    to: CopiedTo,
}

#[derive(Debug)]
enum CopiedTo {
    Agent(AgentCopy),
    /// In the order of the copy's writes.
    Clients(Vec<ClientCopy>),
}

#[derive(Debug)]
struct AgentCopy {
    ticket: CaptureTicket,
    area: Area,
    window: Option<WindowId>,
    presented: RefreshAt,
    /// Its output's physical pixels per logical unit.
    scale: f64,
    changes: Watch,
}

#[derive(Debug)]
struct ClientCopy {
    client: ClientId,
    /// The client's frame; none once it stopped waiting for it.
    waiting: Option<ClientEnd>,
    abandoned: Arc<Abandoned>,
    /// What changed in the part copied since the client's last frame, from the part's corner.
    damage: Vec<PixelRect>,
    /// Whether it had one.
    copied_before: bool,
    copied: LastCopy,
}

/// A client's frame, of either protocol.
#[derive(Debug)]
pub(crate) enum ClientEnd {
    Ext(ClientFrame),
    Wlr(WlrFrame),
}

impl ClientEnd {
    fn client(&self) -> &ClientId {
        match self {
            ClientEnd::Ext(frame) => frame.client(),
            ClientEnd::Wlr(frame) => frame.client(),
        }
    }

    pub(crate) fn fail(self, failure: Failure) {
        match self {
            ClientEnd::Ext(frame) => frame.fail(failure),
            ClientEnd::Wlr(frame) => frame.fail(),
        }
    }
}

/// What a client last copied of an output: what is new, and what changed, is told from it.
#[derive(Debug)]
pub(crate) struct LastCopy {
    /// What it had of the output.
    pub shown: Shown,
    /// The output's size, in physical pixels.
    size: (u32, u32),
    /// What was drawn again since.
    changes: Watch,
}

/// What of `part` of an output of `size` changed from `last`, and from the copies `between` that its
/// client has not yet, to `shown`, from `part`'s corner; all of it for a client that copied nothing of the
/// output at that size.
fn damage_since<'a>(
    last: Option<&'a LastCopy>,
    between: impl Iterator<Item = &'a Shown>,
    shown: &'a Shown,
    size: (u32, u32),
    part: PixelRect,
) -> Vec<PixelRect> {
    let from_corner = |rect: PixelRect| PixelRect {
        x: rect.x - part.x,
        y: rect.y - part.y,
        ..rect
    };
    let Some(last) = last.filter(|last| last.size == size) else {
        return vec![from_corner(part)];
    };
    let in_part = |rect| crate::drawing::changes::common(rect, part).map(from_corner);
    // Collected apart, in the memory of the changes: most captures have nothing more.
    let changes = last.changes.rects().into_iter();
    let mut changed: Vec<PixelRect> = changes.filter_map(in_part).collect();
    // Each place where what shows at the pointer was, and where it is, once it changed.
    let mut before = &last.shown.at_pointer;
    let mut is_first = true;
    for shown in between.chain([shown]) {
        let now = &shown.at_pointer;
        if now != before {
            let was = before.iter().filter(|_| is_first);
            let places = was.chain(now).map(|shown| shown.rect);
            changed.extend(places.filter_map(in_part));
            (before, is_first) = (now, false);
        }
    }
    changed
}

/// The clients' `wl_shm` frames that show one part of an output, with what shows at the pointer or
/// without.
#[derive(Debug)]
struct SharedCopy {
    part: PixelRect,
    pointer_of: Option<FrameId>,
    memory: Option<Readback>,
    writes: Vec<ShmWrite>,
    clients: Vec<ClientCopy>,
}

impl State {
    /// Has captures finished off the loop, which `answered` wakes, unless the clock is manual.
    pub(crate) fn finish_captures_apart(&mut self, answered: Waker) -> Result<(), Error> {
        self.captures.out.answered = Some(answered);
        let task = self
            .captures
            .out
            .task_of(&self.drawing.renderer, self.clock.mode())?;
        self.captures.out.replace_task(task);
        Ok(())
    }

    /// A number no other capture has.
    pub(crate) fn number_capture(&mut self) -> u64 {
        self.captures.out.number()
    }

    /// How many copies the GPU makes, or are being written.
    pub(crate) fn copies_out(&self) -> usize {
        self.captures.out.out.len()
    }

    /// Whether an agent may ask one more capture: [`MAX_AGENT_COPIES`].
    pub(crate) fn may_copy_for_an_agent(&self) -> bool {
        let out = self.captures.out.out.iter();
        let copied = out.filter(|out| matches!(out.to, CopiedTo::Agent(_)));
        let waiting = self.captures.pending.iter().filter(|pending| {
            matches!(
                pending.destination,
                Destination::Agent { .. } | Destination::Nobody(Asker::Agent)
            )
        });
        copied.count() + waiting.count() < MAX_AGENT_COPIES
    }

    /// Has the task do `job`, or the loop itself in its place.
    pub(crate) fn ask_capture_task(&mut self, job: Job) {
        let job = match (job, &mut self.captures.out.held) {
            (Job::Finish(given), Some(held)) => return held.push(given),
            (job, _) => job,
        };
        match self.captures.out.task.ask(job) {
            Ok(answer) => {
                if let Some(answer) = answer {
                    self.capture_answered(answer);
                }
            }
            Err(job) => {
                self.capture_task_ended();
                // Done by the loop from now on.
                self.ask_capture_task(*job);
            }
        }
    }

    /// Takes the task's answers.
    pub(crate) fn take_capture_answers(&mut self) {
        loop {
            match self.captures.out.task.next_answer() {
                Ok(Some(answer)) => self.capture_answered(answer),
                Ok(None) => return,
                Err(_) => return self.capture_task_ended(),
            }
        }
    }

    /// The task ended, which only a panic of its own does: what it had is lost, and the loop does
    /// its work from now on.
    fn capture_task_ended(&mut self) {
        tracing::error!("the captures' task ended: the loop finishes captures itself");
        while let Ok(Some(answer)) = self.captures.out.task.next_answer() {
            self.capture_answered(answer);
        }
        let bound = frame_bound(&self.drawing.renderer);
        self.captures.out.task = CaptureTask::inline(self.drawing.renderer.waiter(), bound);
        self.fail_copies_out("the task that finishes captures ended");
        self.reconsider_waiting_captures();
        self.ask_memory_again();
    }

    /// Fails every copy given to the GPU, which was lost with them.
    pub(crate) fn fail_lost_copies(&mut self, why: &str) {
        if let Some(held) = &mut self.captures.out.held {
            held.clear();
        }
        self.fail_copies_out(why);
    }

    /// Fails every copy the GPU was given.
    fn fail_copies_out(&mut self, why: &str) {
        for copy in std::mem::take(&mut self.captures.out.out) {
            self.fail_copy(copy.to, why);
        }
        self.free_images_let_go();
    }

    /// Asks again the memory of every capture that waits for it.
    fn ask_memory_again(&mut self) {
        let waiting: Vec<(u64, usize)> = self
            .captures
            .pending
            .iter()
            .filter(|pending| matches!(pending.memory, Memory::Asked))
            .map(|pending| (pending.capture, self.bytes_to_copy(pending)))
            .collect();
        for (capture, bytes) in waiting {
            self.ask_capture_task(Job::MakeMemory { capture, bytes });
        }
    }

    fn capture_answered(&mut self, answer: Answer) {
        match answer {
            Answer::Memory { capture, made } => self.capture_has_memory(capture, made),
            Answer::Copied(ended) => {
                self.copy_ended(ended);
                self.reconsider_waiting_captures();
            }
        }
    }

    /// Gives back memory nobody reads any more: freeing it takes the loop long.
    pub(crate) fn take_back_memory(&mut self, memory: Option<Readback>) {
        self.reuse_memory(memory, false);
    }

    /// Gives back an agent capture's memory; kept a while when the agent captures again soon.
    pub(crate) fn take_back_agent_memory(&mut self, memory: Readback) {
        let now = self.clock.now();
        let keep = self
            .captures
            .out
            .last_agent_memory
            .is_some_and(|last| now.saturating_sub(last) <= SPARES_KEPT);
        self.captures.out.last_agent_memory = Some(now);
        self.reuse_memory(Some(memory), keep);
    }

    /// As [`State::take_back_memory`]; kept a while for the next capture if `keep`.
    fn reuse_memory(&mut self, memory: Option<Readback>, keep: bool) {
        match memory {
            Some(memory) if self.drawing.renderer.made(&memory) => {
                self.ask_capture_task(Job::TakeBack { memory, keep });
            }
            // A lost device's, which the last to go closes: here alone (`render/watch.rs`).
            Some(memory) => drop(memory),
            None => {}
        }
    }

    /// Has the copies given to the GPU from now on kept from ending, or ends those kept: a test's.
    pub(crate) fn hold_captures(&mut self, hold: bool) {
        if hold {
            self.captures.out.held.get_or_insert_default();
        } else {
            for given in self.captures.out.held.take().unwrap_or_default() {
                self.ask_capture_task(Job::Finish(given));
            }
        }
    }

    /// Copies output `index`'s last frame, presented at refresh `presented`, for each of
    /// `captures`: the part each agent's shows, and each part clients' show once for them all.
    pub(crate) fn copy(
        &mut self,
        index: usize,
        captures: &mut Vec<PendingCapture>,
        presented: RefreshAt,
    ) {
        let output = &self.outputs[index];
        if !output.target.holds_a_frame() {
            for capture in captures.drain(..) {
                let why = "its output has drawn no frame yet";
                self.fail_pending(capture, why, Failure::ForNow);
            }
            return;
        }
        let (width, height) = (output.mode.width(), output.mode.height());
        let whole = PixelRect {
            x: 0,
            y: 0,
            width,
            height,
        };
        let mut shared = std::mem::take(&mut self.captures.out.shared);
        let deferred = self.defer_same_pictures(index, captures);
        for capture in captures.drain(..) {
            let pointer_of = capture.pointer_of();
            let memory = capture.memory.held();
            match capture.destination {
                Destination::Agent {
                    ticket,
                    target,
                    size,
                    most,
                    ..
                } => match self.agent_area(index, target, size) {
                    Ok((area, window)) => {
                        let area = area.within(most);
                        let part = area.part();
                        // A window awaiting layout had no known output when its mode changed.
                        // Fail as for that output, without making larger memory on the loop.
                        if !memory
                            .as_ref()
                            .is_some_and(|pixels| pixels.holds(bytes_of(part)))
                        {
                            let why = "its output grew: capture it again";
                            self.captures.done.push((ticket, Err(why.to_owned())));
                            self.take_back_memory(memory);
                            continue;
                        }
                        let agent = AgentCopy {
                            ticket,
                            area,
                            window,
                            presented,
                            scale: self.outputs[index].mode.scale().get(),
                            changes: self
                                .captures
                                .watches
                                .watch(self.outputs[index].id, Some(part)),
                        };
                        let given = self.give_copy(index, part, pointer_of, memory);
                        let to = CopiedTo::Agent(agent);
                        self.copy_given(index, given, part, (to, Vec::new()), presented);
                    }
                    Err(why) => {
                        self.captures.done.push((ticket, Err(why)));
                        self.take_back_memory(memory);
                    }
                },
                Destination::Client(frame) => {
                    let buffer = frame.buffer();
                    let copy = self.client_copy(index, whole, pointer_of, ClientEnd::Ext(frame));
                    let keep = copy.copied_before;
                    let spare = share(&mut shared, (whole, pointer_of), memory, copy, buffer);
                    self.reuse_memory(spare, keep);
                }
                Destination::Wlr(frame, WlrBuffer::Shm(buffer)) => {
                    let part = frame.part();
                    let copy = self.client_copy(index, part, pointer_of, ClientEnd::Wlr(frame));
                    let keep = copy.copied_before;
                    let spare = share(&mut shared, (part, pointer_of), memory, copy, buffer);
                    self.reuse_memory(spare, keep);
                }
                Destination::Wlr(frame, WlrBuffer::Dmabuf(dmabuf)) => {
                    self.copy_into_dmabuf(index, (frame, &dmabuf), pointer_of, presented);
                }
                Destination::Nobody(_) => self.take_back_memory(memory),
            }
        }
        for copy in shared.drain(..) {
            let given = self.give_copy(index, copy.part, copy.pointer_of, copy.memory);
            let to = (CopiedTo::Clients(copy.clients), copy.writes);
            self.copy_given(index, given, copy.part, to, presented);
        }
        self.captures.out.shared = shared;
        if !deferred.is_empty() {
            // Inline completions can reconsider pending requests in the middle of
            // this batch. Only let them see duplicates once every copy was submitted.
            self.captures.pending.extend(deferred);
            self.reconsider_waiting_captures();
        }
    }

    /// Set aside requests for a picture this manager already has or is about to
    /// receive, including an earlier request in this batch for the same region.
    fn defer_same_pictures(
        &self,
        index: usize,
        captures: &mut Vec<PendingCapture>,
    ) -> Vec<PendingCapture> {
        let mut deferred = Vec::new();
        let mut at = 0;
        while at < captures.len() {
            let has_it = match &captures[at].destination {
                Destination::Wlr(request, _) if request.with_damage() => {
                    let shown = self.outputs[index].shown_in_copy(captures[at].pointer_of());
                    request.last_picture(self) == Some(shown)
                        || captures[..at].iter().any(|earlier| {
                            matches!(&earlier.destination, Destination::Wlr(other, _)
                                if other.same_region(request))
                        })
                }
                _ => false,
            };
            if has_it {
                let mut capture = captures.remove(at);
                capture.frame = None;
                capture.new_content = true;
                capture.cursor_wait_ends = None;
                deferred.push(capture);
            } else {
                at += 1;
            }
        }
        deferred
    }

    /// Has the GPU copy, for `frame`, output `index`'s last frame into its client's `dmabuf`, imported
    /// for that copy alone: a driver may have each frame given meanwhile wait for whatever uses it
    /// ([ADR-0210](../../../../docs/adr/0210-clients-dmabufs-with-vulkan-imported-while-shown-and-let-go-before-the-frame-that-no-longer-shows-them.md)).
    fn copy_into_dmabuf(
        &mut self,
        index: usize,
        (frame, dmabuf): (WlrFrame, &ClientDmabuf),
        pointer_of: Option<FrameId>,
        presented: RefreshAt,
    ) {
        let mut into = match dmabuf.copy_target(&self.drawing.renderer, self.dmabuf_offer) {
            Ok(into) => into,
            Err(error) => {
                let output = self.outputs[index].id.0;
                tracing::debug!(output, error, "a frame's dmabuf cannot be written");
                return frame.fail();
            }
        };
        let part = frame.part();
        let copy = self.client_copy(index, part, pointer_of, ClientEnd::Wlr(frame));
        let (target, over) = self.outputs[index].image_and_over(pointer_of);
        let given = target.copy_to_dmabuf(&mut self.drawing.renderer, part, over, &mut into);
        let given = given.map(|submission| (submission, CopiedInto::Dmabuf(into)));
        let to = (CopiedTo::Clients(vec![copy]), Vec::new());
        self.copy_given(index, given, part, to, presented);
    }

    /// Gives the GPU a copy of `part` of output `index`'s last frame into the memory the task made,
    /// and over it what was drawn at the pointer for the captures of `pointer_of`.
    fn give_copy(
        &mut self,
        index: usize,
        part: PixelRect,
        pointer_of: Option<FrameId>,
        memory: Option<Readback>,
    ) -> Result<(Submission, CopiedInto), RenderError> {
        let began = Instant::now();
        let mut pixels = memory.ok_or(RenderError::OutOfMemory)?;
        let output = &mut self.outputs[index];
        let (target, over) = output.image_and_over(pointer_of);
        let submission = match target.copy(&mut self.drawing.renderer, part, over, &mut pixels) {
            Ok(submission) => submission,
            Err(error) => {
                self.take_back_memory(Some(pixels));
                return Err(error);
            }
        };
        // What a capture costs the loop, which tests and measurements read.
        tracing::debug!(
            output = output.id.0,
            width = part.width,
            height = part.height,
            took_us = began.elapsed().as_micros(),
            "capture copied"
        );
        Ok((submission, CopiedInto::Memory(pixels)))
    }

    /// Has the task finish `given`, a copy of `part` of output `index`, for `to`, with its writes;
    /// one that the renderer refused fails now.
    fn copy_given(
        &mut self,
        index: usize,
        given: Result<(Submission, CopiedInto), RenderError>,
        part: PixelRect,
        (to, writes): (CopiedTo, Vec<ShmWrite>),
        presented: RefreshAt,
    ) {
        let output = self.outputs[index].id;
        let (submission, into) = match given {
            Ok(given) => given,
            Err(error) => return self.copy_failed(output, to, &error),
        };
        let copy = self.captures.out.number();
        self.captures.out.out.push(CopyOut {
            copy,
            output,
            presented_at: presented.at,
            to,
        });
        self.ask_capture_task(Job::Finish(GivenCopy {
            copy,
            submission,
            into,
            size: (part.width, part.height),
            writes,
        }));
    }

    /// `end`'s share of a copy of `part` of output `index`, made now.
    fn client_copy(
        &mut self,
        index: usize,
        part: PixelRect,
        pointer_of: Option<FrameId>,
        end: ClientEnd,
    ) -> ClientCopy {
        let output = &self.outputs[index];
        let size = (output.mode.width(), output.mode.height());
        let last = match &end {
            ClientEnd::Ext(frame) => self.screencopy.last_copy(frame),
            ClientEnd::Wlr(frame) => self.wlr_copies.last(frame),
        };
        let shown = output.shown_in_copy(pointer_of);
        let wlr = match &end {
            ClientEnd::Ext(_) => None,
            ClientEnd::Wlr(frame) => Some(frame),
        };
        let between = wlr.into_iter();
        let between = between.flat_map(|frame| self.captures.copied_for(frame));
        ClientCopy {
            client: end.client().clone(),
            damage: damage_since(last, between, &shown, size, part),
            copied_before: last.is_some(),
            waiting: Some(end),
            abandoned: Arc::default(),
            copied: LastCopy {
                shown,
                size,
                changes: self.captures.watches.watch(output.id, None),
            },
        }
    }

    /// A copy ended: its agent has its pixels, its clients are told.
    fn copy_ended(&mut self, ended: EndedCopy) {
        let out = &mut self.captures.out.out;
        let Some(at) = out.iter().position(|out| out.copy == ended.copy) else {
            // Failed already.
            if let Ok((_, pixels)) = ended.ended {
                self.take_back_memory(pixels);
            }
            return;
        };
        let CopyOut {
            output,
            presented_at,
            to,
            ..
        } = out.remove(at);
        self.free_images_let_go();
        let (writes, pixels) = match ended.ended {
            Ok(ended) => ended,
            Err(error) => return self.copy_failed(output, to, &error),
        };
        if let Some(index) = self.output_index(output) {
            self.outputs[index].failed_copies.drew();
        }
        match (to, pixels) {
            (CopiedTo::Agent(agent), Some(pixels)) => {
                let frame = CapturedFrame::new(
                    (agent.area, agent.scale),
                    agent.window,
                    agent.presented,
                    pixels,
                );
                let changes = agent.changes;
                self.captures
                    .done
                    .push((agent.ticket, Ok(WatchedFrame { frame, changes })));
            }
            (CopiedTo::Agent(agent), None) => {
                let why = "its pixels were lost".to_owned();
                self.captures.done.push((agent.ticket, Err(why)));
            }
            (CopiedTo::Clients(clients), pixels) => {
                // One that copied before copies again.
                let keep = clients.iter().any(|client| client.copied_before);
                self.reuse_memory(pixels, keep);
                for (index, client) in clients.into_iter().enumerate() {
                    // The GPU writes a dmabuf itself.
                    let written = writes.get(index).is_none_or(|write| write.made);
                    match client.waiting {
                        None => {}
                        Some(ClientEnd::Ext(frame)) if written => {
                            let copied = client.copied;
                            self.screencopy
                                .finish(frame, client.damage, copied, presented_at);
                        }
                        Some(ClientEnd::Wlr(frame)) if written => {
                            let copies = &mut self.wlr_copies;
                            copies.finish(frame, &client.damage, client.copied, presented_at);
                        }
                        Some(end) => end.fail(Failure::Unwritten),
                    }
                }
            }
        }
    }

    /// A copy of output `output`, for `to`, failed for `error`, which is logged at most once in a
    /// while: a renderer that fails every copy fails one a refresh.
    fn copy_failed(&mut self, output: OutputId, to: CopiedTo, error: &RenderError) {
        let now = self.clock.now();
        if let Some(index) = self.output_index(output)
            && let Some(not_logged) = self.outputs[index].failed_copies.failed(now)
        {
            tracing::warn!(
                %error,
                output = output.0,
                failed_since_last_line = not_logged,
                "a capture could not be copied"
            );
        }
        match error {
            RenderError::DeviceLost => self.fail_copy(to, CAPTURE_AGAIN),
            error => self.fail_copy(to, &format!("its frame could not be copied: {error}")),
        }
    }

    /// Tells those `to` goes to that it failed, for `why`: each may ask again.
    fn fail_copy(&mut self, to: CopiedTo, why: &str) {
        match to {
            CopiedTo::Agent(agent) => self.captures.done.push((agent.ticket, Err(why.to_owned()))),
            CopiedTo::Clients(clients) => {
                for client in clients {
                    client.abandoned.abandon();
                    if let Some(end) = client.waiting {
                        end.fail(Failure::ForNow);
                    }
                }
            }
        }
    }
}

/// The bytes of `part`'s pixels.
pub(crate) fn bytes_of(part: PixelRect) -> usize {
    part.width as usize * part.height as usize * 4
}

/// Adds `copy` into `buffer`, of a part, with what shows at the pointer or without, to the one of
/// `shared` that shows the same, or as a new one. Gives back `memory` where that one has some already.
fn share(
    shared: &mut Vec<SharedCopy>,
    (part, pointer_of): (PixelRect, Option<FrameId>),
    memory: Option<Readback>,
    copy: ClientCopy,
    buffer: WlBuffer,
) -> Option<Readback> {
    let write = ShmWrite {
        buffer,
        abandoned: Arc::clone(&copy.abandoned),
        made: false,
    };
    let shows_the_same =
        |shared: &&mut SharedCopy| (shared.part, shared.pointer_of) == (part, pointer_of);
    match shared.iter_mut().find(shows_the_same) {
        Some(shared) => {
            shared.writes.push(write);
            shared.clients.push(copy);
            if shared.memory.is_none() {
                shared.memory = memory;
                return None;
            }
            memory
        }
        None => {
            shared.push(SharedCopy {
                part,
                pointer_of,
                memory,
                writes: vec![write],
                clients: vec![copy],
            });
            None
        }
    }
}
