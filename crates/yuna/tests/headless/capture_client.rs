//! A client that captures outputs through `ext-image-copy-capture-v1`, for tests: it binds every
//! `wl_output` by name, makes a source of one and a session on it, and captures frames into
//! `wl_shm` buffers it reads back, recording every event the protocol sends.
//!
//! A [`CaptureClient`] is a test [`Client`] with these objects on an event queue of their own,
//! over the same connection, as `input_client.rs` does.

use std::fs::File;
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;
use std::time::Duration;

use rustix::fs::{MemfdFlags, memfd_create};
use wayland_client::protocol::{
    wl_buffer, wl_output, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool,
};
use wayland_client::{Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_image_capture_source_v1, ext_output_image_capture_source_manager_v1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_cursor_session_v1, ext_image_copy_capture_frame_v1,
    ext_image_copy_capture_manager_v1, ext_image_copy_capture_session_v1,
};
use yuna_core::Compositor;

use crate::client::Client;

pub use ext_image_copy_capture_frame_v1::FailureReason;
pub use ext_image_copy_capture_manager_v1::Options;
pub use wl_shm::Format;

/// What a session was told.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct SessionEvents {
    pub buffer_size: Option<(u32, u32)>,
    pub formats: Vec<Format>,
    pub done: u32,
    pub stopped: bool,
}

/// What a frame was told.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct FrameEvents {
    pub damage: Vec<(i32, i32, i32, i32)>,
    pub presented: Option<Duration>,
    pub ready: bool,
    pub failed: Option<FailureReason>,
}

/// A frame asked, its buffer's memory beside it.
struct CaptureFrame {
    frame: ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1,
    buffer: wl_buffer::WlBuffer,
    file: File,
    stride: u32,
    offset: u32,
    events: FrameEvents,
}

/// A test client that captures outputs.
pub struct CaptureClient {
    /// Its windows' side.
    pub client: Client,
    queue: EventQueue<CaptureState>,
    pub state: CaptureState,
}

/// What the client's capture objects hold and received.
#[derive(Default)]
pub struct CaptureState {
    shm: Option<wl_shm::WlShm>,
    sources:
        Option<ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1>,
    manager: Option<ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1>,
    /// Every `wl_output`, with the name it gave.
    outputs: Vec<(wl_output::WlOutput, Option<String>)>,
    /// The seat's registry and name, bound by the tests of a cursor's sessions alone.
    seat: Option<(wl_registry::WlRegistry, u32)>,
    sessions: Vec<(
        ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
        SessionEvents,
    )>,
    frames: Vec<CaptureFrame>,
}

impl CaptureClient {
    /// Connects a client and binds the capture globals; panics when one is missing.
    pub fn connect(compositor: &mut Compositor) -> CaptureClient {
        let client = Client::connect(compositor);
        CaptureClient::bind_capture(client, compositor)
    }

    fn bind_capture(client: Client, compositor: &mut Compositor) -> CaptureClient {
        let queue = client.connection().new_event_queue();
        client
            .connection()
            .display()
            .get_registry(&queue.handle(), ());
        let mut capture = CaptureClient {
            client,
            queue,
            state: CaptureState::default(),
        };
        // The globals, then the outputs' names.
        capture.roundtrip(compositor);
        capture.roundtrip(compositor);
        assert!(
            capture.state.shm.is_some()
                && capture.state.sources.is_some()
                && capture.state.manager.is_some(),
            "a capture global is missing"
        );
        capture
    }

    /// A roundtrip of the client, then the capture events it read.
    pub fn roundtrip(&mut self, compositor: &mut Compositor) {
        self.client.roundtrip(compositor);
        self.queue
            .dispatch_pending(&mut self.state)
            .expect("the capture events are read");
    }

    /// Makes a source of the output named `name` (`HEADLESS-<id>`) and a session on it;
    /// returns the session's index.
    pub fn start_session(&mut self, name: &str) -> usize {
        self.start_session_with(name, Options::empty())
    }

    /// As [`CaptureClient::start_session`], its frames with what `options` ask.
    pub fn start_session_with(&mut self, name: &str, options: Options) -> usize {
        let qh = self.queue.handle();
        let source = self.source(name);
        let state = &mut self.state;
        let index = state.sessions.len();
        let session = state
            .manager
            .as_ref()
            .expect("the capture manager")
            .create_session(&source, options, &qh, index);
        state.sessions.push((session, SessionEvents::default()));
        index
    }

