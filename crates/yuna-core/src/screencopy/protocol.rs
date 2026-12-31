//! `ext-image-copy-capture-v1` and the outputs' half of `ext-image-capture-source-v1`, a protocol
//! module in Yuna's own shape ([the rules](../../../../docs/rules/protocol-modules.md)): the sources,
//! the sessions and their frames, until what a frame asks is a capture of the core's.

use rustc_hash::FxHashMap;
use yuna_types::OutputId;
use yuna_wayland::image_capture::{
    CursorSessionError, CursorSessionRequest, FailureReason, FrameError, FrameRequest,
    ManagerError, ManagerRequest, ObjectKind, PAINT_CURSORS, SessionError, SessionEvent,
    SessionRequest, SourceManagerRequest,
};
use yuna_wayland::{ClientId, ObjectHandle, ObjectId, ProtocolError};

/// The most capture sessions one client keeps; past it, a new one is stopped at once
/// ([ADR-0131](../../../../docs/adr/0131-bounds-on-what-a-client-or-an-agent-may-ask.md)). A recorder or
/// grim keeps one.
pub const MAX_CAPTURE_SESSIONS_PER_CLIENT: usize = 4;

/// The most capture sessions all clients keep together: each frame waiting on an output costs
/// a copy of the whole output, about 33 MB at 4K, at each refresh that serves it.
pub const MAX_CAPTURE_SESSIONS: usize = 16;

/// `wl_shm`'s number of `ARGB8888`.
const ARGB8888: u32 = 0;

/// `wl_shm`'s number of `XRGB8888`.
pub(crate) const XRGB8888: u32 = 1;

/// The `wl_shm` formats a client's buffer may have: those every compositor's `wl_shm` takes,
/// and Yuna's offers alone, B, G, R, A in memory, as the renderer gives its pixels.
pub(crate) const FORMATS: [u32; 2] = [ARGB8888, XRGB8888];

/// Read-only view of what the sessions need of the core.
pub(crate) trait ImageCaptureView {
    /// A client's buffer that the core may write a frame into.
    type Buffer;

    /// The output of `output`, a `wl_output`; none for one gone.
    fn output_of(&self, output: &ObjectId) -> Option<OutputId>;

    /// The width and height of `output`, in physical pixels; none for one gone.
    fn output_size(&self, output: OutputId) -> Option<(u32, u32)>;

    /// `buffer`, for a frame of `size`; none if it is gone, is not `wl_shm`, or is of another size or
    /// format than [`FORMATS`].
    fn frame_buffer(&self, buffer: &ObjectId, size: (u32, u32)) -> Option<Self::Buffer>;

    /// The frames that the core has of clients: those of `wlr-screencopy`, those abandoned whose copy
    /// is not over, and those of the sessions for which `counts` is true.
    fn frames_held(&self, client: &ClientId, counts: &dyn Fn(&ObjectId) -> bool) -> Held;
}

/// How many captures are kept.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Held {
    /// Of the client asked about.
    pub by_client: usize,
    /// Of all clients.
    pub in_all: usize,
}

impl Held {
    /// The captures of `owners`, for `client`.
    pub(crate) fn count<'a>(client: &ClientId, owners: impl Iterator<Item = &'a ClientId>) -> Held {
        let mut held = Held::default();
        for owner in owners {
            held.in_all += 1;
            held.by_client += usize::from(owner == client);
        }
        held
    }

    /// Whether the client may keep one more.
    fn leaves_room(self) -> bool {
        self.by_client < MAX_CAPTURE_SESSIONS_PER_CLIENT && self.in_all < MAX_CAPTURE_SESSIONS
    }
}

/// What the core must do for a request handled.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ImageCaptureChange<B> {
    /// End the client with this error.
    Refused(ProtocolError),
    /// Tell a new session what its buffers must be, for an output of `size`, and that it is over if it
    /// is.
    Began {
        session: ObjectId,
        /// None if it has no output.
        size: Option<(u32, u32)>,
        over: bool,
    },
    /// Capture an output, into this buffer.
    Capture(FrameAsked, B),
    /// Tell a frame that it failed.
    Failed(ObjectId, FailureReason),
    /// Forget what a frame that is gone asked.
    FrameGone(ObjectId),
    /// Forget what a session that is gone last copied.
    SessionGone(ObjectId),
}

