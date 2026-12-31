//! `wlr-screencopy-unstable-v1`, version 3, Yuna's own handler on wayland-server: the capture
//! protocol uwui's `wayland.py` and older tools speak, beside `ext-image-copy-capture-v1`
//! (`screencopy.rs`), on the same captures (`capture.rs`)
//! ([ADR-0089](../../../docs/adr/0089-yuna-for-the-owners-other-projects.md),
//! [ADR-0038](../../../docs/adr/0038-captures-coordinates-windows-and-wayland.md)).
//!
//! Every client but a sandboxed one sees the global. A frame is one copy of an output, whole or a
//! region of it in its logical coordinates, cut to the output, at its physical size, into a
//! `wl_shm` buffer of `XRGB8888` or `ARGB8888`, or a dmabuf of `XRGB8888` where the renderer copies
//! into one, with what shows at the pointer if `overlay_cursor` asks it (`at_pointer.rs`). `copy` takes the output's newest
//! frame, at its next refresh, armed if needed, as an `ext-image-copy-capture-v1` session's first
//! frame does. `copy_with_damage` takes a frame the manager object has not copied yet: as `copy` does if
//! the output drew since that manager's last copy of this region, or for its first; otherwise at the next
//! refresh that draws something, so that a client waiting costs nothing at rest. Whatever the
//! region, any change of the output answers: uwui's tools ask one pixel to know that a frame came.
//! The damage told is what changed in what the frame shows since that manager's last copy, which may
//! be nothing. `ready` gives the time the frame is presented at, on `CLOCK_MONOTONIC`, as
//! `wp_presentation` does.
//!
//! A frame waiting or being copied counts among the captures a client may keep
//! ([`MAX_CAPTURE_SESSIONS_PER_CLIENT`](crate::MAX_CAPTURE_SESSIONS_PER_CLIENT)) and all clients
//! together ([`MAX_CAPTURE_SESSIONS`](crate::MAX_CAPTURE_SESSIONS)); one past them fails at
//! once. A buffer of the wrong size or format, or a second copy of one frame, is the client's
//! protocol error, as the protocol says; a dmabuf the renderer cannot write fails its frame, and is
//! let go at once.

use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use drm_fourcc::DrmFourcc;
use smithay::backend::allocator::Buffer;
use smithay::wayland::dmabuf::get_dmabuf;
use smithay::wayland::shm::with_buffer_contents;
use wayland_protocols_wlr::screencopy::v1::server::{
    zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::{self, ZwlrScreencopyManagerV1},
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::protocol::wl_buffer::WlBuffer;
use wayland_server::protocol::wl_output::WlOutput;
use wayland_server::protocol::wl_shm::Format;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};
use yuna_types::{OutputId, PixelRect, Rect};

use crate::dmabuf::ClientDmabuf;
use crate::drawing::at_pointer::Shown;
use crate::drawing::capture::{Destination, physical_area};
use crate::drawing::captures_out::{ClientEnd, LastCopy};
use crate::output::to_i32;
use crate::screencopy::FORMATS;
use crate::security_context::is_trusted;
use crate::state::State;

/// The version Yuna offers: the protocol's last.
const VERSION: u32 = 3;

/// The format each frame's `buffer` event names; [`FORMATS`] are taken.
const OFFERED_FORMAT: Format = Format::Xrgb8888;

/// The one format of the dmabufs frames are copied into: the outputs' own.
const DMABUF_FORMAT: DrmFourcc = DrmFourcc::Xrgb8888;

/// The most last copies kept, all managers together: each is looked at with every frame drawn. Past
/// them the oldest is forgotten, and its manager's next copy is as its first.
const MAX_LAST_COPIES: usize = 64;

/// The global's data.
pub(crate) struct ManagerGlobal;

/// Creates the global.
pub(crate) fn manager_global(display: &DisplayHandle) {
    display.create_global::<State, ZwlrScreencopyManagerV1, _>(VERSION, ManagerGlobal);
}

/// A manager object, for as long as it or a frame of its lives.
#[derive(Debug)]
pub(crate) struct Manager;

/// Each manager's last successful copy of each region, up to [`MAX_LAST_COPIES`].
#[derive(Debug, Default)]
pub(crate) struct WlrCopies(Vec<RegionCopy>);

#[derive(Debug)]
struct RegionCopy {
    manager: Weak<Manager>,
    output: OutputId,
    part: PixelRect,
    with_pointer: bool,
    copied: LastCopy,
}

impl RegionCopy {
    fn matches(&self, frame: &WlrFrame) -> bool {
        self.output == frame.output
            && self.part == frame.part
            && self.with_pointer == frame.with_pointer
            && self.manager.as_ptr() == Arc::as_ptr(&frame.manager)
    }
}

impl WlrCopies {
    pub(crate) fn last(&self, frame: &WlrFrame) -> Option<&LastCopy> {
        self.0
            .iter()
            .find(|copy| copy.matches(frame))
            .map(|copy| &copy.copied)
    }

