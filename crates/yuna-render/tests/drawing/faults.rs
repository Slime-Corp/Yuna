//! What fails on demand ([`yuna_render::Fault`]): the device lost, no memory left, a submission
//! refused.

use std::time::Duration;

use yuna_colour::steps::BlendFormat;
use yuna_render::{Fault, RenderError, Renderer};
use yuna_types::{PixelRect, Rect};

use crate::common::{PATIENCE, Stage, all, assert_valid, draw, noise, read, renderer};

const SIZE: (u32, u32) = (64, 48);
const FORMAT: BlendFormat = BlendFormat::Unorm8;
const WHOLE: PixelRect = PixelRect {
    x: 0,
    y: 0,
    width: SIZE.0,
    height: SIZE.1,
};

fn covered() -> (Renderer, Stage, yuna_scene::NodeId) {
    let mut stage = Stage::new(SIZE, 120);
    let place = Rect::new(0.0, 0.0, f64::from(SIZE.0), f64::from(SIZE.1));
    let node = stage.surface(place, 1, noise(SIZE, 1, all(SIZE)));
    (renderer(&[FORMAT]), stage, node)
}

/// Everything asked of a lost device says so, at once; what was made on it goes without a wait; and
/// another renderer opened beside it draws the same scene.
#[test]
fn a_lost_device_says_so_to_all_and_another_draws_on() {
    let (mut lost, mut stage, _) = covered();
    let mut canvas = lost.canvas(SIZE, FORMAT, 2).expect("a canvas");
    let list = stage.latch().expect("a list");
    let mut readback = lost.waiter().readback(64 * 48 * 4).expect("memory");
    let (frame, before) = draw(&mut lost, &mut canvas, &list, &mut stage.buffers);
    let copy = lost
        .copy(&mut canvas, &frame, WHOLE, None, &mut readback)
        .expect("a copy");
    lost.fail(Fault::DeviceLost);

    let gone = RenderError::DeviceLost;
    assert!(!lost.is_lost(), "no call has said so");
    assert_eq!(lost.is_done(&frame), Err(gone.clone()));
    assert!(lost.is_lost());
    assert_eq!(lost.wait(&frame, PATIENCE), Err(gone.clone()));
    assert_eq!(lost.waiter().wait(copy, PATIENCE), Err(gone.clone()));
    assert_eq!(readback.pixels(), Err(gone.clone()));
    assert_eq!(
        lost.draw(&list, &mut canvas, &mut stage.buffers),
        Err(gone.clone())
    );
    assert_eq!(
        lost.copy(&mut canvas, &frame, WHOLE, None, &mut readback),
        Err(gone.clone())
    );
    assert_eq!(lost.canvas(SIZE, FORMAT, 1).err(), Some(gone.clone()));
    assert_eq!(lost.waiter().readback(64).err(), Some(gone));

    let mut other = renderer(&[FORMAT]);
    let mut canvas_of_other = other.canvas(SIZE, FORMAT, 1).expect("a canvas");
    let (_, after) = draw(&mut other, &mut canvas_of_other, &list, &mut stage.buffers);
    assert_eq!(before.differs(&after), None);
    let started = std::time::Instant::now();
    drop((canvas, readback, lost));
    assert!(started.elapsed() < Duration::from_secs(4), "no wait for it");
    assert_valid();
}

