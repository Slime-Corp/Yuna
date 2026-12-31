//! `ext-image-copy-capture-v1` and `ext-image-capture-source-v1`'s output sources, over Yuna's captures
//! (`capture.rs`) ([the rules](../../../docs/rules/captures-for-clients.md)). `protocol.rs` holds the clients'
//! objects.
//!
//! Every client but a sandboxed one sees the globals. A frame is copied at an output's refresh,
//! never at once, so that a client asking frames again and again costs one copy a refresh at most.
//! A session's frame is the output's newest, at its next refresh, armed if needed, when the output
//! drew since the session's last frame, or for its first; otherwise it waits for a refresh that
//! draws something, so that a recorder waiting costs nothing at rest. Each frame copies the whole
//! output, at its physical size, into the client's `wl_shm` buffer, off the loop, and is ready as soon
//! as it is copied, as the protocol asks, with the time of the boundary it is presented at and what
//! changed since the session's last frame: all of it for the first.
//! A session that asks cursors painted has what shows at the pointer (`at_pointer.rs`), whose changes
//! are news to it. The sessions of a cursor alone are stopped. No window is captured: a toplevel source needs
//! `ext-foreign-toplevel-list-v1`, which Yuna does not offer.

#![expect(
    unsafe_code,
    reason = "a capture's rows written into the client's `wl_shm` pool"
)]

mod protocol;

use std::time::Duration;

use rustc_hash::FxHashMap;
use smithay::wayland::shm::{with_buffer_contents, with_buffer_contents_mut};
use wayland_server::Resource;
use wayland_server::protocol::wl_buffer::WlBuffer;
use yuna_types::{OutputId, PixelRect};
use yuna_wayland::image_capture::{
    CursorSessionRequest, FailureReason, FrameEvent, FrameRequest, ImageCaptureDispatch,
    ManagerRequest, ObjectKind, SessionEvent, SessionRequest, SourceManagerRequest,
};
use yuna_wayland::{ClientId, Display, ObjectHandle, ObjectId};

use crate::drawing::capture::{Destination, Failure};
use crate::drawing::capture_task::Abandoned;
use crate::drawing::captures_out::LastCopy;
use crate::state::State;
pub(crate) use protocol::{FORMATS, FrameAsked, Held, ImageCapture, XRGB8888};
use protocol::{ImageCaptureChange, ImageCaptureView, constraints};
pub use protocol::{MAX_CAPTURE_SESSIONS, MAX_CAPTURE_SESSIONS_PER_CLIENT};

/// The sessions, kept by [`State`].
#[derive(Debug, Default)]
pub(crate) struct Screencopy {
    protocol: ImageCapture,
    /// Each live session's last frame; none before its first.
    last_copies: FxHashMap<ObjectId, LastCopy>,
}

impl Screencopy {
    /// The last frame of `frame`'s session; none before its first.
    pub(crate) fn last_copy(&self, frame: &ClientFrame) -> Option<&LastCopy> {
        self.last_copies.get(&frame.asked.session)
    }

    /// Tells the client that `frame`, whose buffer holds its pixels, is ready, presented at
    /// `presented_at`, `damage` having changed since its session's last frame. That is now `copied`.
    pub(crate) fn finish(
        &mut self,
        frame: ClientFrame,
        damage: Vec<PixelRect>,
        copied: LastCopy,
        presented_at: Duration,
    ) {
        let ready = FrameEvent::Ready {
            damage,
            presented_at,
        };
        let ClientFrame { asked, display } = frame;
        display.send_capture_frame_event(&asked.frame, ready);
        if self.protocol.is_live(&asked.session) {
            self.last_copies.insert(asked.session, copied);
        }
    }

    /// How many objects, and how many last frames, it keeps.
    pub(crate) fn records(&self) -> usize {
        self.protocol.records() + self.last_copies.len()
    }
}

/// A client's `wl_shm` buffer, of a size and a format that hold its frame.
#[derive(Debug, Clone)]
pub(crate) struct ShmBuffer(pub WlBuffer);

/// A client's frame, waiting for its pixels.
#[derive(Debug)]
pub(crate) struct ClientFrame {
    /// Kept whole here: its session tells it no more once destroyed.
    asked: FrameAsked,
    display: Display,
}

impl ClientFrame {
    /// Whether its pixels go to `buffer`.
    pub(crate) fn goes_to(&self, buffer: &ObjectId) -> bool {
        self.asked.buffer == *buffer
    }

    /// Whether its session asks cursors painted.
    pub(crate) fn with_pointer(&self) -> bool {
        self.asked.with_pointer
    }

    /// The client it belongs to, though it left.
    pub(crate) fn client(&self) -> &ClientId {
        &self.asked.client
    }

    /// Its session, which may be gone.
    pub(crate) fn session(&self) -> &ObjectId {
        &self.asked.session
    }