    /// Tells the client that `frame`, whose buffer holds its pixels, is ready, presented at
    /// `presented_at`, `damage` having changed since its manager's last copy. That is now `copied`.
    pub(crate) fn finish(
        &mut self,
        frame: WlrFrame,
        damage: &[PixelRect],
        copied: LastCopy,
        presented_at: Duration,
    ) {
        self.0
            .retain(|copy| copy.manager.strong_count() > 0 && !copy.matches(&frame));
        if self.0.len() >= MAX_LAST_COPIES {
            self.0.remove(0);
        }
        self.0.push(RegionCopy {
            manager: Arc::downgrade(&frame.manager),
            output: frame.output,
            part: frame.part,
            with_pointer: frame.with_pointer,
            copied,
        });
        frame.frame.flags(zwlr_screencopy_frame_v1::Flags::empty());
        if frame.with_damage {
            for rect in damage {
                frame.frame.damage(rect.x, rect.y, rect.width, rect.height);
            }
        }
        let seconds = presented_at.as_secs();
        frame.frame.ready(
            (seconds >> 32) as u32,
            seconds as u32,
            presented_at.subsec_nanos(),
        );
    }
}

/// What a frame copies: its output and the physical pixels read, or nothing when it failed at
/// its creation; whether it was copied already; and its manager.
pub(crate) struct FrameData {
    source: Option<(OutputId, PixelRect)>,
    /// Whether it asks what shows at the pointer.
    with_pointer: bool,
    used: Mutex<bool>,
    manager: Arc<Manager>,
}

/// Where a client's frame goes.
#[derive(Debug)]
pub(crate) enum WlrBuffer {
    Shm(WlBuffer),
    /// Imported as the copy is given alone.
    Dmabuf(ClientDmabuf),
}

/// A client's frame, waiting for its pixels.
#[derive(Debug)]
pub(crate) struct WlrFrame {
    frame: ZwlrScreencopyFrameV1,
    /// Still needed if the buffer goes while the task has the copy.
    pub(crate) buffer: ObjectId,
    /// Kept here: the frame tells it no more once destroyed.
    client: ClientId,
    output: OutputId,
    part: PixelRect,
    with_pointer: bool,
    with_damage: bool,
    manager: Arc<Manager>,
}

impl WlrFrame {
    /// The physical pixels of its output it shows.
    pub(crate) fn part(&self) -> PixelRect {
        self.part
    }

    pub(crate) fn same_region(&self, other: &Self) -> bool {
        self.output == other.output
            && self.part == other.part
            && self.with_pointer == other.with_pointer
            && Arc::ptr_eq(&self.manager, &other.manager)
    }

    /// Whether it asks what shows at the pointer.
    pub(crate) fn with_pointer(&self) -> bool {
        self.with_pointer
    }

    pub(crate) fn with_damage(&self) -> bool {
        self.with_damage
    }

    /// What this manager has received or is about to receive. A failed or abandoned copy
    /// stops counting as soon as it leaves the copies in progress.
    pub(crate) fn last_picture(&self, state: &State) -> Option<Shown> {
        let last = state.wlr_copies.last(self).map(|copy| &copy.shown);
        let mut copied = state.captures.copied_for(self);
        copied.next_back().or(last).cloned()
    }

    /// Whether it is the frame `frame`.
    fn is(&self, frame: &ZwlrScreencopyFrameV1) -> bool {
        self.frame == *frame
    }

    /// The client it belongs to.
    pub(crate) fn client(&self) -> &ClientId {
        &self.client
    }

    /// Tells the client its frame failed, however it failed: the protocol has one event.
    pub(crate) fn fail(self) {
        self.frame.failed();
    }
}

impl State {
    /// What a frame of `output`, a region of it in logical units or all of it, reads; none for an
    /// output that is gone, or a region that holds no whole pixel of it.
    fn frame_source(
        &self,
        output: &WlOutput,
        region: Option<(i32, i32, i32, i32)>,
    ) -> Option<(OutputId, PixelRect)> {
        let wanted = self.output_of_object(&yuna_wayland::ObjectId::from_raw(output.id()))?;
        let found = &self.outputs[self.output_index(wanted)?];
        let rect = match region {
            None => Rect::new(0.0, 0.0, found.rect.w, found.rect.h),
            Some((x, y, width, height)) => {
                let (x, y) = (f64::from(x), f64::from(y));
                let (right, bottom) = (x + f64::from(width), y + f64::from(height));
                let (x, y) = (x.max(0.0), y.max(0.0));
                let (right, bottom) = (right.min(found.rect.w), bottom.min(found.rect.h));
                if right <= x || bottom <= y {
                    return None;
                }
                Rect::new(x, y, right - x, bottom - y)
            }
        };
        let part = physical_area(found.id, &found.mode, rect).ok()?;
        Some((found.id, part))
    }

