//! `ext-image-copy-capture-v1` and `ext-image-capture-source-v1`'s output sources, on Smithay's
//! modules: a thin layer over Yuna's captures (`capture.rs`)
//! ([ADR-0038](../../../docs/adr/0038-captures-coordinates-windows-and-wayland.md)).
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
//! `ext-foreign-toplevel-list-v1`, which Yuna does not offer. The manager of outputs' sources is Yuna's own.

#![expect(
    unsafe_code,
    reason = "a capture's rows written into the client's `wl_shm` pool"
)]

use std::time::Duration;

use smithay::utils::{Buffer, Rectangle, Transform};
use smithay::wayland::image_capture_source::{
    ImageCaptureSource, ImageCaptureSourceData, ImageCaptureSourceHandler, ImageCaptureSourceState,
};
use smithay::wayland::image_copy_capture::{
    BufferConstraints, CaptureFailureReason, Frame, FrameRef, ImageCopyCaptureHandler,
    ImageCopyCaptureState, Session, SessionRef,
};
use smithay::wayland::shm::with_buffer_contents_mut;
use wayland_protocols::ext::image_capture_source::v1::server::ext_output_image_capture_source_manager_v1::{
    self, ExtOutputImageCaptureSourceManagerV1,
};
use wayland_server::protocol::wl_buffer::WlBuffer;
use wayland_server::protocol::wl_shm::Format;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};
use yuna_types::{OutputId, PixelRect};

use crate::OutputMode;
use crate::drawing::capture::{Destination, Failure};
use crate::drawing::capture_task::Abandoned;
use crate::drawing::captures_out::{ClientEnd, LastCopy};
use crate::output::to_i32;
use crate::security_context::is_trusted;
use crate::state::State;
use wayland_server::backend::ClientId;

/// The most capture sessions one client keeps; past it, a new one is stopped at once
/// ([ADR-0131](../../../docs/adr/0131-bounds-on-what-a-client-or-an-agent-may-ask.md)). A recorder or
/// grim keeps one.
pub const MAX_CAPTURE_SESSIONS_PER_CLIENT: usize = 4;

/// The most capture sessions all clients keep together: each frame waiting on an output costs
/// a copy of the whole output, about 33 MB at 4K, at each refresh that serves it.
pub const MAX_CAPTURE_SESSIONS: usize = 16;

/// The `wl_shm` formats a client's buffer may have: those every compositor's `wl_shm` takes,
/// and Yuna's offers alone, B, G, R, A in memory, as the renderer gives its pixels.
pub(crate) const FORMATS: [Format; 2] = [Format::Argb8888, Format::Xrgb8888];

/// The three protocol states, kept by [`State`].
pub(crate) struct ScreencopyState {
    _sources: ImageCaptureSourceState,
    copy: ImageCopyCaptureState,
    /// Each live session, its output, and its last frame; none before its first.
    sessions: Vec<(Session, OutputId, Option<LastCopy>)>,
}

impl ScreencopyState {
    /// Announces the globals to every client but the sandboxed ones.
    pub(crate) fn new(display: &wayland_server::DisplayHandle) -> ScreencopyState {
        display.create_global::<State, ExtOutputImageCaptureSourceManagerV1, _>(1, SourceGlobal);
        ScreencopyState {
            _sources: ImageCaptureSourceState::new(),
            copy: ImageCopyCaptureState::new_with_filter::<State, _>(display, is_trusted),
            sessions: Vec::new(),
        }
    }

    /// Forgets the sessions their clients destroyed.
    pub(crate) fn cleanup(&mut self) {
        self.copy.cleanup();
    }

    /// The last frame of `frame`'s session; none before its first.
    pub(crate) fn last_copy(&self, frame: &ClientFrame) -> Option<&LastCopy> {
        let mut sessions = self.sessions.iter();
        let (_, _, last) = sessions.find(|(session, _, _)| **session == frame.session)?;
        last.as_ref()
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
        let ClientFrame { frame, session, .. } = frame;
        let damage = damage.into_iter().map(in_a_buffer).collect();
        frame.success(Transform::Normal, Some(damage), presented_at);
        let mut sessions = self.sessions.iter_mut();
        if let Some((_, _, last)) = sessions.find(|(kept, _, _)| **kept == session) {
            *last = Some(copied);
        }
    }
}

/// `rect` as Smithay tells damage.
fn in_a_buffer(rect: PixelRect) -> Rectangle<i32, Buffer> {
    Rectangle::new(
        (to_i32(rect.x), to_i32(rect.y)).into(),
        (to_i32(rect.width), to_i32(rect.height)).into(),
    )
}

