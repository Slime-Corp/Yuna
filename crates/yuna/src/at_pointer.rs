//! What shows at the pointer, for the captures that ask it: the cursor that a client draws, over the
//! icon of the drag that the pointer leads ([the captures](../../../docs/rules/captures.md)).
//!
//! An output's image holds neither, so that a pointer that moves costs its output no frame, and a
//! capture that does not ask them is a copy of that image. For one that asks them, the refresh that
//! its frame comes with draws them too, over what the output shows under them, into a small image of
//! their own ([`State::draw_at_pointer`]); the capture's copy then takes that image over the output's.
//! What lies under them is so drawn twice, and nothing else.
//!
//! What shows at the pointer is part of what such a capture has of its output ([`Shown`]): a pointer
//! that moves, a cursor that changes or a drag that ends is something new for the ones that wait for
//! news ([`State::reconsider_waiting_captures`]), and for no other.
//!
//! A cursor that a client names rather than draws shows nothing yet.

use yuna_render::Over;
use yuna_types::{FrameId, PixelRect};
use yuna_wayland::ObjectId;

use crate::output::OutputState;
use crate::render::Target;
use crate::scene::GivenFrame;
use crate::seat_protocol::Cursor;
use crate::state::State;

/// Why captures that ask what shows at the pointer fail with it.
const NOT_DRAWN: &str = "the pointer could not be drawn";

/// What shows at the pointer on an output.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AtPointer {
    /// Its surfaces, back to front, each with the output's pixel where its top-left corner lies.
    pub surfaces: Vec<(ObjectId, (i32, i32))>,
    /// How many times one was drawn again so far: what they hold.
    commits: u64,
    /// The output's pixels that hold them.
    pub rect: PixelRect,
}

/// What a capture has of an output: what a later one of the same client is new against.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shown {
    /// How many frames the output had drawn.
    pub drawn_frames: u64,
    /// What showed at the pointer there, for a capture that asks it.
    pub at_pointer: Option<AtPointer>,
}

/// What shows at the pointer, drawn for the captures of one frame of an output.
#[derive(Debug)]
pub(crate) struct DrawnAtPointer {
    pub frame: FrameId,
    pub shown: AtPointer,
    /// Its image, of `shown`'s rectangle.
    pub target: Target,
    /// What the GPU may still read for it.
    pub given: Option<GivenFrame>,
}

impl OutputState {
    /// Its image, and what to lay over it: what was drawn at the pointer for the captures of frame
    /// `pointer_of`, for a copy that asks it.
    pub(crate) fn image_and_over(
        &mut self,
        pointer_of: Option<FrameId>,
    ) -> (&mut Target, Option<Over<'_>>) {
        let drawn = self.at_pointer.as_mut();
        let drawn = drawn.filter(|drawn| Some(drawn.frame) == pointer_of);
        let over = drawn.and_then(|drawn| {
            let rect = drawn.shown.rect;
            drawn.target.over((rect.x, rect.y))
        });
        (&mut self.target, over)
    }

    /// What a copy made as [`OutputState::image_and_over`] says has of it.
    pub(crate) fn shown_in_copy(&self, pointer_of: Option<FrameId>) -> Shown {
        let drawn = self.at_pointer.as_ref();
        let drawn = drawn.filter(|drawn| Some(drawn.frame) == pointer_of);
        Shown {
            drawn_frames: self.drawn_frames,
            at_pointer: drawn.map(|drawn| drawn.shown.clone()),
        }
    }
}

impl State {
    /// What shows at the pointer on output `index`, if anything does.
    pub(crate) fn at_pointer(&self, index: usize) -> Option<AtPointer> {
        let place = self.pointer_place()?;
        let seat = self.seat()?;
        let output = &self.outputs[index];
        let scale = output.mode.scale().get();
        let (width, height) = (output.mode.width(), output.mode.height());
        let cursor = match seat.protocol.cursor() {
            Cursor::Surface { surface, hotspot } => {
                Some((surface.clone(), (-hotspot.0, -hotspot.1)))
            }
            Cursor::Hidden | Cursor::Named(_) => None,
        };
        let mut surfaces = Vec::new();
        // The pixels that hold them all: left, top, right, bottom.
        let mut held: Option<[f64; 4]> = None;
        for (id, from_pointer) in [self.x11.drags.icon(), cursor].into_iter().flatten() {
            let bounds = self
                .wl_surface_of(&id)
                .and_then(|surface| crate::scene::bounds_of(&surface));
            let Some([left, top, right, bottom]) = bounds else {
                continue;
            };
            let x = ((place.x + from_pointer.0 - output.rect.x) * scale).round();
            let y = ((place.y + from_pointer.1 - output.rect.y) * scale).round();
            // A pixel more on each side, whichever way its edges round.
            let [left, top, right, bottom] = [
                (x + (left * scale).floor() - 1.0).max(0.0),
                (y + (top * scale).floor() - 1.0).max(0.0),
                (x + (right * scale).ceil() + 1.0).min(f64::from(width)),
                (y + (bottom * scale).ceil() + 1.0).min(f64::from(height)),
            ];
            if left >= right || top >= bottom {
                continue;
            }
            surfaces.push((id, (x as i32, y as i32)));
            held = Some(held.map_or([left, top, right, bottom], |held| {
                [
                    held[0].min(left),
                    held[1].min(top),
                    held[2].max(right),
                    held[3].max(bottom),
                ]
            }));
        }
        let [left, top, right, bottom] = held?;
        Some(AtPointer {
            surfaces,
            commits: seat.pointer_commits,
            rect: PixelRect {
                x: left as u32,
                y: top as u32,
                width: (right - left) as u32,
                height: (bottom - top) as u32,
            },
        })
    }