/// A capture that a frame asks.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct FrameAsked {
    pub frame: ObjectId,
    pub session: ObjectId,
    pub client: ClientId,
    pub output: OutputId,
    /// The buffer's object, which its client may destroy meanwhile.
    pub buffer: ObjectId,
    /// Whether it asks what shows at the pointer.
    pub with_pointer: bool,
}

/// A session, over or not.
#[derive(Debug)]
struct Session {
    with_pointer: bool,
    /// Its one frame, until that one's object goes.
    frame: Option<ObjectId>,
}

/// A session that is not over.
#[derive(Debug)]
struct LiveSession {
    session: ObjectId,
    client: ClientId,
    /// What it shows.
    output: OutputId,
}

#[derive(Debug)]
struct Frame {
    session: ObjectId,
    buffer: Option<ObjectId>,
    captured: bool,
}

/// Every client's sources, sessions and frames, by object. Bounded by the objects alive.
#[derive(Debug, Default)]
pub(crate) struct ImageCapture {
    /// The output of each source; none when it was gone already.
    sources: FxHashMap<ObjectId, Option<OutputId>>,
    /// The cursors' sessions, and whether each gave its session.
    cursor_sessions: FxHashMap<ObjectId, bool>,
    sessions: FxHashMap<ObjectId, Session>,
    /// Those that are not over, [`MAX_CAPTURE_SESSIONS`] at most: a client may keep any number of the
    /// others, which no request looks through.
    live: Vec<LiveSession>,
    frames: FxHashMap<ObjectId, Frame>,
}

/// What a session is told that its buffers must be, for an output of `size`.
pub(crate) fn constraints((width, height): (u32, u32)) -> impl Iterator<Item = SessionEvent> {
    let size = SessionEvent::BufferSize { width, height };
    std::iter::once(size)
        .chain(FORMATS.map(SessionEvent::ShmFormat))
        .chain([SessionEvent::Done])
}

impl ImageCapture {
    pub(crate) fn handle_source_manager_request(
        &mut self,
        view: &impl ImageCaptureView,
        request: SourceManagerRequest,
    ) {
        match request {
            SourceManagerRequest::Destroy => {}
            SourceManagerRequest::CreateSource { id, output } => {
                let output = view.output_of(&output);
                self.sources.insert(id.id().clone(), output);
            }
        }
    }

    pub(crate) fn handle_manager_request<V: ImageCaptureView>(
        &mut self,
        view: &V,
        manager: &ObjectHandle,
        request: ManagerRequest,
    ) -> Option<ImageCaptureChange<V::Buffer>> {
        match request {
            ManagerRequest::Destroy => None,
            ManagerRequest::CreateSession {
                id,
                source,
                options,
            } => {
                if options & !PAINT_CURSORS != 0 {
                    let error = ManagerError::InvalidOption;
                    let why = "an option that the protocol does not name";
                    let error = error.on(manager.id().clone(), why);
                    return Some(ImageCaptureChange::Refused(error));
                }
                let shown = self.sources.get(&source).copied().flatten();
                let shown = shown.and_then(|output| Some((output, view.output_size(output)?)));
                let output = shown.map(|(output, _)| output);
                let output = output.filter(|_| self.has_room(view, id.client()));
                let size = shown.map(|(_, size)| size);
                let with_pointer = options & PAINT_CURSORS != 0;
                Some(self.begin(id.into_handle(), output, size, with_pointer))
            }
            ManagerRequest::CreatePointerCursorSession { id } => {
                self.cursor_sessions.insert(id.id().clone(), false);
                None
            }
        }
    }

