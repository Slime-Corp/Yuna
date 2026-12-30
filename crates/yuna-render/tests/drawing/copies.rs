//! Copies of a frame's pixels given to the GPU without waiting: into memory the processor reads,
//! and into a client's dmabuf.

use drm_fourcc::{DrmFourcc, DrmModifier};
use yuna_colour::steps::BlendFormat;
use yuna_render::{Canvas, Frame, Over, RenderError, Renderer};
use yuna_types::{PixelRect, Rect};

use crate::common::{
    PATIENCE, Shared, SharedMemory, Stage, all, assert_valid, draw, imports, noise, renderer,
    stride,
};

const SIZE: (u32, u32) = (64, 48);
const FORMAT: BlendFormat = BlendFormat::Unorm8;
const WHOLE: PixelRect = PixelRect {
    x: 0,
    y: 0,
    width: SIZE.0,
    height: SIZE.1,
};

/// A renderer, and a stage whose view one surface covers.
fn covered(seed: u32) -> (Renderer, Stage, yuna_scene::NodeId) {
    let mut stage = Stage::new(SIZE, 120);
    let place = Rect::new(0.0, 0.0, f64::from(SIZE.0), f64::from(SIZE.1));
    let node = stage.surface(place, 1, noise(SIZE, seed, all(SIZE)));
    (renderer(&[FORMAT]), stage, node)
}

/// Memory for a client's image of `size`, every byte 0xA5, and its rows' stride.
fn target(size: (u32, u32)) -> Shared {
    let stride = stride(size.0 * 4);
    let bytes = stride * size.1;
    let mut memory = SharedMemory::of(u64::from(bytes));
    memory.write(&vec![0xA5; bytes as usize]);
    Shared {
        memory,
        size,
        format: DrmFourcc::Xrgb8888,
        offset: 0,
        stride,
    }
}

/// The copy is asked for, then the one image of the canvas is drawn again at once: the copy holds
/// the frame it was asked of.
#[test]
fn a_copy_not_waited_for_keeps_the_pixels_of_its_frame() {
    let (mut renderer, mut stage, node) = covered(1);
    let mut canvas = renderer.canvas(SIZE, FORMAT, 1).expect("a canvas");
    let part = PixelRect {
        x: 3,
        y: 5,
        width: 40,
        height: 30,
    };
    for seed in 2..12 {
        let list = stage.latch().expect("a list");
        let (frame, _) = draw(&mut renderer, &mut canvas, &list, &mut stage.buffers);
        let expected = renderer
            .read(&mut canvas, &frame, part)
            .expect("its pixels");
        let mut readback = renderer.waiter().readback(expected.len()).expect("memory");
        let copy = renderer
            .copy(&mut canvas, &frame, part, None, &mut readback)
            .expect("a copy");
        stage.give_back(list);

        let again = noise(SIZE, seed, all(SIZE));
        stage.attach(node, 1, again, &[all(SIZE)]);
        let list = stage.latch().expect("another list");
        let next = renderer
            .draw(&list, &mut canvas, &mut stage.buffers)
            .expect("the image, free: a copy does not hold it");
        renderer.waiter().wait(copy, PATIENCE).expect("the copy");
        assert!(readback.pixels().expect("done") == expected);
        renderer.wait(&next, PATIENCE).expect("the next frame");
        stage.give_back(list);
        stage.attach(node, 1, noise(SIZE, seed + 100, all(SIZE)), &[all(SIZE)]);
    }
    assert_valid();
}

/// One readback serves copy after copy, of its size or less, once the last is done.
#[test]
fn a_readback_is_used_again_and_refuses_what_it_cannot_hold() {
    let (mut renderer, mut stage, _) = covered(1);
    let mut canvas = renderer.canvas(SIZE, FORMAT, 1).expect("a canvas");
    let list = stage.latch().expect("a list");
    let (frame, _) = draw(&mut renderer, &mut canvas, &list, &mut stage.buffers);
    let bytes = SIZE.0 as usize * SIZE.1 as usize * 4;
    let mut readback = renderer.waiter().readback(bytes).expect("memory");
    assert!(readback.holds(bytes) && !readback.holds(bytes + 4));
    assert_eq!(readback.pixels(), Ok(&[][..]), "nothing copied yet");
    for part in [
        WHOLE,
        PixelRect {
            width: 8,
            height: 4,
            ..WHOLE
        },
    ] {
        let copy = renderer
            .copy(&mut canvas, &frame, part, None, &mut readback)
            .expect("a copy");
        renderer.waiter().wait(copy, PATIENCE).expect("the copy");
        let expected = renderer.read(&mut canvas, &frame, part).expect("read");
        assert!(readback.pixels().expect("done") == expected);
    }
    let mut small = renderer.waiter().readback(16).expect("memory");
    assert!(matches!(
        renderer.copy(&mut canvas, &frame, WHOLE, None, &mut small),
        Err(RenderError::BadSize { .. })
    ));
    let mut foreign = self::renderer(&[FORMAT])
        .waiter()
        .readback(bytes)
        .expect("memory");
    assert_eq!(
        renderer.copy(&mut canvas, &frame, WHOLE, None, &mut foreign),
        Err(RenderError::Foreign)
    );
    assert_valid();
}

