//! The lockstep client's captures: a copy of the output's next frame through
//! `ext-image-copy-capture-v1`, one asked before each step that draws, as a recorder's, into one
//! `wl_shm` buffer that the whole session shares.

use std::fs::File;
use std::os::fd::AsFd;

use rustix::fs::{MemfdFlags, memfd_create};
use wayland_client::globals::GlobalList;
use wayland_client::protocol::{wl_buffer, wl_output, wl_shm};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_image_capture_source_v1::ExtImageCaptureSourceV1,
    ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
    ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options},
    ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
};

use super::lockstep::Lockstep;

/// A session on the client's output, and its frames.
pub(super) struct Copies {
    session: ExtImageCopyCaptureSessionV1,
    /// The size of the output's image.
    size: (u32, u32),
    /// Whether the session said all that a buffer must be.
    described: bool,
    buffer: Option<wl_buffer::WlBuffer>,
    /// The copy asked and not answered.
    asked: Option<ExtImageCopyCaptureFrameV1>,
}

impl Copies {
    /// Starts a session on the compositor's first output, and makes its buffer.
    pub(super) fn start(
        globals: &GlobalList,
        queue: &mut EventQueue<Lockstep>,
        client: &mut Lockstep,
    ) -> Result<(), String> {
        let qh = queue.handle();
        let missing = |name: &'static str| move |e| format!("the compositor offers no {name}: {e}");
        let output: wl_output::WlOutput =
            globals.bind(&qh, 1..=4, ()).map_err(missing("wl_output"))?;
        let sources: ExtOutputImageCaptureSourceManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .map_err(missing("ext_output_image_capture_source_manager_v1"))?;
        let manager: ExtImageCopyCaptureManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .map_err(missing("ext_image_copy_capture_manager_v1"))?;
        let source = sources.create_source(&output, &qh, ());
        client.copies = Some(Copies {
            session: manager.create_session(&source, Options::empty(), &qh, ()),
            size: (0, 0),
            described: false,
            buffer: None,
            asked: None,
        });
        queue
            .roundtrip(client)
            .map_err(|e| format!("Wayland: {e}"))?;
        let shm = client.shm.clone();
        let copies = client.copies.as_mut().ok_or("no session")?;
        if !copies.described {
            return Err("the session of copies does not say what a buffer must be".to_owned());
        }
        copies.buffer = Some(make_buffer(&shm, copies.size, &qh)?);
        Ok(())
    }

    /// Asks a copy of the next frame. The last must have come: the compositor gives each at the frame
    /// that it was asked for.
    pub(super) fn ask(&mut self, qh: &QueueHandle<Lockstep>) -> Result<(), String> {
        if self.asked.is_some() {
            return Err("the last copy has not come".to_owned());
        }
        let buffer = self.buffer.as_ref().ok_or("no buffer to copy into")?;
        let frame = self.session.create_frame(qh, ());
        frame.attach_buffer(buffer);
        // Whole each time: what changed is found by the compositor, or not, for the same work asked.
        frame.damage_buffer(0, 0, self.size.0 as i32, self.size.1 as i32);
        frame.capture();
        self.asked = Some(frame);
        Ok(())
    }
}

/// A buffer of `size`, in a memfd of its own.
fn make_buffer(
    shm: &wl_shm::WlShm,
    (width, height): (u32, u32),
    qh: &QueueHandle<Lockstep>,
) -> Result<wl_buffer::WlBuffer, String> {
    let too_large = || format!("an output of {width} × {height} is too large");
    let stride = i32::try_from(width).ok().and_then(|w| w.checked_mul(4));
    let stride = stride.ok_or_else(too_large)?;
    let height = i32::try_from(height).map_err(|_| too_large())?;
    let length = stride.checked_mul(height).ok_or_else(too_large)?;
    let fd = memfd_create("yuna-bench-copies", MemfdFlags::CLOEXEC)
        .map_err(|e| format!("memfd: {e}"))?;
    let file = File::from(fd);
    file.set_len(length as u64)
        .map_err(|e| format!("memfd: {e}"))?;
    let pool = shm.create_pool(file.as_fd(), length, qh, ());
    let format = wl_shm::Format::Xrgb8888;
    // No window's: its release, which a copy does not wait for, is nobody's.
    let buffer = pool.create_buffer(0, stride / 4, height, stride, format, qh, u64::MAX);
    pool.destroy();
    Ok(buffer)
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for Lockstep {
    fn event(
        client: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event;
        let Some(copies) = &mut client.copies else {
            return;
        };
        match event {
            Event::BufferSize { width, height } => copies.size = (width, height),
            Event::Done => copies.described = true,
            Event::Stopped => client.error = Some("the session of copies was stopped".to_owned()),
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for Lockstep {
    fn event(
        client: &mut Self,
        frame: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_frame_v1::Event;
        match event {
            Event::Ready => client.counts.copies += 1,
            Event::Failed {
                reason: WEnum::Value(reason),
            } => client.error = Some(format!("a copy failed: {reason:?}")),
            Event::Failed { .. } => client.error = Some("a copy failed".to_owned()),
            _ => return,
        }
        frame.destroy();
        if let Some(copies) = &mut client.copies {
            copies.asked = None;
        }
    }
}

delegate_noop!(Lockstep: ignore wl_output::WlOutput);
delegate_noop!(Lockstep: ignore ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(Lockstep: ignore ExtImageCaptureSourceV1);
delegate_noop!(Lockstep: ignore ExtImageCopyCaptureManagerV1);
