//! What is drawn again on the outputs, kept for those that watch: an agent's action, whose answer
//! says what it changed; a capture that waits until its picture is still; a capture a click may
//! aim at, refused once what it aims at was drawn again (`mcp/`).
//!
//! Each frame the scene draws comes with the rectangles it damaged. [`Watches::drew`] adds them to
//! every [`Watch`] of that output, as the frame is given to the renderer: the frame a watch starts
//! after is never in it, since an output has one frame in flight at a time. Nothing is read while
//! nobody watches, and nothing compares pixels: a program that draws again what it showed already
//! counts as having changed it.
//!
//! A watch holds [`MAX_REGIONS`] rectangles, whatever it saw: past them the two that waste the
//! least are joined, so that what it holds always covers what changed, and may cover more. How many
//! watches live is bounded by those who hold them, a seat's last captures and its waiting calls; a
//! watch dropped is forgotten at the next frame or the next watch.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use yuna_types::{OutputId, PixelRect};

/// The most rectangles a watch holds.
pub(crate) const MAX_REGIONS: usize = 8;

/// The rectangle that holds both.
fn joined(a: PixelRect, b: PixelRect) -> PixelRect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    let right = a.x.saturating_add(a.width).max(b.x.saturating_add(b.width));
    let bottom =
        a.y.saturating_add(a.height)
            .max(b.y.saturating_add(b.height));
    PixelRect {
        x,
        y,
        width: right - x,
        height: bottom - y,
    }
}

fn area(rect: PixelRect) -> i128 {
    i128::from(rect.width) * i128::from(rect.height)
}

/// What both hold; none when they do not overlap.
pub(crate) fn common(a: PixelRect, b: PixelRect) -> Option<PixelRect> {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let right = a.x.saturating_add(a.width).min(b.x.saturating_add(b.width));
    let bottom =
        a.y.saturating_add(a.height)
            .min(b.y.saturating_add(b.height));
    (x < right && y < bottom).then(|| PixelRect {
        x,
        y,
        width: right - x,
        height: bottom - y,
    })
}

/// A part of an output, as [`MAX_REGIONS`] rectangles at most, in its physical pixels.
#[derive(Debug, Clone, Default)]
struct Region {
    /// Never past [`MAX_REGIONS`]; its room is taken once, at its first rectangle.
    rects: Vec<PixelRect>,
}

impl Region {
    /// Adds `rect`, joined to another where that covers no more than both did, or where there is
    /// no room for one more.
    fn add(&mut self, mut rect: PixelRect) {
        if rect.width == 0 || rect.height == 0 {
            return;
        }
        // Each turn takes one rectangle away, so this ends.
        loop {
            let least = self
                .rects
                .iter()
                .enumerate()
                .map(|(index, &kept)| {
                    let waste = area(joined(kept, rect)) - area(kept) - area(rect);
                    (waste, index)
                })
                .min();
            match least {
                Some((waste, index)) if waste <= 0 || self.rects.len() == MAX_REGIONS => {
                    rect = joined(self.rects.swap_remove(index), rect);
                }
                _ => break,
            }
        }
        self.rects.reserve_exact(MAX_REGIONS - self.rects.len());
        self.rects.push(rect);
    }
}

/// What a watch saw.
#[derive(Debug, Default)]
struct Seen {
    region: Region,
    /// When it last saw something drawn again.
    last: Option<Duration>,
}

/// What is watched, shared by its holder and [`Watches`].
#[derive(Debug)]
struct Watched {
    output: OutputId,
    /// The part of the output watched; all of it when none.
    part: Option<PixelRect>,
    seen: RefCell<Seen>,
}

/// A look kept on an output, or on a part of it, for as long as it is held.
#[derive(Debug)]
pub(crate) struct Watch(Rc<Watched>);

impl Watch {
    /// The output watched.
    pub(crate) fn output(&self) -> OutputId {
        self.0.output
    }

    /// The part watched; all of the output when none.
    pub(crate) fn part(&self) -> Option<PixelRect> {
        self.0.part
    }

    /// What was drawn again since it started, in the output's physical pixels.
    pub(crate) fn rects(&self) -> Vec<PixelRect> {
        self.0.seen.borrow().region.rects.clone()
    }

    /// What of `rect` was drawn again since it started: the first of its rectangles that meets it.
    pub(crate) fn drawn_again_in(&self, rect: PixelRect) -> Option<PixelRect> {
        let seen = self.0.seen.borrow();
        let rects = &seen.region.rects;
        rects
            .iter()
            .copied()
            .find(|&kept| common(kept, rect).is_some())
    }