/// Dropped while the GPU still writes to it, a readback waits, and so does its canvas.
#[test]
fn a_copy_dropped_at_once_is_not_freed_under_the_gpu() {
    let (mut renderer, mut stage, _) = covered(1);
    let list = stage.latch().expect("a list");
    for _ in 0..20 {
        let mut canvas = renderer.canvas(SIZE, FORMAT, 1).expect("a canvas");
        let (frame, _) = draw(&mut renderer, &mut canvas, &list, &mut stage.buffers);
        let bytes = SIZE.0 as usize * SIZE.1 as usize * 4;
        let mut readback = renderer.waiter().readback(bytes).expect("memory");
        renderer
            .copy(&mut canvas, &frame, WHOLE, None, &mut readback)
            .expect("a copy");
        drop(canvas);
        drop(readback);
    }
    assert_eq!(renderer.memory().targets, 0);
    assert_valid();
}

/// A client's dmabuf takes the pixels a readback would, wherever they lie in the frame.
#[test]
fn a_frame_is_copied_into_a_clients_dmabuf() {
    let (mut renderer, mut stage, _) = covered(1);
    if !imports(&renderer) {
        return;
    }
    assert!(renderer.dmabuf_copy_formats().iter().any(|format| {
        format.code == DrmFourcc::Xrgb8888 && format.modifier == DrmModifier::Linear
    }));
    let mut canvas = renderer.canvas(SIZE, FORMAT, 1).expect("a canvas");
    let list = stage.latch().expect("a list");
    let (frame, _) = draw(&mut renderer, &mut canvas, &list, &mut stage.buffers);
    let parts = [
        WHOLE,
        PixelRect {
            x: 10,
            y: 7,
            width: 33,
            height: 21,
        },
    ];
    for part in parts {
        let mut shared = target((part.width, part.height));
        let mut into = renderer
            .dmabuf_target(&shared.dmabuf())
            .expect("a dmabuf to copy into");
        // Twice: the first copy leaves it to its client, the second takes it back.
        for _ in 0..2 {
            let copy = renderer
                .copy_to_dmabuf(&mut canvas, &frame, part, None, &mut into)
                .expect("a copy");
            renderer.waiter().wait(copy, PATIENCE).expect("the copy");
        }
        drop(into);
        assert_eq!(renderer.memory().imported, 0);
        let expected = renderer.read(&mut canvas, &frame, part).expect("read");
        let rows = expected.chunks_exact(part.width as usize * 4);
        for (row, held) in rows.zip(shared.memory.read().chunks(shared.stride as usize)) {
            // The fourth byte means nothing in either.
            let colours = |bytes: &[u8]| -> Vec<[u8; 3]> {
                let pixels = bytes.as_chunks::<4>().0.iter();
                pixels
                    .map(|&[blue, green, red, _]| [blue, green, red])
                    .collect()
            };
            assert_eq!(colours(row), colours(&held[..row.len()]));
        }
    }
    assert_valid();
}

fn laid_at<'a>(canvas: &'a mut Canvas, frame: &'a Frame, at: (u32, u32)) -> Over<'a> {
    Over { canvas, frame, at }
}

