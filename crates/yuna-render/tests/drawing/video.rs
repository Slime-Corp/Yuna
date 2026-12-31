//! Pictures in luma and chroma, as video decoders give them, against a plain model of what each pixel
//! shows of them.

use std::os::fd::AsFd;

use drm_fourcc::DrmFourcc;
use yuna_colour::steps::BlendFormat;
use yuna_colour::video::{ChromaSite, Matrix, Range, VideoCoding};
use yuna_render::{Dmabuf, Fault, RenderError, Renderer, recoloured};
use yuna_scene::{Content, Entry, RenderList};
use yuna_types::{BufferRect, BufferSourceRect, Rect, Transform};

use crate::common::{
    Image, PATIENCE, Stage, Video, all, assert_valid, contains, footprint, imports, neighbours,
    noise, renderer, unnamed_file,
};

const FORMATS: [DrmFourcc; 2] = [DrmFourcc::Nv12, DrmFourcc::P010];
const SIZE: (u32, u32) = (40, 30);
const VIEW: (u32, u32) = (96, 72);

/// The matrix of a picture whose client says nothing: BT.709's in 8 bits, BT.2020's in 10.
fn habit(format: DrmFourcc) -> Matrix {
    match format {
        DrmFourcc::P010 => Matrix::Bt2020,
        _ => Matrix::Bt709,
    }
}

/// What the pixel (`x`, `y`) of a view shows of `video` by `entry`: red, green and blue from 0 to 1.
fn expected(entry: &Entry, video: &Video, (x, y): (u32, u32)) -> [f64; 3] {
    let Content::Buffer { source, .. } = entry.content else {
        panic!("a buffer");
    };
    let (u, v) = entry
        .buffer_point(f64::from(x) + 0.5, f64::from(y) + 0.5)
        .expect("a buffer's point");
    let place = entry.destination;
    let (across, down) = if entry.transform.swaps_axes() {
        (f64::from(place.height), f64::from(place.width))
    } else {
        (f64::from(place.width), f64::from(place.height))
    };
    let ratio = (source.w / across, source.h / down);
    let shrinks = ratio.0 >= 1.0 && ratio.1 >= 1.0 && (source.w, source.h) != (across, down);
    let luma_weights = |at, ratio, start: f64, length: f64| match shrinks {
        true => footprint(at, ratio, start, start + length),
        false => neighbours(at, start, start + length),
    };
    // Where nothing is said, on the left column of the two that share it, and between the two rows.
    let (right, down) = match video.coding.site {
        None | Some(ChromaSite::Left) => (0.0, 0.5),
        Some(ChromaSite::Centre) => (0.5, 0.5),
        Some(ChromaSite::TopLeft) => (0.0, 0.0),
        Some(ChromaSite::Top) => (0.5, 0.0),
        Some(ChromaSite::BottomLeft) => (0.0, 1.0),
        Some(ChromaSite::Bottom) => (0.5, 1.0),
    };
    let (chroma_u, chroma_v) = ((u + 0.5 - right) / 2.0, (v + 0.5 - down) / 2.0);
    let chroma_weights = |at, ratio: f64, start: f64, length: f64| {
        let (start, end) = ((start / 2.0).floor(), ((start + length) / 2.0).ceil());
        match shrinks {
            true => footprint(at, (ratio.min(4.0) / 2.0).max(1.0), start, end),
            false => neighbours(at, start, end),
        }
    };
    let width = video.size.0.next_multiple_of(2);
    let mean = |columns: &[(u32, f64)], rows: &[(u32, f64)], code: &dyn Fn(u32, u32) -> f64| {
        let mut sum = 0.0;
        for &(row, weight_y) in rows {
            for &(column, weight_x) in columns {
                // A neighbour of no weight may lie past the last.
                if weight_x * weight_y > 0.0 {
                    sum += weight_x * weight_y * code(column, row);
                }
            }
        }
        sum
    };
    // The codes of 8 bits: a quarter of those of 10.
    let (unit, last) = match video.format {
        DrmFourcc::P010 => (4.0, 1023.0 / 4.0),
        _ => (1.0, 255.0),
    };
    let columns = luma_weights(u, ratio.0, source.x, source.w);
    let rows = luma_weights(v, ratio.1, source.y, source.h);
    let luma = mean(&columns, &rows, &|x, y| {
        f64::from(video.luma[(y * width + x) as usize]) / unit
    });
    let columns = chroma_weights(chroma_u, ratio.0, source.x, source.w);
    let rows = chroma_weights(chroma_v, ratio.1, source.y, source.h);
    let [cb, cr] = [0, 1].map(|which| {
        mean(&columns, &rows, &|x, y| {
            f64::from(video.chroma[(y * (width / 2) + x) as usize][which]) / unit
        })
    });
    let codes = video.coding.codes;
    let (matrix, range) = codes.unwrap_or((habit(video.format), Range::Limited));
    let (black, white, spread) = match range {
        Range::Limited => (16.0, 235.0, 224.0),
        Range::Full => (0.0, last, last),
    };
    let luma = (luma - black) / (white - black);
    let [cb, cr] = [cb, cr].map(|code| (code - 128.0) / spread);
    let [red_part, blue_part] = matrix.red_and_blue();
    let red = luma + 2.0 * (1.0 - red_part) * cr;
    let blue = luma + 2.0 * (1.0 - blue_part) * cb;
    let green = (luma - red_part * red - blue_part * blue) / (1.0 - red_part - blue_part);
    [red, green, blue].map(|colour| colour.clamp(0.0, 1.0))
}