    /// Tells the client its frame failed: as stopped when its output went, as a buffer that does not
    /// fit when it could not take it, as a failure it may retry when the frame could not be drawn or
    /// copied.
    pub(crate) fn fail(self, failure: Failure) {
        let reason = match failure {
            Failure::OutputGone => FailureReason::Stopped,
            Failure::ForNow => FailureReason::Unknown,
            Failure::Unwritten => FailureReason::BufferConstraints,
        };
        let failed = FrameEvent::Failed(reason);
        self.display
            .send_capture_frame_event(&self.asked.frame, failed);
    }
}

impl ImageCaptureView for State {
    type Buffer = ShmBuffer;

    fn output_of(&self, output: &ObjectId) -> Option<OutputId> {
        self.output_of_object(output)
    }

    fn output_size(&self, output: OutputId) -> Option<(u32, u32)> {
        let mode = &self.outputs[self.output_index(output)?].mode;
        Some((mode.width(), mode.height()))
    }

    fn frame_buffer(&self, buffer: &ObjectId, (width, height): (u32, u32)) -> Option<ShmBuffer> {
        let buffer = self.wl_buffer_of(buffer)?;
        let fits = with_buffer_contents(&buffer, |_, _, buffer| {
            u32::try_from(buffer.width) == Ok(width)
                && u32::try_from(buffer.height) == Ok(height)
                && FORMATS.contains(&(buffer.format as u32))
        });
        matches!(fits, Ok(true)).then_some(ShmBuffer(buffer))
    }

    fn frames_held(&self, client: &ClientId, counts: &dyn Fn(&ObjectId) -> bool) -> Held {
        let frames = self.captures.clients(|frame| counts(frame.session()));
        Held::count(client, frames)
    }
}

impl ImageCaptureDispatch for State {
    fn capture_source_manager_request(&mut self, _: &ObjectHandle, request: SourceManagerRequest) {
        self.with_image_capture(|captures, view| {
            captures.handle_source_manager_request(view, request);
            None
        });
    }

    fn capture_manager_request(&mut self, object: &ObjectHandle, request: ManagerRequest) {
        self.with_image_capture(|captures, view| {
            captures.handle_manager_request(view, object, request)
        });
    }

    fn cursor_session_request(&mut self, object: &ObjectHandle, request: CursorSessionRequest) {
        self.with_image_capture(|captures, _| {
            captures.handle_cursor_session_request(object, request)
        });
    }

    fn capture_session_request(&mut self, object: &ObjectHandle, request: SessionRequest) {
        self.with_image_capture(|captures, _| captures.handle_session_request(object, request));
    }

    fn capture_frame_request(&mut self, object: &ObjectHandle, request: FrameRequest) {
        self.with_image_capture(|captures, view| {
            captures.handle_frame_request(view, object, request)
        });
    }

    fn capture_object_destroyed(&mut self, kind: ObjectKind, object: &ObjectId) {
        self.with_image_capture(|captures, _| captures.object_destroyed(kind, object));
    }
}

yuna_wayland::delegate_image_capture!(State);

impl State {
    /// Has the module answer a client, and applies what it changes at once.
    fn with_image_capture(
        &mut self,
        ask: impl FnOnce(&mut ImageCapture, &State) -> Option<ImageCaptureChange<ShmBuffer>>,
    ) {
        // Lent out, so that it can read the rest of the state.
        let mut captures = std::mem::take(&mut self.screencopy.protocol);
        let change = ask(&mut captures, self);
        self.screencopy.protocol = captures;
        if let Some(change) = change {
            self.apply_image_capture(change);
        }
    }

    fn apply_image_capture(&mut self, change: ImageCaptureChange<ShmBuffer>) {
        let display = Display::from_wayland(self.display_handle.clone());
        match change {
            ImageCaptureChange::Refused(error) => self.post(&error),
            ImageCaptureChange::Began {
                session,
                size,
                over,
            } => {
                for event in size.into_iter().flat_map(constraints) {
                    display.send_capture_session_event(&session, event);
                }
                if over && size.is_some() {
                    tracing::debug!("a capture session past the bounds is stopped");
                }
                if over {
                    display.send_capture_session_event(&session, SessionEvent::Stopped);
                }
            }
            ImageCaptureChange::Capture(asked, buffer) => {
                // A later frame waits for new content only while the output drew nothing since the
                // session's last: what it drew meanwhile is the next frame.
                let last = self.screencopy.last_copies.get(&asked.session);
                let last_copied = last.map(|last| last.shown.clone());
                let output = Some(asked.output);
                let frame = ClientFrame { asked, display };
                self.queue_capture(output, last_copied, Destination::Client(frame, buffer));
            }
            ImageCaptureChange::Failed(frame, reason) => {
                if reason == FailureReason::Unknown {
                    tracing::debug!("a frame past the captures' bounds fails");
                }
                display.send_capture_frame_event(&frame, FrameEvent::Failed(reason));
            }
            ImageCaptureChange::FrameGone(gone) => {
                let is_it = |frame: &ClientFrame| frame.asked.frame == gone;
                // Told nothing: it is gone.
                self.take_client_captures(is_it, |_| false);
            }
            ImageCaptureChange::SessionGone(session) => {
                self.screencopy.last_copies.remove(&session);
            }
        }
    }