    pub(crate) fn handle_cursor_session_request<B>(
        &mut self,
        object: &ObjectHandle,
        request: CursorSessionRequest,
    ) -> Option<ImageCaptureChange<B>> {
        match request {
            CursorSessionRequest::Destroy => None,
            CursorSessionRequest::GetCaptureSession { id } => {
                let given = self.cursor_sessions.get_mut(object.id())?;
                if std::mem::replace(given, true) {
                    let error = CursorSessionError::DuplicateSession;
                    let why = "the cursor's capture session was asked already";
                    let error = error.on(object.id().clone(), why);
                    return Some(ImageCaptureChange::Refused(error));
                }
                // The images of a cursor alone are not captured.
                Some(self.begin(id.into_handle(), None, None, false))
            }
        }
    }

    /// Keeps the new session `session` of `output`, over if it has none, and tells it its `size`.
    fn begin<B>(
        &mut self,
        session: ObjectHandle,
        output: Option<OutputId>,
        size: Option<(u32, u32)>,
        with_pointer: bool,
    ) -> ImageCaptureChange<B> {
        if let Some(output) = output {
            self.live.push(LiveSession {
                session: session.id().clone(),
                client: session.client().clone(),
                output,
            });
        }
        let kept = Session {
            with_pointer,
            frame: None,
        };
        self.sessions.insert(session.id().clone(), kept);
        ImageCaptureChange::Began {
            session: session.id().clone(),
            size,
            over: output.is_none(),
        }
    }

    pub(crate) fn handle_session_request<B>(
        &mut self,
        object: &ObjectHandle,
        request: SessionRequest,
    ) -> Option<ImageCaptureChange<B>> {
        match request {
            SessionRequest::Destroy => None,
            SessionRequest::CreateFrame { id } => {
                let session = self.sessions.get_mut(object.id())?;
                if session.frame.is_some() {
                    let error = SessionError::DuplicateFrame;
                    let why = "a frame was asked before the last one was destroyed";
                    let error = error.on(object.id().clone(), why);
                    return Some(ImageCaptureChange::Refused(error));
                }
                session.frame = Some(id.id().clone());
                let frame = Frame {
                    session: object.id().clone(),
                    buffer: None,
                    captured: false,
                };
                self.frames.insert(id.id().clone(), frame);
                None
            }
        }
    }

    pub(crate) fn handle_frame_request<V: ImageCaptureView>(
        &mut self,
        view: &V,
        object: &ObjectHandle,
        request: FrameRequest,
    ) -> Option<ImageCaptureChange<V::Buffer>> {
        if matches!(request, FrameRequest::Destroy) {
            return None;
        }
        let refuse = |error: FrameError, why| {
            let error = error.on(object.id().clone(), why);
            Some(ImageCaptureChange::Refused(error))
        };
        let frame = self.frames.get_mut(object.id())?;
        if frame.captured {
            return refuse(
                FrameError::AlreadyCaptured,
                "the frame was captured already",
            );
        }
        match request {
            FrameRequest::Destroy => None,
            FrameRequest::AttachBuffer { buffer } => {
                frame.buffer = Some(buffer);
                None
            }
            // Its client's whole buffer is written, whatever it lacks.
            FrameRequest::DamageBuffer {
                x,
                y,
                width,
                height,
            } => {
                if x < 0 || y < 0 || width <= 0 || height <= 0 {
                    let why = "damage has a size, and begins within the buffer";
                    return refuse(FrameError::InvalidBufferDamage, why);
                }
                None
            }
            FrameRequest::Capture => {
                let Some(buffer) = frame.buffer.clone() else {
                    return refuse(FrameError::NoBuffer, "the frame has no buffer");
                };
                frame.captured = true;
                let session = frame.session.clone();
                Some(match self.capture(view, object, session, buffer) {
                    Ok((asked, buffer)) => ImageCaptureChange::Capture(asked, buffer),
                    Err(reason) => ImageCaptureChange::Failed(object.id().clone(), reason),
                })
            }
        }
    }