/// The farthest that a pixel of `image` lies from the model of the first entry of `list`, in levels.
fn farthest(image: &Image, list: &RenderList, video: &Video) -> f64 {
    let entry = &list.entries()[0];
    let mut farthest = 0.0f64;
    for y in 0..VIEW.1 {
        for x in 0..VIEW.0 {
            let expected = match contains(&entry.visible, x, y) {
                true => expected(entry, video, (x, y)),
                false => [0.0; 3],
            };
            for (drawn, expected) in image.at(x, y).into_iter().zip(expected) {
                farthest = farthest.max((f64::from(drawn) - expected * image.highest).abs());
            }
        }
    }
    farthest
}

fn draw(renderer: &mut Renderer, stage: &mut Stage) -> (RenderList, Image) {
    let list = stage.latch().expect("a list");
    let mut canvas = renderer
        .canvas(VIEW, stage.config.target.format(), 1)
        .expect("a canvas");
    let (frame, image) = crate::common::draw(renderer, &mut canvas, &list, &mut stage.buffers);
    assert_eq!(frame.missing, 0);
    (list, image)
}

/// In each format, blended in 8 bits and in 10; at its own size, larger, smaller, stretched, turned, and
/// a part of it alone.
#[test]
fn a_video_shows_the_colours_that_its_codes_stand_for() {
    let mut renderer = renderer(&[BlendFormat::Unorm8, BlendFormat::Unorm10]);
    if !imports(&renderer) {
        return;
    }
    let own = (40.0, 30.0);
    let part = BufferSourceRect {
        x: 5.0,
        y: 3.0,
        w: 20.0,
        h: 15.0,
    };
    let cases = [
        ("its own size", own, None, Transform::Normal),
        ("larger", (87.0, 65.0), None, Transform::Normal),
        ("smaller", (27.0, 19.0), None, Transform::Normal),
        ("much smaller", (9.0, 7.0), None, Transform::Normal),
        ("wider and lower", (80.0, 20.0), None, Transform::Normal),
        ("turned", (30.0, 40.0), None, Transform::Rotate90),
        ("a part", (20.0, 15.0), Some(part), Transform::Normal),
        (
            "a part, larger",
            (50.0, 33.0),
            Some(part),
            Transform::Normal,
        ),
        (
            "a part, smaller",
            (11.0, 8.0),
            Some(part),
            Transform::Normal,
        ),
    ];
    for format in FORMATS {
        for blend in [BlendFormat::Unorm8, BlendFormat::Unorm10] {
            for (what, (w, h), source, transform) in cases {
                let mut stage = Stage::with(VIEW, 120, Transform::Normal, blend);
                let video = Video::noise(format, SIZE, 7, 24);
                let node = stage.video(Rect::new(4.0, 3.0, w, h), 1, video);
                stage.batch.set_source(node, source);
                stage.batch.set_buffer_transform(node, transform);
                let (list, image) = draw(&mut renderer, &mut stage);
                let video = &stage.buffers.videos[&stage.name(1)];
                let farthest = farthest(&image, &list, video);
                // One level that rounding loses. Where the device's filter mixes texels, four in 255 of
                // luma and chroma together: it cuts its weights to 8 bits, and lavapipe the texels of
                // 8 bits that it mixes.
                let filtered = !what.contains("smaller");
                let lost = if filtered {
                    4.0 / 255.0 * image.highest
                } else {
                    1.0
                };
                assert!(
                    farthest <= lost,
                    "{format:?} in {blend:?}, {what}: {farthest:.2} levels away"
                );
                stage.give_back(list);
            }
        }
    }
    assert_valid();
}