    /// What a capture of output `index` has of it now, `with_pointer` if it asks what shows there.
    pub(crate) fn shown_on(&self, index: usize, with_pointer: bool) -> Shown {
        Shown {
            drawn_frames: self.outputs[index].drawn_frames,
            at_pointer: with_pointer.then(|| self.at_pointer(index)).flatten(),
        }
    }

    /// The tree of `surface`, a cursor or a drag's icon, was committed, its content moved by `offset`
    /// from where it was, and `drawn` again or not. One that does not show at the pointer changes nothing
    /// there.
    pub(crate) fn pointer_surface_committed(
        &mut self,
        surface: &ObjectId,
        offset: Option<(f64, f64)>,
        drawn: bool,
    ) {
        let is_icon = self
            .x11
            .drags
            .icon()
            .is_some_and(|(icon, _)| icon == *surface);
        if let Some(offset) = offset {
            self.x11.drags.move_icon(surface, offset);
        }
        if let Some(data) = self.seat_mut() {
            let is_cursor = matches!(
                data.protocol.cursor(),
                Cursor::Surface { surface: cursor, .. } if cursor == surface
            );
            if drawn && (is_cursor || is_icon) {
                data.pointer_commits += 1;
            }
            if let Some(offset) = offset {
                data.protocol.move_cursor(surface, offset);
            }
        }
    }

    /// Draws what shows at the pointer on output `index`, just drawn or found unchanged, for the
    /// captures of `frame` that ask it. They fail if it cannot be.
    pub(crate) fn draw_for_captures(&mut self, index: usize, frame: FrameId) {
        let asked = self
            .pending_captures
            .iter()
            .any(|pending| pending.frame == Some(frame) && pending.destination.with_pointer());
        // Kept while captures ask it one after another: let go at the first frame that no one asks it
        // of.
        let shown = asked.then(|| self.at_pointer(index)).flatten();
        let Some(shown) = shown else {
            if let Some(last) = self.outputs[index].at_pointer.take() {
                self.let_go_of_drawn_at_pointer(last);
            }
            return;
        };
        if let Err(error) = self.draw_at_pointer(index, frame, shown) {
            self.log_failed_drawing(index, &error);
            self.fail_captures_with_pointer(frame, NOT_DRAWN);
        }
    }

    /// Gives the GPU `shown`, over what output `index` shows there.
    fn draw_at_pointer(
        &mut self,
        index: usize,
        frame: FrameId,
        shown: AtPointer,
    ) -> Result<(), crate::Error> {
        let size = (shown.rect.width, shown.rect.height);
        let last = self.outputs[index].at_pointer.take();
        let mut target = match last {
            Some(last) if last.given.is_none() && last.target.canvas.size() == size => last.target,
            last => {
                if let Some(last) = last {
                    self.let_go_of_drawn_at_pointer(last);
                }
                if self.too_many_frames_out() {
                    return Err(crate::flights::overdue_frame(self.outputs[index].id));
                }
                Target::of_size(&self.renderer, size)?
            }
        };
        let given = self.draw_over_output(index, &shown, &mut target)?;
        let drawn = given.frame;
        target.holds(drawn);
        let surfaces: Vec<_> = shown.surfaces.iter().map(|(id, _)| id.clone()).collect();
        self.outputs[index].at_pointer = Some(DrawnAtPointer {
            frame,
            shown,
            target,
            given: Some(given),
        });
        self.watch_drawn_at_pointer(&drawn);
        // An animated cursor draws its next picture once this one showed.
        let now = self.clock.now();
        for id in surfaces {
            if let Some(surface) = self.wl_surface_of(&id) {
                self.send_frames(&surface, now);
            }
        }
        Ok(())
    }

    /// Takes back what the GPU is done reading for what showed at the pointer.
    pub(crate) fn end_drawn_at_pointer(&mut self) {
        for index in 0..self.outputs.len() {
            let renderer = &self.renderer;
            let given = self.outputs[index].at_pointer.as_mut().and_then(|drawn| {
                let is_done = |given: &mut GivenFrame| renderer.is_done(&given.frame) != Ok(false);
                drawn.given.take_if(is_done)
            });
            if let Some(given) = given {
                self.take_back(given);
            }
        }
    }
}