    /// `buffer`, for a frame of `part`'s size; none for one the protocol does not allow. The
    /// renderer may still refuse a dmabuf, when it is copied into.
    fn frame_buffer(&self, buffer: WlBuffer, part: PixelRect) -> Option<WlrBuffer> {
        let (width, height) = (to_i32(part.width), to_i32(part.height));
        if let Ok(dmabuf) = get_dmabuf(&buffer) {
            let size = dmabuf.size();
            let fits = self.dmabuf_offer.copied_into
                && (size.w, size.h) == (width, height)
                && dmabuf.format().code == DMABUF_FORMAT;
            let dmabuf = dmabuf.clone();
            return fits.then_some(WlrBuffer::Dmabuf(ClientDmabuf { buffer, dmabuf }));
        }
        let fits = with_buffer_contents(&buffer, |_, _, buffer| {
            buffer.width == width
                && buffer.height == height
                && buffer.stride >= width * 4
                && FORMATS.contains(&buffer.format)
        });
        matches!(fits, Ok(true)).then_some(WlrBuffer::Shm(buffer))
    }
}

impl GlobalDispatch<ZwlrScreencopyManagerV1, ManagerGlobal> for State {
    fn bind(
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrScreencopyManagerV1>,
        _global: &ManagerGlobal,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, Arc::new(Manager));
    }

    fn can_view(client: Client, _global: &ManagerGlobal) -> bool {
        is_trusted(&client)
    }
}

impl Dispatch<ZwlrScreencopyManagerV1, Arc<Manager>> for State {
    fn request(
        state: &mut State,
        _client: &Client,
        _manager: &ZwlrScreencopyManagerV1,
        request: zwlr_screencopy_manager_v1::Request,
        manager: &Arc<Manager>,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let (frame, output, region, overlay_cursor) = match request {
            zwlr_screencopy_manager_v1::Request::CaptureOutput {
                frame,
                output,
                overlay_cursor,
            } => (frame, output, None, overlay_cursor),
            zwlr_screencopy_manager_v1::Request::CaptureOutputRegion {
                frame,
                output,
                x,
                y,
                width,
                height,
                overlay_cursor,
            } => {
                let region = Some((x, y, width, height));
                (frame, output, region, overlay_cursor)
            }
            // Its frames stay.
            _ => return,
        };
        let source = state.frame_source(&output, region);
        let frame = data_init.init(
            frame,
            FrameData {
                source,
                with_pointer: overlay_cursor != 0,
                used: Mutex::new(false),
                manager: Arc::clone(manager),
            },
        );
        match source {
            Some((_, PixelRect { width, height, .. })) => {
                frame.buffer(OFFERED_FORMAT, width, height, width * 4);
                if frame.version() >= 3 {
                    if state.dmabuf_offer.copied_into {
                        frame.linux_dmabuf(DMABUF_FORMAT as u32, width, height);
                    }
                    frame.buffer_done();
                }
            }
            None => frame.failed(),
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, FrameData> for State {
    fn request(
        state: &mut State,
        client: &Client,
        frame: &ZwlrScreencopyFrameV1,
        request: zwlr_screencopy_frame_v1::Request,
        data: &FrameData,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        let (buffer, with_damage) = match request {
            zwlr_screencopy_frame_v1::Request::Copy { buffer } => (buffer, false),
            zwlr_screencopy_frame_v1::Request::CopyWithDamage { buffer } => (buffer, true),
            // Destroyed: a frame waiting is forgotten in `destroyed`.
            _ => return,
        };
        {
            let mut used = data.used.lock().unwrap_or_else(PoisonError::into_inner);
            if *used {
                frame.post_error(
                    zwlr_screencopy_frame_v1::Error::AlreadyUsed,
                    "the frame was copied already",
                );
                return;
            }
            *used = true;
        }
        let Some((output, part)) = data.source else {
            frame.failed();
            return;
        };
        let buffer_id = buffer.id();
        let Some(buffer) = state.frame_buffer(buffer, part) else {
            let PixelRect { width, height, .. } = part;
            frame.post_error(
                zwlr_screencopy_frame_v1::Error::InvalidBuffer,
                format!(
                    "the buffer must be {width} × {height}, of the formats offered: wl_shm's \
                     XRGB8888 or ARGB8888, or a dmabuf's XRGB8888"
                ),
            );
            return;
        };
        if !state.may_hold_another_capture(&client.id()) {
            tracing::debug!(output = output.0, "a frame past the captures' bounds fails");
            frame.failed();
            return;
        }
        let waiting = WlrFrame {
            frame: frame.clone(),
            buffer: buffer_id,
            client: client.id(),
            output,
            part,
            with_pointer: data.with_pointer,
            with_damage,
            manager: Arc::clone(&data.manager),
        };
        let destination = Destination::Wlr(waiting, buffer);
        state.queue_capture(Some(output), None, destination);
    }

    fn destroyed(
        state: &mut State,
        _client: ClientId,
        frame: &ZwlrScreencopyFrameV1,
        _: &FrameData,
    ) {
        state.forget_client_captures(
            |waiting| matches!(waiting, Destination::Wlr(waiting, _) if waiting.is(frame)),
        );
        state
            .captures
            .abandon(|copied| matches!(copied, ClientEnd::Wlr(copied) if copied.is(frame)));
    }
}