/// What its client says of its codes is what they are read by: each matrix with each range, and each place
/// where its chroma may have been taken.
#[test]
fn a_video_is_read_as_its_client_says_that_it_is_coded() {
    let mut renderer = renderer(&[BlendFormat::Unorm8]);
    if !imports(&renderer) {
        return;
    }
    let matrices = [Matrix::Bt601, Matrix::Bt709, Matrix::Bt2020];
    let codes = matrices.map(|matrix| [Range::Limited, Range::Full].map(|range| (matrix, range)));
    let coded = codes.into_iter().flatten().map(|codes| VideoCoding {
        codes: Some(codes),
        site: None,
    });
    let sited = ChromaSite::ALL.map(|site| VideoCoding {
        codes: None,
        site: Some(site),
    });
    let codings: Vec<VideoCoding> = coded.chain(sited).collect();
    for format in FORMATS {
        for &coding in &codings {
            for (w, h, lost) in [(87.0, 65.0, 4.0), (27.0, 19.0, 1.0)] {
                let mut stage = Stage::new(VIEW, 120);
                let mut video = Video::noise(format, SIZE, 7, 24);
                video.coding = coding;
                stage.video(Rect::new(4.0, 3.0, w, h), 1, video);
                let (list, image) = draw(&mut renderer, &mut stage);
                let video = &stage.buffers.videos[&stage.name(1)];
                let farthest = farthest(&image, &list, video);
                assert!(
                    farthest <= lost,
                    "{format:?} as {coding:?} at {w} x {h}: {farthest:.2} levels away"
                );
                stage.give_back(list);
            }
        }
    }
    assert_valid();
}

/// One of an odd size shows its own pixels alone, though its last ones share their chroma with none.
#[test]
fn a_video_of_an_odd_size_shows_its_own_pixels() {
    let mut renderer = renderer(&[BlendFormat::Unorm8]);
    if !imports(&renderer) {
        return;
    }
    for format in FORMATS {
        for (width, height) in [(39, 29), (1, 1)] {
            let mut stage = Stage::new(VIEW, 120);
            let video = Video::noise(format, (width, height), 11, 0);
            let place = Rect::new(4.0, 3.0, f64::from(width), f64::from(height));
            stage.video(place, 1, video);
            let (list, image) = draw(&mut renderer, &mut stage);
            let farthest = farthest(&image, &list, &stage.buffers.videos[&stage.name(1)]);
            assert!(farthest <= 4.0, "{format:?}, {width}: {farthest:.2}");
            stage.give_back(list);
        }
    }
    let memory = renderer.memory();
    assert!(memory.imported > 0 && memory.textures == 0, "{memory:?}");
    drop(renderer);
    assert_valid();
}