/// A frame laid over a copy takes the place of what is under it, cut to the copy; one that lies
/// wholly outside changes nothing.
#[test]
fn a_frame_is_laid_over_a_copy_of_another() {
    const SMALL: (u32, u32) = (16, 12);
    let (mut renderer, mut stage, _) = covered(1);
    let mut canvas = renderer.canvas(SIZE, FORMAT, 1).expect("a canvas");
    let list = stage.latch().expect("a list");
    let (frame, _) = draw(&mut renderer, &mut canvas, &list, &mut stage.buffers);
    let mut above = Stage::new(SMALL, 120);
    let place = Rect::new(0.0, 0.0, f64::from(SMALL.0), f64::from(SMALL.1));
    above.surface(place, 1, noise(SMALL, 7, all(SMALL)));
    let mut small = renderer.canvas(SMALL, FORMAT, 1).expect("a small canvas");
    let list = above.latch().expect("a list");
    let (laid, _) = draw(&mut renderer, &mut small, &list, &mut above.buffers);
    let whole = PixelRect {
        x: 0,
        y: 0,
        width: SMALL.0,
        height: SMALL.1,
    };
    let laid_pixels = renderer.read(&mut small, &laid, whole).expect("read");
    let part = PixelRect {
        x: 10,
        y: 7,
        width: 33,
        height: 21,
    };
    let pixel = |x: u32, y: u32, width: u32| {
        let at = (y * width + x) as usize * 4;
        at..at + 3
    };
    // Inside the copy, past its left and top edges, past the others, and outside it.
    for at in [(15, 10), (3, 2), (40, 25), (50, 40)] {
        let mut expected = renderer.read(&mut canvas, &frame, part).expect("read");
        for (y, x) in (0..SMALL.1).flat_map(|y| (0..SMALL.0).map(move |x| (y, x))) {
            let (Some(left), Some(top)) = (
                (at.0 + x).checked_sub(part.x),
                (at.1 + y).checked_sub(part.y),
            ) else {
                continue;
            };
            if left < part.width && top < part.height {
                let from = &laid_pixels[pixel(x, y, SMALL.0)];
                expected[pixel(left, top, part.width)].copy_from_slice(from);
            }
        }
        let colours = |row: &[u8]| -> Vec<[u8; 3]> {
            let pixels = row.as_chunks::<4>().0.iter();
            pixels.map(|&[b, g, r, _]| [b, g, r]).collect()
        };
        let mut readback = renderer.waiter().readback(expected.len()).expect("memory");
        let copy = renderer
            .copy(
                &mut canvas,
                &frame,
                part,
                Some(laid_at(&mut small, &laid, at)),
                &mut readback,
            )
            .expect("a copy");
        renderer.waiter().wait(copy, PATIENCE).expect("the copy");
        let pixels = readback.pixels().expect("done");
        assert!(colours(pixels) == colours(&expected), "laid at {at:?}");
        if !imports(&renderer) {
            continue;
        }
        let mut shared = target((part.width, part.height));
        let mut into = renderer.dmabuf_target(&shared.dmabuf()).expect("a dmabuf");
        let copy = renderer
            .copy_to_dmabuf(
                &mut canvas,
                &frame,
                part,
                Some(laid_at(&mut small, &laid, at)),
                &mut into,
            )
            .expect("a copy");
        renderer.waiter().wait(copy, PATIENCE).expect("the copy");
        drop(into);
        let rows = expected.chunks_exact(part.width as usize * 4);
        for (row, held) in rows.zip(shared.memory.read().chunks(shared.stride as usize)) {
            assert_eq!(colours(row), colours(&held[..row.len()]));
        }
    }
    assert_valid();
}

/// What a client says of a buffer to copy into is checked as for one it shows, and its size must be
/// the part's.
#[test]
fn a_dmabuf_that_cannot_take_a_copy_is_refused() {
    let (mut renderer, mut stage, _) = covered(1);
    if !imports(&renderer) {
        return;
    }
    let mut canvas = renderer.canvas(SIZE, FORMAT, 1).expect("a canvas");
    let list = stage.latch().expect("a list");
    let (frame, _) = draw(&mut renderer, &mut canvas, &list, &mut stage.buffers);
    let shared = target(SIZE);
    let mut unknown = shared.dmabuf();
    unknown.format.modifier = DrmModifier::from(0xFF00_0000_0000_0001);
    let mut deep = shared.dmabuf();
    deep.format.code = DrmFourcc::Xrgb2101010;
    let mut tall = shared.dmabuf();
    tall.size.1 = 4_096;
    for refused in [unknown, deep, tall] {
        assert!(matches!(
            renderer.dmabuf_target(&refused),
            Err(RenderError::Refused(_))
        ));
    }
    let mut into = renderer.dmabuf_target(&shared.dmabuf()).expect("a target");
    let part = PixelRect { width: 8, ..WHOLE };
    assert!(matches!(
        renderer.copy_to_dmabuf(&mut canvas, &frame, part, None, &mut into),
        Err(RenderError::BadSize { .. })
    ));
    drop(into);
    assert_eq!(renderer.memory().imported, 0);
    assert_valid();
}