/// The output a source shows, recorded when the source is made.
struct SourceOutput(OutputId);

fn source_output(source: &ImageCaptureSource) -> Option<OutputId> {
    source
        .user_data()
        .get::<SourceOutput>()
        .map(|output| output.0)
}

/// A client's frame, waiting for its pixels.
#[derive(Debug)]
pub(crate) struct ClientFrame {
    frame: Frame,
    session: SessionRef,
    /// Kept here: the session tells it no more once destroyed.
    client: ClientId,
}

impl ClientFrame {
    pub(crate) fn buffer(&self) -> WlBuffer {
        self.frame.buffer()
    }

    /// Whether its session asks cursors painted.
    pub(crate) fn with_pointer(&self) -> bool {
        self.session.draw_cursor()
    }

    /// The client it belongs to, though it left.
    pub(crate) fn client(&self) -> &ClientId {
        &self.client
    }

    /// Tells the client its frame failed: as stopped when its output went, as a buffer that does not
    /// fit when it could not take it, as a failure it may retry when the frame could not be drawn or
    /// copied.
    pub(crate) fn fail(self, failure: Failure) {
        self.frame.fail(match failure {
            Failure::OutputGone => CaptureFailureReason::Stopped,
            Failure::ForNow => CaptureFailureReason::Unknown,
            Failure::Unwritten => CaptureFailureReason::BufferConstraints,
        });
    }
}

impl State {
    /// Tells every session of output `id`, whose size changed, its new buffer constraints: the
    /// frames it asks from then on are of that size.
    pub(crate) fn update_capture_constraints(&mut self, id: OutputId) {
        let Some(index) = self.output_index(id) else {
            return;
        };
        let constraints = buffer_constraints(&self.outputs[index].mode);
        for (session, output, _) in &self.screencopy.sessions {
            if *output == id {
                session.update_constraints(constraints.clone());
            }
        }
    }

    /// Stops every session of output `id`, which is being removed: their waiting frames fail.
    pub(crate) fn stop_capture_sessions(&mut self, id: OutputId) {
        let sessions = &self.screencopy.sessions;
        let stopped = |frame: &ClientFrame| {
            let mut sessions = sessions.iter();
            sessions.any(|(session, output, _)| *output == id && **session == frame.session)
        };
        let copied = self
            .captures
            .abandon(|end| matches!(end, ClientEnd::Ext(frame) if stopped(frame)));
        for frame in copied {
            frame.fail(Failure::OutputGone);
        }
        // Dropping a session sends `stopped` and fails its frame.
        self.screencopy
            .sessions
            .retain(|(_, output, _)| *output != id);
    }
}