/// Pipelines that did not compile are tried again by the frames that show a video, which is missing until
/// then; not for ever.
#[test]
fn videos_pipelines_that_failed_are_tried_again() {
    for (times, missing) in [(2, [2, 0, 0]), (3, [2, 2, 2])] {
        let mut renderer = renderer(&[BlendFormat::Unorm8]);
        if !imports(&renderer) {
            return;
        }
        renderer.fail(Fault::NoVideoPipelines(times));
        let compiler = renderer.video_compiler().expect("a compiler");
        assert_eq!(compiler.run(), Err(RenderError::OutOfMemory));
        assert!(!renderer.is_ready_for_videos());
        let mut stage = Stage::new(VIEW, 120);
        let video = Video::noise(DrmFourcc::Nv12, SIZE, 7, 24);
        stage.video(Rect::new(4.0, 3.0, 40.0, 30.0), 1, video);
        // A second one, which costs its frame no other try.
        let beside = Video::noise(DrmFourcc::Nv12, SIZE, 8, 24);
        stage.video(Rect::new(50.0, 3.0, 40.0, 30.0), 2, beside);
        let list = stage.latch().expect("a list");
        let mut canvas = renderer
            .canvas(VIEW, BlendFormat::Unorm8, 1)
            .expect("a canvas");
        let missed = missing.map(|_| {
            let drawn = renderer.draw(&list, &mut canvas, &mut stage.buffers);
            let frame = drawn.expect("a frame");
            renderer.wait(&frame, PATIENCE).expect("the frame done");
            frame.missing
        });
        assert_eq!(missed, missing, "{times} failures");
        assert_eq!(renderer.is_ready_for_videos(), missing[2] == 0);
        if missing[2] > 0 {
            // The device compiles again: too late, until the next renderer.
            renderer.fail(Fault::NoVideoPipelines(0));
            let compiler = renderer.video_compiler().expect("a compiler");
            assert!(matches!(compiler.run(), Err(RenderError::Unsupported(_))));
        }
        stage.give_back(list);
    }
    assert_valid();
}

/// Only what `recoloured` says of a change is drawn again: the frame is the one drawn whole, to the bit.
#[test]
fn a_video_changed_in_part_leaves_no_old_colour_around_the_change() {
    let mut renderer = renderer(&[BlendFormat::Unorm8]);
    if !imports(&renderer) {
        return;
    }
    // The pixel changed: at a corner, inside, at the last one; each with the three that share its chroma.
    for (x, y) in [(0, 0), (13, 10), (20, 17), (39, 29)] {
        for (w, h) in [(40.0, 30.0), (50.0, 37.0), (80.0, 60.0), (27.0, 19.0)] {
            let mut stage = Stage::new(VIEW, 120);
            let seen = |seed| {
                Video::of(DrmFourcc::Nv12, SIZE, 0, move |column, row| {
                    if (column, row) == (x / 2, y / 2) {
                        seed
                    } else {
                        1
                    }
                })
            };
            let node = stage.video(Rect::new(4.0, 3.0, w, h), 1, seen(1));
            let mut canvas = renderer
                .canvas(VIEW, stage.config.target.format(), 1)
                .expect("a canvas");
            let list = stage.latch().expect("a list");
            crate::common::draw(&mut renderer, &mut canvas, &list, &mut stage.buffers);
            stage.give_back(list);

            let changed = BufferRect {
                x: x / 2 * 2,
                y: y / 2 * 2,
                width: 2,
                height: 2,
            };
            let changed = recoloured(DrmFourcc::Nv12, changed, SIZE);
            stage.attach_video(node, 2, seen(2), &[changed]);
            let list = stage.latch().expect("a list");
            let from_damage =
                crate::common::draw(&mut renderer, &mut canvas, &list, &mut stage.buffers).1;
            let mut fresh = renderer
                .canvas(VIEW, stage.config.target.format(), 1)
                .expect("a canvas");
            let whole = crate::common::draw(&mut renderer, &mut fresh, &list, &mut stage.buffers).1;
            let differs = from_damage.differs(&whole);
            assert_eq!(differs, None, "({x}, {y}) shown at {w} x {h}");
            stage.give_back(list);
        }
    }
    assert_valid();
}

