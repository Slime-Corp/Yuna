//! Checks the pixels GLES drew: each that changed since an output's last frame must lie in the
//! list's damage. It goes with GLES at M2.9.

use std::collections::HashMap;

use smithay::utils::Rectangle;
use yuna_scene::{Damage, RenderList};
use yuna_types::{OutputId, PixelRect};

use crate::output::{VirtualOutput, to_i32};
use crate::render::SessionRenderer;

/// An output's pixels, 4 bytes each, row by row from the top.
#[derive(Debug)]
struct Image {
    width: usize,
    bytes: Vec<u8>,
}

/// The last frame GLES drew on each output.
#[derive(Debug, Default)]
pub(super) struct Pixels {
    drawn: HashMap<OutputId, Image>,
}

impl Pixels {
    pub(super) fn forget(&mut self, output: OutputId) {
        self.drawn.remove(&output);
    }

    /// Checks that every pixel of `output` that changed since its last frame lies in `list`'s
    /// damage, none when the scene found nothing changed.
    pub(super) fn check(
        &mut self,
        renderer: &mut SessionRenderer,
        output: &mut VirtualOutput,
        list: Option<&RenderList>,
    ) {
        let whole = Rectangle::from_size(
            (to_i32(output.mode.width()), to_i32(output.mode.height())).into(),
        );
        let bytes = match renderer.read_pixels(output, whole) {
            Ok(bytes) => bytes,
            Err(error) => panic!("output {}'s frame cannot be read: {error}", output.id.0),
        };
        let image = Image {
            width: output.mode.width() as usize,
            bytes,
        };
        let damage = match list.map(|list| list.damage(1)) {
            None => Damage::Rects(&[]),
            Some(damage) => damage,
        };
        if let Damage::Rects(damage) = damage {
            let Some(last) = self.drawn.get(&output.id) else {
                self.drawn.insert(output.id, image);
                return;
            };
            if let Some((x, y)) = changed_outside(last, &image, damage) {
                panic!(
                    "output {}: pixel ({x}, {y}) went from {:?} to {:?} outside the scene's \
                     damage {damage:?}; the scene's list: {:#?}",
                    output.id.0,
                    last.pixel(x, y),
                    image.pixel(x, y),
                    list.map(RenderList::entries)
                );
            }
        }
        self.drawn.insert(output.id, image);
    }
}

impl Image {
    fn row(&self, y: usize) -> &[u8] {
        &self.bytes[y * self.width * 4..(y + 1) * self.width * 4]
    }

    fn pixel(&self, x: usize, y: usize) -> &[u8] {
        &self.row(y)[x * 4..x * 4 + 4]
    }
}

/// The first pixel that differs between two images and lies in no rectangle of `damage`. Whole
/// runs of a row are compared at once: a frame of 3840 × 2160 holds 33 MB.
fn changed_outside(last: &Image, now: &Image, damage: &[PixelRect]) -> Option<(usize, usize)> {
    if last.width != now.width || last.bytes.len() != now.bytes.len() {
        return Some((0, 0));
    }
    let width = now.width;
    let mut damage: Vec<&PixelRect> = damage.iter().collect();
    damage.sort_unstable_by_key(|rect| rect.x);
    for y in 0..now.bytes.len() / (width * 4) {
        let (old, new) = (last.row(y), now.row(y));
        let mut from = 0;
        let in_row = damage.iter().filter(|rect| {
            let top = rect.y as usize;
            (top..top + rect.height as usize).contains(&y)
        });
        // Between the rectangles on this row, left to right, then past the last.
        let runs = in_row
            .map(|rect| (rect.x as usize, rect.x as usize + rect.width as usize))
            .chain([(width, width)]);
        for (start, end) in runs {
            if start > from && old[from * 4..start * 4] != new[from * 4..start * 4] {
                let x = (from..start).find(|x| old[x * 4..x * 4 + 4] != new[x * 4..x * 4 + 4]);
                return x.map(|x| (x, y));
            }
            from = from.max(end);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(width: usize, height: usize) -> Image {
        Image {
            width,
            bytes: vec![0; width * height * 4],
        }
    }

    fn rect(x: u32, y: u32, width: u32, height: u32) -> PixelRect {
        PixelRect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn a_pixel_changed_outside_the_damage_is_found() {
        let last = image(8, 4);
        let mut now = image(8, 4);
        now.bytes[(2 * 8 + 5) * 4] = 1;
        assert_eq!(changed_outside(&last, &now, &[]), Some((5, 2)));
        assert_eq!(changed_outside(&last, &now, &[rect(5, 2, 1, 1)]), None);
        // Two rectangles that overlap, in no order; the pixel is in neither, then in one.
        let around = [rect(6, 0, 2, 4), rect(0, 0, 5, 4), rect(1, 1, 2, 2)];
        assert_eq!(changed_outside(&last, &now, &around), Some((5, 2)));
        assert_eq!(changed_outside(&last, &now, &[rect(3, 2, 5, 1)]), None);
        assert_eq!(
            changed_outside(&last, &now, &[rect(5, 1, 1, 1)]),
            Some((5, 2))
        );
        assert_eq!(changed_outside(&last, &image(4, 8), &[]), Some((0, 0)));
    }
}