    /// When something was last drawn again, on the compositor's clock; none since it started.
    pub(crate) fn last_drawn(&self) -> Option<Duration> {
        self.0.seen.borrow().last
    }
}

/// Every watch that lives.
#[derive(Debug, Default)]
pub(crate) struct Watches(Vec<Weak<Watched>>);

impl Watches {
    /// Watches `output`, or `part` of it, from its next frame on.
    pub(crate) fn watch(&mut self, output: OutputId, part: Option<PixelRect>) -> Watch {
        self.0.retain(|watched| watched.strong_count() > 0);
        let watched = Rc::new(Watched {
            output,
            part,
            seen: RefCell::default(),
        });
        self.0.push(Rc::downgrade(&watched));
        Watch(watched)
    }

    /// `output` was drawn again at `now`, in `rects`.
    pub(crate) fn drew(&mut self, output: OutputId, rects: &[PixelRect], now: Duration) {
        self.0.retain(|watched| {
            let Some(watched) = watched.upgrade() else {
                return false;
            };
            if watched.output == output {
                let mut seen = watched.seen.borrow_mut();
                for &rect in rects {
                    let rect = match watched.part {
                        Some(part) => common(rect, part),
                        None => Some(rect),
                    };
                    if let Some(rect) = rect {
                        seen.region.add(rect);
                        seen.last = Some(now);
                    }
                }
            }
            true
        });
    }

    /// Whether nobody watches: what a frame drawn need not tell then.
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const OUTPUT: OutputId = OutputId(1);

    fn rect(x: u32, y: u32, width: u32, height: u32) -> PixelRect {
        PixelRect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn a_watch_sees_its_own_output_and_part_from_its_start() {
        let mut watches = Watches::default();
        assert!(watches.is_empty());
        let whole = watches.watch(OUTPUT, None);
        let part = watches.watch(OUTPUT, Some(rect(100, 100, 50, 50)));
        let other = watches.watch(OutputId(2), None);
        watches.drew(OUTPUT, &[rect(0, 0, 10, 10)], Duration::from_millis(1));
        watches.drew(OUTPUT, &[rect(90, 90, 20, 20)], Duration::from_millis(2));
        watches.drew(OUTPUT, &[rect(90, 90, 10, 10)], Duration::from_millis(3));
        assert_eq!(whole.rects(), [rect(0, 0, 10, 10), rect(90, 90, 20, 20)]);
        assert_eq!(whole.last_drawn(), Some(Duration::from_millis(3)));
        assert_eq!(part.rects(), [rect(100, 100, 10, 10)], "cut to its part");
        assert_eq!(part.last_drawn(), Some(Duration::from_millis(2)));
        assert_eq!((other.rects(), other.last_drawn()), (vec![], None));
        assert_eq!(
            whole.drawn_again_in(PixelRect::pixel(109, 109)),
            Some(rect(90, 90, 20, 20))
        );
        assert_eq!(whole.drawn_again_in(PixelRect::pixel(110, 110)), None);

        drop((whole, part, other));
        watches.drew(OUTPUT, &[], Duration::from_millis(4));
        assert!(watches.is_empty(), "a watch dropped is forgotten");
    }

    #[test]
    fn letters_typed_in_a_row_are_one_rectangle() {
        let mut region = Region::default();
        for column in 0..40 {
            region.add(rect(column * 8, 16, 8, 16));
        }
        assert_eq!(region.rects, [rect(0, 16, 320, 16)]);
    }

    proptest! {
        /// Whatever is drawn, what a region holds covers it, within its bound, and stays inside
        /// what holds it all.
        #[test]
        fn a_region_covers_what_it_was_given(
            drawn in prop::collection::vec((0u32..500, 0u32..500, 1u32..80, 1u32..80), 1..60)
        ) {
            let drawn: Vec<PixelRect> =
                drawn.into_iter().map(|(x, y, w, h)| rect(x, y, w, h)).collect();
            let mut region = Region::default();
            for &rect in &drawn {
                region.add(rect);
            }
            prop_assert!(region.rects.len() <= MAX_REGIONS);
            let all = drawn.iter().copied().reduce(joined).expect("one at least");
            prop_assert_eq!(region.rects.iter().copied().reduce(joined), Some(all));
            for &rect in &drawn {
                prop_assert!(
                    region.rects.iter().any(|&kept| common(kept, rect) == Some(rect)),
                    "{:?} is not covered by {:?}", rect, region.rects
                );
            }
        }
    }
}
