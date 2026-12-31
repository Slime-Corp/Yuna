//! The arrow that Yuna draws itself, for a machine where no theme gives a cursor.

use crate::pictures::Picture;

/// Its outline, for a cursor of size [`DRAWN_FOR`]: the tip first, then down its left side.
const OUTLINE: [(f32, f32); 7] = [
    (0.0, 0.0),
    (0.0, 16.0),
    (3.7, 12.6),
    (6.2, 18.2),
    (8.9, 17.0),
    (6.7, 12.0),
    (11.9, 12.0),
];
const DRAWN_FOR: f32 = 24.0;
/// The width of the white edge around it, by which it shows over black too.
const EDGE: f32 = 1.2;
/// The largest size that it is drawn at, so that the event loop may draw it: 1.2 ms on a desktop's processor,
/// and 0.04 ms at 48.
const LARGEST_SIZE: u32 = 256;

/// An arrow for a cursor of `size` pixels, black with a white edge, whose tip points.
pub fn arrow(size: u32) -> Picture {
    let scale = size.clamp(1, LARGEST_SIZE) as f32 / DRAWN_FOR;
    // Of whole pixels, so that its left side is sharp.
    let edge = (EDGE * scale).round().max(1.0);
    let corners = OUTLINE.map(|(x, y)| (x * scale, y * scale));
    let side = |along: fn((f32, f32)) -> f32| {
        let farthest = corners.map(along).into_iter().fold(0.0, f32::max);
        (farthest + 2.0 * edge).ceil() as u32
    };
    let (width, height) = (side(|corner| corner.0), side(|corner| corner.1));
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let centre = (x as f32 + 0.5 - edge, y as f32 + 0.5 - edge);
            let distance = distance_to(&corners, centre);
            // How much of the pixel lies within `distance` of zero, to a good approximation.
            let covered = |distance: f32| (0.5 - distance).clamp(0.0, 1.0);
            let (whole, black) = (covered(distance - edge), covered(distance));
            let byte = |part: f32| (part * 255.0).round() as u8;
            let white = byte(whole - black);
            pixels.extend([white, white, white, byte(whole)]);
        }
    }
    Picture {
        width,
        height,
        hotspot: (edge as u32, edge as u32),
        delay_ms: 0,
        pixels,
    }
}

/// How far `point` is from the shape of these corners; less than zero inside it.
fn distance_to(corners: &[(f32, f32)], point: (f32, f32)) -> f32 {
    let mut nearest = f32::INFINITY;
    let mut is_inside = false;
    let mut from = corners[corners.len() - 1];
    for &to in corners {
        let side = (to.0 - from.0, to.1 - from.1);
        let away = (point.0 - from.0, point.1 - from.1);
        let length = side.0 * side.0 + side.1 * side.1;
        let along = ((away.0 * side.0 + away.1 * side.1) / length).clamp(0.0, 1.0);
        let gap = (away.0 - side.0 * along, away.1 - side.1 * along);
        nearest = nearest.min(gap.0.hypot(gap.1));
        // A line from the point to its right crosses the outline an odd number of times when it is inside.
        if (from.1 > point.1) != (to.1 > point.1) && away.0 < away.1 * side.0 / side.1 {
            is_inside = !is_inside;
        }
        from = to;
    }
    if is_inside { -nearest } else { nearest }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At each size its picture is whole, no colour is more than its alpha, and its tip is where the pointer is.
    #[test]
    fn it_is_a_picture_at_each_size() {
        for size in [0, 1, 7, 24, 36, 48, 100, 256, u32::MAX] {
            let it = arrow(size);
            assert_eq!(it.pixels.len(), (it.width * it.height * 4) as usize);
            let pixels = it.pixels.as_chunks::<4>().0;
            assert!(
                pixels
                    .iter()
                    .all(|it| it[..3].iter().all(|colour| *colour <= it[3]))
            );
            let row = |y: u32| &pixels[(y * it.width) as usize..][..it.width as usize];
            let (x, y) = it.hotspot;
            assert!(row(y)[x as usize][3] > 127, "the tip, at {size}");
            assert!(it.height <= size.clamp(1, 256) + 3, "at {size}");
        }
    }

    /// At the usual size its left side is a white line, then black, neither blurred.
    #[test]
    fn its_sides_are_sharp() {
        let it = arrow(24);
        let row = &it.pixels[(5 * it.width * 4) as usize..];
        assert_eq!(row[..8], [255, 255, 255, 255, 0, 0, 0, 255]);
    }
}
