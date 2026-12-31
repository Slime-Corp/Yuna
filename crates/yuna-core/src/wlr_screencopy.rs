//! `wlr-screencopy-unstable-v1`, version 3: the capture protocol uwui's `wayland.py` and older tools
//! speak, beside `ext-image-copy-capture-v1` (`screencopy.rs`), on the same captures (`capture.rs`)
//! ([the rules](../../../docs/rules/captures-for-clients.md)). `protocol.rs` holds the clients' objects.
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

mod protocol;

use std::time::Duration;

use smithay::backend::allocator::Buffer;
use smithay::wayland::dmabuf::get_dmabuf;
use smithay::wayland::shm::with_buffer_contents;
use yuna_types::{OutputId, PixelRect, Rect};
use yuna_wayland::wlr_screencopy::{
    FrameEvent, FrameRequest, ManagerRequest, ObjectKind, Region, WlrScreencopyDispatch,
};
use yuna_wayland::{ClientId, Display, ObjectHandle, ObjectId};

use crate::dmabuf::ClientDmabuf;
use crate::drawing::at_pointer::Shown;
use crate::drawing::capture::{Destination, physical_area};
use crate::drawing::captures_out::LastCopy;
use crate::output::to_i32;
use crate::screencopy::{FORMATS, ShmBuffer};
use crate::state::State;
use protocol::{
    CopiedRegion, CopyAsked, DMABUF_FORMAT, WlrScreencopy, WlrScreencopyChange, WlrScreencopyView,
};

/// The most last copies kept, all managers together: each is looked at with every frame drawn. Past
/// them the oldest is forgotten, and its manager's next copy is as its first.
const MAX_LAST_COPIES: usize = 64;

/// The managers' frames, and each manager's last successful copy of each region, up to
/// [`MAX_LAST_COPIES`]; kept by [`State`].
#[derive(Debug, Default)]
pub(crate) struct WlrCopies {
    protocol: WlrScreencopy,
    last_copies: Vec<RegionCopy>,
}

#[derive(Debug)]
struct RegionCopy {
    region: CopiedRegion,
    copied: LastCopy,
}

impl WlrCopies {
    pub(crate) fn last(&self, frame: &WlrFrame) -> Option<&LastCopy> {
        let mut copies = self.last_copies.iter();
        let last = copies.find(|copy| copy.region == frame.asked.region)?;
        Some(&last.copied)
    }

    /// Tells the client that `frame`, whose buffer holds its pixels, is ready, presented at
    /// `presented_at`, `damage` having changed since its manager's last copy. That is now `copied`.
    pub(crate) fn finish(
        &mut self,
        frame: WlrFrame,
        damage: Vec<PixelRect>,
        copied: LastCopy,
        presented_at: Duration,
    ) {
        let WlrFrame { asked, display } = frame;
        let region = asked.region;
        self.last_copies.retain(|copy| copy.region != region);
        if self.last_copies.len() >= MAX_LAST_COPIES {
            self.last_copies.remove(0);
        }
        self.last_copies.push(RegionCopy { region, copied });
        let ready = FrameEvent::Ready {
            damage: if asked.with_damage {
                damage
            } else {
                Vec::new()
            },
            presented_at,
        };
        display.send_screencopy_frame_event(&asked.frame, ready);
    }

    /// How many objects, and how many last copies, it keeps.
    pub(crate) fn records(&self) -> usize {
        self.protocol.records() + self.last_copies.len()
    }
}

/// Where a client's frame goes.
#[derive(Debug)]
pub(crate) enum WlrBuffer {
    Shm(ShmBuffer),
    /// Imported as the copy is given alone.
    Dmabuf(ClientDmabuf),
}

/// A client's frame, waiting for its pixels.
#[derive(Debug)]
pub(crate) struct WlrFrame {
    asked: CopyAsked,
    display: Display,
}

impl WlrFrame {
    /// The physical pixels of its output it shows.
    pub(crate) fn part(&self) -> PixelRect {
        self.asked.region.part
    }

    /// Whether its pixels go to `buffer`.
    pub(crate) fn goes_to(&self, buffer: &ObjectId) -> bool {
        self.asked.buffer == *buffer
    }

    pub(crate) fn same_region(&self, other: &Self) -> bool {
        self.asked.region == other.asked.region
    }

    /// Whether it asks what shows at the pointer.
    pub(crate) fn with_pointer(&self) -> bool {
        self.asked.region.with_pointer
    }

    pub(crate) fn with_damage(&self) -> bool {
        self.asked.with_damage
    }

    /// What this manager has received or is about to receive. A failed or abandoned copy
    /// stops counting as soon as it leaves the copies in progress.
    pub(crate) fn last_picture(&self, state: &State) -> Option<Shown> {
        let last = state.wlr_copies.last(self).map(|copy| &copy.shown);
        let mut copied = state.captures.copied_for(self);
        copied.next_back().or(last).cloned()
    }