    /// Tells every session of output `id`, whose size changed, its new buffer constraints: the
    /// frames it asks from then on are of that size.
    pub(crate) fn update_capture_constraints(&mut self, id: OutputId) {
        let Some(size) = self.output_size(id) else {
            return;
        };
        let display = Display::from_wayland(self.display_handle.clone());
        for session in self.screencopy.protocol.sessions_of(id) {
            for event in constraints(size) {
                display.send_capture_session_event(session, event);
            }
        }
    }

    /// Stops every session of output `id`, which is being removed: their waiting frames fail.
    pub(crate) fn stop_capture_sessions(&mut self, id: OutputId) {
        let sessions = self.screencopy.protocol.end_sessions_of(id);
        if sessions.is_empty() {
            return;
        }
        let is_of_them = |frame: &ClientFrame| sessions.contains(frame.session());
        for frame in self.take_client_captures(is_of_them, |_| false) {
            frame.fail(Failure::OutputGone);
        }
        let display = Display::from_wayland(self.display_handle.clone());
        for session in &sessions {
            self.screencopy.last_copies.remove(session);
            display.send_capture_session_event(session, SessionEvent::Stopped);
        }
    }

    /// `buffer`, while its client has it.
    pub(crate) fn wl_buffer_of(&self, buffer: &ObjectId) -> Option<WlBuffer> {
        let raw = buffer.raw()?.clone();
        let buffer = WlBuffer::from_id(&self.display_handle, raw).ok()?;
        buffer.is_alive().then_some(buffer)
    }

    /// Whether `client` may hold one more capture ([`ImageCapture::has_room`]).
    pub(crate) fn may_hold_another_capture(&self, client: &ClientId) -> bool {
        self.screencopy.protocol.has_room(self, client)
    }
}

/// How many bytes are written into a client's buffer at once: its pool is locked meanwhile, which the
/// loop needs to resize it, and the client's stopping to wait waits for as long.
const BAND: usize = 256 * 1024;

/// Copies `pixels`, B, G, R, A rows of `width` × `height`, opaque whatever their alpha says, into the
/// client's `wl_shm` `buffer`, in its format, one of [`FORMATS`], unless the client stops waiting.
/// False when it did, or when the buffer was destroyed, is not `wl_shm`, is smaller, has another format, or its pool
/// no longer holds it: what was written stays.
pub(crate) fn copy_into_shm(
    ShmBuffer(buffer): &ShmBuffer,
    pixels: &[u8],
    (width, height): (u32, u32),
    abandoned: &Abandoned,
) -> bool {
    let row = width as usize * 4;
    if row == 0 {
        return false;
    }
    let rows_at_once = (BAND / row).max(1);
    let rows = &pixels[..pixels.len().min(row * height as usize)];
    let mut bands = rows.chunks(row * rows_at_once).enumerate();
    bands.all(|(band, source)| {
        let write = || {
            // Destroyed though its frame waits, it is no more to be written, its pool still mapped.
            if !buffer.is_alive() {
                return Ok(false);
            }
            with_buffer_contents_mut(buffer, |memory, length, data| {
                let (offset, stride) = (data.offset.max(0) as usize, data.stride.max(0) as usize);
                let fits = data.width as u32 >= width
                    && data.height as u32 >= height
                    && stride >= row
                    && offset + stride * (height as usize).saturating_sub(1) + row <= length;
                if !fits || !FORMATS.contains(&(data.format as u32)) {
                    return false;
                }
                for (y, source) in source.chunks_exact(row).enumerate() {
                    let start = offset + (band * rows_at_once + y) * stride;
                    let pixels = source.as_chunks::<4>().0;
                    // SAFETY: Smithay gives `memory` as the client's pool, `length` bytes long,
                    // mapped while this closure runs, and turns a SIGBUS while it is written into an
                    // error. The row, `row` bytes at `start`, lies within it, checked above for the
                    // last one, and holds `pixels`, each written whatever its alignment. No
                    // reference into the pool is made, so a client writing it meanwhile spoils only
                    // its own buffer.
                    unsafe {
                        let to = memory.add(start).cast::<u32>();
                        // Whole words, several of which the compiler writes at once.
                        for (x, &pixel) in pixels.iter().enumerate() {
                            let opaque = u32::from_le_bytes(pixel) | 0xff00_0000;
                            to.add(x).write_unaligned(opaque.to_le());
                        }
                    }
                }
                true
            })
        };
        matches!(abandoned.unless(write), Some(Ok(true)))
    })
}