    /// What `frame`, of session `of`, asks to have in the buffer `into`; or why it cannot.
    fn capture<V: ImageCaptureView>(
        &self,
        view: &V,
        frame: &ObjectHandle,
        of: ObjectId,
        into: ObjectId,
    ) -> Result<(FrameAsked, V::Buffer), FailureReason> {
        let session = self.sessions.get(&of).ok_or(FailureReason::Stopped)?;
        let live = self.live.iter().find(|live| live.session == of);
        let output = live.ok_or(FailureReason::Stopped)?.output;
        let size = view.output_size(output).ok_or(FailureReason::Stopped)?;
        let buffer = view.frame_buffer(&into, size);
        let buffer = buffer.ok_or(FailureReason::BufferConstraints)?;
        // The sessions had their places: the frames alone count, as a session may have abandoned several
        // whose copies are not over.
        if !view.frames_held(frame.client(), &|_| true).leaves_room() {
            return Err(FailureReason::Unknown);
        }
        let asked = FrameAsked {
            frame: frame.id().clone(),
            session: of,
            client: frame.client().clone(),
            output,
            buffer: into,
            with_pointer: session.with_pointer,
        };
        Ok((asked, buffer))
    }

    /// An object is gone, by request or as its client left.
    pub(crate) fn object_destroyed<B>(
        &mut self,
        kind: ObjectKind,
        object: &ObjectId,
    ) -> Option<ImageCaptureChange<B>> {
        match kind {
            ObjectKind::Source => {
                self.sources.remove(object);
                None
            }
            ObjectKind::CursorSession => {
                self.cursor_sessions.remove(object);
                None
            }
            ObjectKind::Session => {
                // Its frame goes on.
                self.sessions.remove(object)?;
                self.live.retain(|live| live.session != *object);
                Some(ImageCaptureChange::SessionGone(object.clone()))
            }
            ObjectKind::Frame => {
                let frame = self.frames.remove(object)?;
                if let Some(session) = self.sessions.get_mut(&frame.session) {
                    session.frame = None;
                }
                let captured = frame.captured;
                captured.then(|| ImageCaptureChange::FrameGone(object.clone()))
            }
        }
    }

    /// Whether `client` may hold one more capture: a session, a `wlr-screencopy` frame waiting or copied,
    /// or a frame of either destroyed before its copy was over, counted together, within
    /// [`MAX_CAPTURE_SESSIONS_PER_CLIENT`] for it and [`MAX_CAPTURE_SESSIONS`] for all clients.
    pub(crate) fn has_room(&self, view: &impl ImageCaptureView, client: &ClientId) -> bool {
        // A frame outlives its session, which counts for it before.
        let is_over = |session: &ObjectId| !self.is_live(session);
        let frames = view.frames_held(client, &is_over);
        let sessions = Held::count(client, self.live.iter().map(|live| &live.client));
        let held = Held {
            by_client: frames.by_client + sessions.by_client,
            in_all: frames.in_all + sessions.in_all,
        };
        held.leaves_room()
    }

    /// Whether `session` is there, and not over.
    pub(crate) fn is_live(&self, session: &ObjectId) -> bool {
        self.live.iter().any(|live| live.session == *session)
    }

    /// The live sessions of `output`, to be told its size.
    pub(crate) fn sessions_of(&self, output: OutputId) -> impl Iterator<Item = &ObjectId> {
        let live = self.live.iter();
        live.filter(move |live| live.output == output)
            .map(|live| &live.session)
    }

    /// Ends the sessions of `output`, which goes: those to tell so.
    pub(crate) fn end_sessions_of(&mut self, output: OutputId) -> Vec<ObjectId> {
        let ended = self.live.extract_if(.., |live| live.output == output);
        ended.map(|live| live.session).collect()
    }

    /// How many objects it keeps a record of.
    pub(crate) fn records(&self) -> usize {
        self.sources.len() + self.cursor_sessions.len() + self.sessions.len() + self.frames.len()
    }
}

#[cfg(test)]
mod tests;