    /// The client it belongs to, though it left.
    pub(crate) fn client(&self) -> &ClientId {
        &self.asked.client
    }

    /// Tells the client its frame failed, however it failed: the protocol has one event.
    pub(crate) fn fail(self) {
        self.display
            .send_screencopy_frame_event(&self.asked.frame, FrameEvent::Failed);
    }
}

impl WlrScreencopyView for State {
    type Buffer = WlrBuffer;

    fn frame_source(
        &self,
        output: &ObjectId,
        region: Option<Region>,
    ) -> Option<(OutputId, PixelRect)> {
        let wanted = self.output_of_object(output)?;
        let found = &self.outputs[self.output_index(wanted)?];
        let rect = match region {
            None => Rect::new(0.0, 0.0, found.rect.w, found.rect.h),
            Some(region) => {
                let (x, y) = (f64::from(region.x), f64::from(region.y));
                let right = x + f64::from(region.width);
                let bottom = y + f64::from(region.height);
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

    fn copies_into_dmabufs(&self) -> bool {
        self.dmabufs.offer.copied_into
    }

    /// The renderer may still refuse a dmabuf, when it is copied into.
    fn frame_buffer(&self, buffer: &ObjectId, part: PixelRect) -> Option<WlrBuffer> {
        let buffer = self.wl_buffer_of(buffer)?;
        let (width, height) = (to_i32(part.width), to_i32(part.height));
        if let Ok(dmabuf) = get_dmabuf(&buffer) {
            let size = dmabuf.size();
            let fits = self.dmabufs.offer.copied_into
                && (size.w, size.h) == (width, height)
                && dmabuf.format().code as u32 == DMABUF_FORMAT;
            let dmabuf = dmabuf.clone();
            return fits.then_some(WlrBuffer::Dmabuf(ClientDmabuf { buffer, dmabuf }));
        }
        let fits = with_buffer_contents(&buffer, |_, _, buffer| {
            buffer.width == width
                && buffer.height == height
                && buffer.stride >= width * 4
                && FORMATS.contains(&(buffer.format as u32))
        });
        matches!(fits, Ok(true)).then_some(WlrBuffer::Shm(ShmBuffer(buffer)))
    }

    fn has_room(&self, client: &ClientId) -> bool {
        self.may_hold_another_capture(client)
    }
}

impl WlrScreencopyDispatch for State {
    fn screencopy_manager_request(&mut self, object: &ObjectHandle, request: ManagerRequest) {
        self.with_wlr_screencopy(|frames, view| {
            frames.handle_manager_request(view, object, request)
        });
    }

    fn screencopy_frame_request(&mut self, object: &ObjectHandle, request: FrameRequest) {
        self.with_wlr_screencopy(|frames, view| frames.handle_frame_request(view, object, request));
    }

    fn screencopy_object_destroyed(&mut self, kind: ObjectKind, object: &ObjectId) {
        self.with_wlr_screencopy(|frames, _| frames.object_destroyed(kind, object));
    }
}

yuna_wayland::delegate_wlr_screencopy!(State);

impl State {
    /// Has the module answer a client, and applies what it changes at once.
    fn with_wlr_screencopy(
        &mut self,
        ask: impl FnOnce(&mut WlrScreencopy, &State) -> Option<WlrScreencopyChange<WlrBuffer>>,
    ) {
        // Lent out, so that it can read the rest of the state.
        let mut frames = std::mem::take(&mut self.wlr_copies.protocol);
        let change = ask(&mut frames, self);
        self.wlr_copies.protocol = frames;
        if let Some(change) = change {
            self.apply_wlr_screencopy(change);
        }
    }

    fn apply_wlr_screencopy(&mut self, change: WlrScreencopyChange<WlrBuffer>) {
        let display = Display::from_wayland(self.display_handle.clone());
        match change {
            WlrScreencopyChange::Refused(error) => self.post(&error),
            WlrScreencopyChange::Began(frame, told) => {
                for event in told.into_iter().flatten() {
                    display.send_screencopy_frame_event(&frame, event);
                }
            }
            WlrScreencopyChange::Copy(asked, buffer) => {
                let output = Some(asked.region.output);
                let frame = WlrFrame { asked, display };
                self.queue_capture(output, None, Destination::Wlr(frame, buffer));
            }
            WlrScreencopyChange::Failed(frame) => {
                tracing::debug!("a frame of no pixel, or past the captures' bounds, fails");
                display.send_screencopy_frame_event(&frame, FrameEvent::Failed);
            }
            WlrScreencopyChange::Gone { frame, manager } => {
                if let Some(gone) = frame {
                    // Told nothing: it is gone.
                    self.take_client_captures(|_| false, |frame| frame.asked.frame == gone);
                }
                if let Some(manager) = manager {
                    let copies = &mut self.wlr_copies.last_copies;
                    copies.retain(|copy| copy.region.manager != manager);
                }
            }
        }
    }
}