    /// Makes a source of the output named `name`.
    fn source(&self, name: &str) -> ext_image_capture_source_v1::ExtImageCaptureSourceV1 {
        let mut outputs = self.state.outputs.iter();
        let (output, _) = outputs
            .find(|(_, given)| given.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no wl_output named {name}"));
        let sources = self.state.sources.as_ref().expect("the source manager");
        sources.create_source(output, &self.queue.handle(), ())
    }

    /// Asks `count` sessions of the images of the cursor alone, on the output named `name`, of one cursor
    /// session, which has one; returns the first's index. The seat has a pointer.
    pub fn start_cursor_sessions(&mut self, name: &str, count: usize) -> usize {
        let qh = self.queue.handle();
        let source = self.source(name);
        let (registry, seat) = self.state.seat.as_ref().expect("a seat");
        let seat: wl_seat::WlSeat = registry.bind(*seat, 1, &qh, ());
        let pointer = seat.get_pointer(&qh, ());
        let manager = self.state.manager.as_ref().expect("the capture manager");
        let cursor = manager.create_pointer_cursor_session(&source, &pointer, &qh, ());
        let first = self.state.sessions.len();
        for index in first..first + count {
            let session = cursor.get_capture_session(&qh, index);
            self.state
                .sessions
                .push((session, SessionEvents::default()));
        }
        first
    }

    pub fn session(&self, index: usize) -> &SessionEvents {
        &self.state.sessions[index].1
    }

    /// Asks a frame of session `session` into a new buffer of `width` × `height` pixels of
    /// `format`, damaged whole; returns the frame's index.
    pub fn capture(&mut self, session: usize, format: Format, width: u32, height: u32) -> usize {
        self.capture_into(session, format, (width, height), width * 4, 0)
    }

    /// Asks a frame of session `session` into a new buffer of `width` × `height` pixels of
    /// `format`, `stride` bytes a row, starting `offset` bytes into its pool; returns the
    /// frame's index.
    pub fn capture_into(
        &mut self,
        session: usize,
        format: Format,
        size: (u32, u32),
        stride: u32,
        offset: u32,
    ) -> usize {
        let frame = self.attach(session, format, size, stride, offset);
        self.request_capture(frame);
        frame
    }

    /// Prepares a frame without asking the compositor to copy yet.
    pub fn attach(
        &mut self,
        session: usize,
        format: Format,
        (width, height): (u32, u32),
        stride: u32,
        offset: u32,
    ) -> usize {
        let qh = self.queue.handle();
        let state = &mut self.state;
        let size = offset + stride * height;
        let fd = memfd_create("yuna-test-capture", MemfdFlags::CLOEXEC).expect("a memfd");
        let file = File::from(fd);
        file.set_len(u64::from(size))
            .expect("the memfd takes its size");
        let shm = state.shm.as_ref().expect("wl_shm");
        let pool = shm.create_pool(file.as_fd(), size as i32, &qh, ());
        let buffer = pool.create_buffer(
            offset as i32,
            width as i32,
            height as i32,
            stride as i32,
            format,
            &qh,
            (),
        );
        pool.destroy();
        let index = state.frames.len();
        let frame = state.sessions[session].0.create_frame(&qh, index);
        frame.attach_buffer(&buffer);
        frame.damage_buffer(0, 0, width as i32, height as i32);
        state.frames.push(CaptureFrame {
            frame,
            buffer,
            file,
            stride,
            offset,
            events: FrameEvents::default(),
        });
        index
    }

    pub fn request_capture(&mut self, index: usize) {
        self.state.frames[index].frame.capture();
    }

    /// Frame `index`'s object, for what the protocol does not allow.
    pub fn frame_object(
        &self,
        index: usize,
    ) -> &ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1 {
        &self.state.frames[index].frame
    }

    /// Asks a session of the output named `name` with option bits of any kind.
    pub fn start_session_with_bits(&mut self, name: &str, bits: u32) -> usize {
        self.start_session_with(name, Options::from_bits_retain(bits))
    }

    /// Makes a frame of session `session` without a buffer, whose events are not kept: none may come.
    pub fn frame_alone(
        &self,
        session: usize,
    ) -> ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1 {
        let session = &self.state.sessions[session].0;
        session.create_frame(&self.queue.handle(), usize::MAX)
    }

    /// Destroys session `index`, which leaves its frames.
    pub fn destroy_session(&mut self, index: usize) {
        self.state.sessions[index].0.destroy();
    }

    pub fn frame(&self, index: usize) -> &FrameEvents {
        &self.state.frames[index].events
    }

    /// Destroys frame `index`, as a client does once it is ready, before it asks the next.
    pub fn destroy_frame(&mut self, index: usize) {
        self.state.frames[index].frame.destroy();
    }

    pub fn destroy_buffer(&mut self, index: usize) {
        self.state.frames[index].buffer.destroy();
    }

    /// The four bytes of pixel (`x`, `y`) of frame `index`'s buffer, in memory order.
    pub fn pixel(&self, index: usize, x: u32, y: u32) -> [u8; 4] {
        let frame = &self.state.frames[index];
        let mut bytes = [0; 4];
        frame
            .file
            .read_exact_at(
                &mut bytes,
                u64::from(frame.offset + y * frame.stride + x * 4),
            )
            .expect("the buffer is read");
        bytes
    }

    /// The first `width` × `height` pixels of frame `index`'s buffer, four bytes each in memory
    /// order, row by row from the top, without the padding a longer stride leaves.
    pub fn image(&self, index: usize, width: u32, height: u32) -> Vec<u8> {
        let frame = &self.state.frames[index];
        let row_bytes = width as usize * 4;
        let mut image = vec![0; row_bytes * height as usize];
        for (y, row) in (0..height).zip(image.chunks_exact_mut(row_bytes)) {
            frame
                .file
                .read_exact_at(row, u64::from(frame.offset + y * frame.stride))
                .expect("the buffer is read");
        }
        image
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for CaptureState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &wayland_client::Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        match interface.as_str() {
            "wl_seat" => state.seat = Some((registry.clone(), name)),
            "wl_shm" => state.shm = Some(registry.bind(name, 1, qh, ())),
            "wl_output" => {
                let index = state.outputs.len();
                state
                    .outputs
                    .push((registry.bind(name, version.min(4), qh, index), None));
            }
            "ext_output_image_capture_source_manager_v1" => {
                state.sources = Some(registry.bind(name, 1, qh, ()))
            }
            "ext_image_copy_capture_manager_v1" => {
                state.manager = Some(registry.bind(name, 1, qh, ()))
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, usize> for CaptureState {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        index: &usize,
        _: &wayland_client::Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            state.outputs[*index].1 = Some(name);
        }
    }
}

impl Dispatch<ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1, usize>
    for CaptureState
{
    fn event(
        state: &mut Self,
        _: &ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        index: &usize,
        _: &wayland_client::Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event;
        let events = &mut state.sessions[*index].1;
        match event {
            Event::BufferSize { width, height } => events.buffer_size = Some((width, height)),
            Event::ShmFormat {
                format: WEnum::Value(format),
            } => events.formats.push(format),
            Event::Done => events.done += 1,
            Event::Stopped => events.stopped = true,
            _ => {}
        }
    }
}

impl Dispatch<ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1, usize> for CaptureState {
    fn event(
        state: &mut Self,
        _: &ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        index: &usize,
        _: &wayland_client::Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_frame_v1::Event;
        let events = &mut state.frames[*index].events;
        match event {
            Event::Damage {
                x,
                y,
                width,
                height,
            } => events.damage.push((x, y, width, height)),
            Event::PresentationTime {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
            } => {
                let seconds = u64::from(tv_sec_hi) << 32 | u64::from(tv_sec_lo);
                events.presented = Some(Duration::new(seconds, tv_nsec));
            }
            Event::Ready => events.ready = true,
            Event::Failed {
                reason: WEnum::Value(reason),
            } => events.failed = Some(reason),
            _ => {}
        }
    }
}

delegate_noop!(CaptureState: ignore wl_shm::WlShm);
delegate_noop!(CaptureState: ignore wl_seat::WlSeat);
delegate_noop!(CaptureState: ignore wl_pointer::WlPointer);
delegate_noop!(CaptureState: ignore ext_image_copy_capture_cursor_session_v1::ExtImageCopyCaptureCursorSessionV1);
delegate_noop!(CaptureState: ignore wl_shm_pool::WlShmPool);
delegate_noop!(CaptureState: ignore wl_buffer::WlBuffer);
delegate_noop!(CaptureState: ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(CaptureState: ext_image_capture_source_v1::ExtImageCaptureSourceV1);
delegate_noop!(CaptureState: ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1);