/// Opaque whatever its groups do, it lets through what is behind by their opacity alone; and a texture
/// drawn after it, in the set of descriptors that it leaves, is read as its own.
#[test]
fn a_faded_video_is_joined_as_any_other_buffer() {
    let mut renderer = renderer(&[BlendFormat::Unorm8]);
    if !imports(&renderer) {
        return;
    }
    let place = Rect::new(4.0, 3.0, 40.0, 30.0);
    let whole = |renderer: &mut Renderer, opacity: f32| {
        let mut stage = Stage::new(VIEW, 120);
        let video = Video::noise(DrmFourcc::P010, SIZE, 5, 0);
        let node = stage.video(place, 1, video);
        stage.batch.set_opacity(node, opacity);
        let (list, image) = draw(renderer, &mut stage);
        stage.give_back(list);
        renderer.forget(stage.name(1));
        renderer.collect();
        image
    };
    let (plain, faded) = (whole(&mut renderer, 1.0), whole(&mut renderer, 0.5));
    for (plain, faded) in plain.pixels.iter().zip(&faded.pixels) {
        for (plain, faded) in plain.iter().zip(faded).take(3) {
            assert!(faded.abs_diff(plain / 2) <= 1, "{faded} of {plain}");
        }
    }
    let mut stage = Stage::new(VIEW, 120);
    stage.surface(place, 1, noise(SIZE, 3, all(SIZE)));
    let (list, image) = draw(&mut renderer, &mut stage);
    assert_eq!(image.departs_from(&list, &stage.buffers), None);
    stage.give_back(list);
    assert_valid();
}

/// Whatever its client says of either plane is refused before the driver relies on it.
#[test]
fn a_video_that_is_not_what_its_client_says_is_refused() {
    let renderer = renderer(&[BlendFormat::Unorm8]);
    if !imports(&renderer) {
        return;
    }
    // Rows of whole pages, so that a row more is past the end on any device.
    let size = (4096, 64);
    let video = Video::noise(DrmFourcc::Nv12, size, 1, 0);
    assert_eq!(renderer.check_dmabuf(&video.dmabuf()), Ok(()));
    let empty = unnamed_file();
    let other = Video::noise(DrmFourcc::Nv12, size, 2, 0);
    type Change<'a> = Box<dyn FnOnce(&mut Dmabuf<'a>) + 'a>;
    let changes: [(&str, Change<'_>); 9] = [
        ("no chroma", Box::new(|it| it.planes.truncate(1))),
        (
            "a plane too many",
            Box::new(|it| it.planes.push(it.planes[1])),
        ),
        ("two rows too many", Box::new(|it| it.size.1 += 2)),
        (
            "rows of chroma that overlap",
            Box::new(|it| it.planes[1].stride -= 1),
        ),
        (
            "chroma past its file's end",
            Box::new(|it| it.planes[1].offset += 65 * 4096),
        ),
        (
            "no chroma in its file",
            Box::new(|it| it.planes[1].file = empty.as_fd()),
        ),
        (
            "its chroma in another file",
            Box::new(|it| it.planes[1].file = other.memory.shared()),
        ),
        (
            "numbers of 10 bits in as many bytes",
            Box::new(|it| it.format.code = DrmFourcc::P010),
        ),
        (
            "as many as a side counts",
            Box::new(|it| it.size = (u32::MAX, u32::MAX)),
        ),
    ];
    for (what, change) in changes {
        let mut dmabuf = video.dmabuf();
        change(&mut dmabuf);
        let answer = renderer.check_dmabuf(&dmabuf);
        assert!(
            matches!(answer, Err(RenderError::Refused(_))),
            "{what}: {answer:?}"
        );
    }
    assert_eq!(renderer.memory().imported, 0);
    drop(renderer);
    assert_valid();
}
