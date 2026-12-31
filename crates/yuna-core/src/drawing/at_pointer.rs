//! What shows at the pointer, for the captures that ask it: the cursor that a client draws, or that it
//! names and the machine's theme draws (`named_cursors.rs`), over the icon of the drag that the pointer leads ([the captures](../../../docs/rules/captures.md)).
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

use yuna_render::Over;
use yuna_types::{FrameId, PixelRect};
use yuna_wayland::ObjectId;

use crate::drawing::named_cursors::NamedShown;
use crate::drawing::render::{Target, x11_surface_size};
use crate::drawing::scene::{GivenFrame, SurfaceShown};
use crate::output::OutputState;
use crate::seat_protocol::Cursor;
use crate::state::State;

/// Why captures that ask what shows at the pointer fail with it.
const NOT_DRAWN: &str = "the pointer could not be drawn";

/// What shows at the pointer on an output.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AtPointer {
    /// Its surfaces, back to front.
    pub surfaces: Vec<SurfaceAtPointer>,
    /// What each surface of their trees shows.
    shown: Vec<SurfaceShown>,
    /// The cursor that a client names, over them.
    pub named: Option<NamedShown>,
    /// The output's pixels that hold them.
    pub rect: PixelRect,
}

/// A cursor or a drag's icon that a client draws.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SurfaceAtPointer {
    pub surface: ObjectId,
    /// The output's pixel where its top-left corner lies.
    pub corner: (i32, i32),
    /// XWayland's scale, where it is another than 1: its size is then in X11 pixels.
    pub x11_scale: Option<f64>,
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
            // The other comes from the theme, below.
            Cursor::Hidden | Cursor::Named(_) => None,
        };
        let named = self.named_at_pointer(index);
        let (mut surfaces, mut shown) = (Vec::new(), Vec::new());
        // The pixels that hold them all: left, top, right, bottom.
        let mut held: Option<[f64; 4]> = None;
        let mut hold = |[left, top, right, bottom]: [f64; 4]| {
            let [left, top, right, bottom] = [
                left.max(0.0),
                top.max(0.0),
                right.min(f64::from(width)),
                bottom.min(f64::from(height)),
            ];
            let shows = left < right && top < bottom;
            if shows {
                let held = held.get_or_insert([left, top, right, bottom]);
                *held = [
                    held[0].min(left),
                    held[1].min(top),
                    held[2].max(right),
                    held[3].max(bottom),
                ];
            }
            shows
        };
        // A drag that goes on though the session is locked leads nowhere, and its icon is what a program
        // behind draws.
        let icon = self.x11.drags.icon().filter(|_| !self.is_locked());
        for (id, from_pointer) in [icon, cursor].into_iter().flatten() {
            let Some(surface) = self.wl_surface_of(&id) else {
                continue;
            };
            let bounds = crate::drawing::scene::shown_in(&surface, &mut shown);
            let Some([left, top, mut right, mut bottom]) = bounds else {
                continue;
            };
            let x11_scale = self.x11_scale_of(&id);
            if let Some(x11_scale) = x11_scale
                && let Some(size) = x11_surface_size(&surface, x11_scale)
            {
                // The bounds are in whole logical units, which its size may not be.
                right = f64::from(size.w) / x11_scale;
                bottom = f64::from(size.h) / x11_scale;
            }
            let x = ((place.x + from_pointer.0 - output.rect.x) * scale).round();
            let y = ((place.y + from_pointer.1 - output.rect.y) * scale).round();
            // A pixel more on each side, whichever way its edges round.
            let shows = hold([
                x + (left * scale).floor() - 1.0,
                y + (top * scale).floor() - 1.0,
                x + (right * scale).ceil() + 1.0,
                y + (bottom * scale).ceil() + 1.0,
            ]);
            if shows {
                surfaces.push(SurfaceAtPointer {
                    surface: id,
                    corner: (x as i32, y as i32),
                    x11_scale,
                });
            }
        }
        if let Some(NamedShown { picture, corner }) = &named {
            let (x, y) = (f64::from(corner.0), f64::from(corner.1));
            let (width, height) = (picture.picture.width, picture.picture.height);
            hold([x, y, x + f64::from(width), y + f64::from(height)]);
        }
        let [left, top, right, bottom] = held?;
        Some(AtPointer {
            surfaces,
            shown,
            named,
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

    /// The commit of `surface`, a cursor or a drag's icon, moved its content by `offset`.
    pub(crate) fn pointer_surface_moved(&mut self, surface: &ObjectId, offset: (f64, f64)) {
        self.x11.drags.move_icon(surface, offset);
        if let Some(data) = self.seat_mut() {
            data.protocol.move_cursor(surface, offset);
        }
    }

    /// Draws what shows at the pointer on output `index`, just drawn or found unchanged, for the
    /// captures of `frame` that ask it. They fail if it cannot be.
    pub(crate) fn draw_for_captures(&mut self, index: usize, frame: FrameId) {
        let asked = self
            .captures
            .pending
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
        let showed_named = last.as_ref().is_some_and(|last| last.shown.named.is_some());
        if showed_named && shown.named.is_none() {
            self.drawing.named_cursor_hidden();
        }
        let mut target = match last {
            Some(last) if last.given.is_none() && last.target.canvas.size() == size => last.target,
            last => {
                if let Some(last) = last {
                    self.let_go_of_drawn_at_pointer(last);
                }
                if self.too_many_frames_out() {
                    return Err(crate::drawing::flights::overdue_frame(
                        self.outputs[index].id,
                    ));
                }
                Target::of_size(&self.drawing.renderer, size)?
            }
        };
        let given = match self.draw_over_output(index, &shown, &mut target) {
            Ok(given) => given,
            Err(error) => {
                self.drawing.named_cursor_hidden();
                self.let_go_of_image(target);
                return Err(error);
            }
        };
        let drawn = given.frame;
        target.holds(drawn);
        let surfaces: Vec<_> = shown.surfaces.iter().map(|it| it.surface.clone()).collect();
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
            let renderer = &self.drawing.renderer;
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