/// One submission refused: the frame fails, and the next is drawn whole and right.
#[test]
fn a_frame_whose_submission_is_refused_leaves_nothing_stale() {
    let (mut renderer, mut stage, node) = covered();
    let mut canvas = renderer.canvas(SIZE, FORMAT, 1).expect("a canvas");
    let list = stage.latch().expect("a list");
    draw(&mut renderer, &mut canvas, &list, &mut stage.buffers);
    stage.give_back(list);

    stage.attach(node, 1, noise(SIZE, 2, all(SIZE)), &[all(SIZE)]);
    let list = stage.latch().expect("a list");
    renderer.fail(Fault::Submission);
    assert!(matches!(
        renderer.draw(&list, &mut canvas, &mut stage.buffers),
        Err(RenderError::Vulkan { .. })
    ));
    let (frame, image) = draw(&mut renderer, &mut canvas, &list, &mut stage.buffers);
    assert_eq!(frame.missing, 0);
    assert_eq!(image.departs_from(&list, &stage.buffers), None);

    // A copy refused leaves its memory ready for another.
    let mut readback = renderer.waiter().readback(64 * 48 * 4).expect("memory");
    renderer.fail(Fault::Submission);
    assert!(matches!(
        renderer.copy(&mut canvas, &frame, WHOLE, None, &mut readback),
        Err(RenderError::Vulkan { .. })
    ));
    let copy = renderer
        .copy(&mut canvas, &frame, WHOLE, None, &mut readback)
        .expect("a copy");
    renderer.waiter().wait(copy, PATIENCE).expect("the copy");
    let expected = renderer.read(&mut canvas, &frame, WHOLE).expect("read");
    assert!(readback.pixels().expect("done") == expected);
    assert_valid();
}

/// Of two buffers to copy, the memory left holds one: the larger alone is missing, and comes once
/// there is memory again.
#[test]
fn without_memory_for_all_the_copies_the_largest_buffer_alone_is_missing() {
    let size = (512, 256);
    let mut stage = Stage::new(size, 120);
    let large = noise((384, 256), 1, all((384, 256)));
    let small = noise((128, 128), 2, all((128, 128)));
    stage.surface(Rect::new(0.0, 0.0, 384.0, 256.0), 1, large);
    stage.surface(Rect::new(384.0, 0.0, 128.0, 128.0), 2, small.clone());
    let mut renderer = renderer(&[FORMAT]);
    let mut canvas = renderer.canvas(size, FORMAT, 1).expect("a canvas");
    let list = stage.latch().expect("a list");
    renderer.fail(Fault::NoTransferMemoryPast(128 << 10));
    let frame = renderer
        .draw(&list, &mut canvas, &mut stage.buffers)
        .expect("a frame");
    renderer.fail(Fault::NoTransferMemoryPast(u64::MAX));
    let image = read(&mut renderer, &mut canvas, &frame);
    assert_eq!(frame.missing, 1);
    assert_eq!(image.at(10, 10), [0, 0, 0, 255], "the large one, missing");
    let opaque = |[red, green, blue, _]: [u16; 4]| [red, green, blue, 255];
    assert_eq!(image.at(384 + 60, 60), opaque(small.at(60, 60)));

    let (frame, image) = draw(&mut renderer, &mut canvas, &list, &mut stage.buffers);
    assert_eq!(frame.missing, 0);
    assert_eq!(image.departs_from(&list, &stage.buffers), None);
    assert_valid();
}

/// A readback there is no memory for is refused, and the renderer draws on.
#[test]
fn a_readback_without_memory_is_refused() {
    let (renderer, _, _) = covered();
    renderer.fail(Fault::NoTransferMemoryPast(1 << 10));
    let refused = renderer.waiter().readback(1 << 20);
    assert_eq!(refused.err(), Some(RenderError::OutOfMemory));
    assert_valid();
}

/// A canvas says whether the GPU still uses it, a copy of it included: dropped then, it is waited for.
#[test]
fn a_canvas_is_in_use_until_its_last_copy_is_over() {
    let (mut renderer, mut stage, _) = covered();
    let mut canvas = renderer.canvas(SIZE, FORMAT, 1).expect("a canvas");
    assert!(canvas.is_unused());
    let list = stage.latch().expect("a list");
    let mut readback = renderer.waiter().readback(64 * 48 * 4).expect("memory");
    let (frame, _) = draw(&mut renderer, &mut canvas, &list, &mut stage.buffers);
    renderer.wait(&frame, PATIENCE).expect("drawn");
    assert!(canvas.is_unused());
    renderer.fail(Fault::Hang(true));
    let copy = renderer
        .copy(&mut canvas, &frame, WHOLE, None, &mut readback)
        .expect("a copy");
    assert_eq!(renderer.is_done(&frame), Ok(true), "its drawing is over");
    assert!(!canvas.is_unused());
    renderer.fail(Fault::Hang(false));
    renderer.waiter().wait(copy, PATIENCE).expect("copied");
    assert!(canvas.is_unused());
}