/// What a session's buffers must be for an output of `mode`: its physical size, in one of
/// [`FORMATS`].
fn buffer_constraints(mode: &OutputMode) -> BufferConstraints {
    BufferConstraints {
        size: (to_i32(mode.width()), to_i32(mode.height())).into(),
        shm: FORMATS.to_vec(),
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
    buffer: &WlBuffer,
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
                if !fits || !FORMATS.contains(&data.format) {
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

impl State {
    /// Whether `client` may hold one more capture: an `ext-image-copy-capture-v1` session, a
    /// `wlr-screencopy` frame waiting or copied, or a frame of either destroyed before its copy was
    /// over, counted together, within
    /// [`MAX_CAPTURE_SESSIONS_PER_CLIENT`] for it and [`MAX_CAPTURE_SESSIONS`] for all clients.
    pub(crate) fn may_hold_another_capture(&self, client: &ClientId) -> bool {
        self.has_capture_room(client, &self.screencopy.sessions)
    }

    /// Count sessions when reserving a place, actual frames alone when using one. A session
    /// may have abandoned several copies and may be competing with other live sessions.
    fn has_capture_room(
        &self,
        client: &ClientId,
        sessions: &[(Session, OutputId, Option<LastCopy>)],
    ) -> bool {
        // A frame outlives its session, which counts for it before.
        let is_over = |frame: &ClientFrame| {
            let mut kept = sessions.iter();
            !kept.any(|(session, _, _)| *session == frame.session)
        };
        let of_sessions = sessions.iter().map(|(session, _, _)| session.client());
        let mut all = 0;
        let mut of_client = 0;
        let frames = self.captures.clients(is_over);
        for owner in of_sessions
            .map(|owner| owner.map(|owner| owner.id()))
            .chain(frames.map(|owner| Some(owner.clone())))
        {
            all += 1;
            if owner.as_ref() == Some(client) {
                of_client += 1;
            }
        }
        of_client < MAX_CAPTURE_SESSIONS_PER_CLIENT && all < MAX_CAPTURE_SESSIONS
    }
}

impl ImageCaptureSourceHandler for State {}

/// The global's data.
pub(crate) struct SourceGlobal;

impl GlobalDispatch<ExtOutputImageCaptureSourceManagerV1, SourceGlobal> for State {
    fn bind(
        _: &mut State,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtOutputImageCaptureSourceManagerV1>,
        _: &SourceGlobal,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _: &SourceGlobal) -> bool {
        is_trusted(&client)
    }
}

/// The sources of outputs: Yuna's own, as Smithay's reads the output of its own `wl_output`; the sources
/// themselves stay Smithay's, whose sessions read them.
impl Dispatch<ExtOutputImageCaptureSourceManagerV1, ()> for State {
    fn request(
        state: &mut State,
        _: &Client,
        _: &ExtOutputImageCaptureSourceManagerV1,
        request: ext_output_image_capture_source_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        use ext_output_image_capture_source_manager_v1::Request;
        let Request::CreateSource { source, output } = request else {
            return;
        };
        let made = ImageCaptureSource::new();
        let output = yuna_wayland::ObjectId::from_raw(output.id());
        // One of an output gone shows none: its sessions are stopped.
        if let Some(output) = state.output_of_object(&output) {
            made.user_data().insert_if_missing(|| SourceOutput(output));
        }
        let data = ImageCaptureSourceData {
            source: made.clone(),
        };
        made.add_instance(&data_init.init(source, data));
    }
}

impl ImageCopyCaptureHandler for State {
    fn image_copy_capture_state(&mut self) -> &mut ImageCopyCaptureState {
        &mut self.screencopy.copy
    }

    /// The output's physical size and the formats above; none for a source whose output went,
    /// which stops the session.
    fn capture_constraints(&mut self, source: &ImageCaptureSource) -> Option<BufferConstraints> {
        let index = source_output(source).and_then(|id| self.output_index(id))?;
        Some(buffer_constraints(&self.outputs[index].mode))
    }

    /// Keeps a session of an output, within the bounds; drops any other, which stops it. The output
    /// is there: Smithay stops the session of one gone, which has no constraints.
    fn new_session(&mut self, session: Session) {
        let Some(output) = source_output(&session.source()) else {
            return;
        };
        let Some(client) = session.client() else {
            return;
        };
        if !self.may_hold_another_capture(&client.id()) {
            tracing::debug!("a capture session past the bounds is stopped");
            return;
        }
        self.screencopy.sessions.push((session, output, None));
    }

    fn frame(&mut self, session: &SessionRef, frame: Frame) {
        // A buffer destroyed after attach_buffer but before capture had no wait to cancel.
        if !frame.buffer().is_alive() {
            frame.fail(CaptureFailureReason::BufferConstraints);
            return;
        }
        let mut sessions = self.screencopy.sessions.iter();
        let Some((_, output, last)) = sessions.find(|(kept, _, _)| *kept == *session) else {
            frame.fail(CaptureFailureReason::Stopped);
            return;
        };
        // A later frame waits for new content only while the output drew nothing since the
        // session's last: what it drew meanwhile is the next frame.
        let (output, last_copied) = (*output, last.as_ref().map(|last| last.shown.clone()));
        let Some(client) = session.client() else {
            return;
        };
        let frame = ClientFrame {
            frame,
            session: session.clone(),
            client: client.id(),
        };
        if !self.has_capture_room(&frame.client, &[]) {
            tracing::debug!(output = output.0, "a frame past the captures' bounds fails");
            frame.fail(Failure::ForNow);
            return;
        }
        self.queue_capture(Some(output), last_copied, Destination::Client(frame));
    }

    fn frame_aborted(&mut self, aborted: FrameRef) {
        self.forget_client_captures(
            |waiting| matches!(waiting, Destination::Client(waiting) if waiting.frame == aborted),
        );
        self.captures
            .abandon(|copied| matches!(copied, ClientEnd::Ext(copied) if copied.frame == aborted));
    }

    fn session_destroyed(&mut self, destroyed: SessionRef) {
        self.screencopy
            .sessions
            .retain(|(session, _, _)| *session != destroyed);
    }
}
