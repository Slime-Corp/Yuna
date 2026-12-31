//! Stories of what a client says of its buffer beside its pixels: how it turned it, the part of it
//! shown, what of its surface is opaque. Yuna's scene must follow each change: each frame is
//! checked against what Smithay makes of it, and its pixels are read.

use wayland_client::protocol::wl_output::Transform as Turn;
use yuna_core::Compositor;
use yuna_types::{OutputId, PixelRect};

use crate::client::Client;
use crate::{
    BLUE, RED, TILE, advance_to, boundary, manual_compositor, on_output, run_armed_deadlines,
};

/// Each turn, and what a surface shows of [`quarters`] when its client says it turned it so: its
/// top-left, top-right, bottom-left and bottom-right quarters. The client turned its content
/// counter-clockwise, flipped first or not; shown, it is turned back.
const TURNS: [(Turn, &str); 8] = [
    (Turn::Normal, "RGBW"),
    (Turn::_90, "BRWG"),
    (Turn::_180, "WBGR"),
    (Turn::_270, "GWRB"),
    (Turn::Flipped, "GRWB"),
    (Turn::Flipped90, "RBGW"),
    (Turn::Flipped180, "BWRG"),
    (Turn::Flipped270, "WGBR"),
];

const GREEN: u32 = 0xFF_00_FF_00;

/// The size of [`quarters`].
const SIZE: (i32, i32) = (40, 20);

/// Whether `turn` turns a buffer by a quarter: its width runs down its surface.
fn swaps_sides(turn: Turn) -> bool {
    matches!(
        turn,
        Turn::_90 | Turn::_270 | Turn::Flipped90 | Turn::Flipped270
    )
}

/// A buffer of four quarters: red and green over blue and white.
fn quarters() -> Vec<u32> {
    (0..SIZE.1)
        .flat_map(|y| {
            (0..SIZE.0).map(move |x| match (x < SIZE.0 / 2, y < SIZE.1 / 2) {
                (true, true) => 0xFF_FF_00_00,
                (false, true) => 0xFF_00_FF_00,
                (true, false) => 0xFF_00_00_FF,
                (false, false) => 0xFF_FF_FF_FF,
            })
        })
        .collect()
}

/// Opens a window whose viewport shows [`quarters`], turned by `turn`, on `size` logical units,
/// without committing it.
fn open_turned(
    compositor: &mut Compositor,
    client: &mut Client,
    turn: Turn,
    size: (i32, i32),
) -> usize {
    let window = client.open_window(compositor);
    client.ack(window);
    client.get_viewport(window);
    client.set_viewport_destination(window, size.0, size.1);
    client.attach_pixels(window, SIZE.0, SIZE.1, &quarters());
    client.window(window).surface.set_buffer_transform(turn);
    window
}

/// The points in the middle of the four quarters of the lone tile, in logical units from its corner.
const MIDDLES: [(i32, i32); 4] = [
    (TILE.0 / 4, TILE.1 / 4),
    (3 * TILE.0 / 4, TILE.1 / 4),
    (TILE.0 / 4, 3 * TILE.1 / 4),
    (3 * TILE.0 / 4, 3 * TILE.1 / 4),
];

/// The colours in the middle of the four quarters of the lone tile, named as in [`TURNS`].
fn quarters_shown(compositor: &mut Compositor) -> String {
    MIDDLES
        .into_iter()
        .map(|at| colour_at(compositor, at))
        .collect()
}

/// The colour at `(x, y)` logical units from the lone tile's corner, named as in [`TURNS`].
fn colour_at(compositor: &mut Compositor, (x, y): (i32, i32)) -> char {
    // The tile starts at pixel 24, at scale 1.5.
    let pixel = PixelRect {
        x: on_output(24 + x * 3 / 2),
        y: on_output(24 + y * 3 / 2),
        width: 1,
        height: 1,
    };
    let bytes = compositor
        .read_pixels(OutputId(1), pixel)
        .expect("a pixel of the tile");
    match (bytes[0] > 128, bytes[1] > 128, bytes[2] > 128) {
        (true, false, false) => 'R',
        (false, true, false) => 'G',
        (false, false, true) => 'B',
        (true, true, true) => 'W',
        _ => '?',
    }
}

/// The colour a surface that shows `shown`, one of [`TURNS`], has at `(x, y)`, from 0 to 1 along
/// each of its sides.
fn quarter_at(shown: &str, (x, y): (f64, f64)) -> char {
    let quarter = usize::from(x >= 0.5) + 2 * usize::from(y >= 0.5);
    shown.chars().nth(quarter).expect("four quarters")
}

#[test]
fn a_buffer_turned_each_way_shows_turned_back() {
    for (turn, shown) in TURNS {
        let mut compositor = manual_compositor();
        let mut client = Client::connect(&mut compositor);
        let window = open_turned(&mut compositor, &mut client, turn, TILE);
        client.commit(window);
        client.roundtrip(&mut compositor);
        run_armed_deadlines(&mut compositor);
        assert_eq!(quarters_shown(&mut compositor), shown, "{turn:?}");
    }
}

/// Cut by its window's geometry, by its window's corner, and by its viewport, a turned buffer shows
/// the part it should.
#[test]
fn a_part_of_a_buffer_turned_each_way_is_the_scenes() {
    for (turn, shown) in TURNS {
        let mut compositor = manual_compositor();
        let mut client = Client::connect(&mut compositor);
        let twice = (2 * TILE.0, 2 * TILE.1);
        let window = open_turned(&mut compositor, &mut client, turn, twice);
        let (width, height) = if swaps_sides(turn) {
            (SIZE.1, SIZE.0)
        } else {
            SIZE
        };
        let geometry = (30, 200);
        client.set_window_geometry(window, geometry, TILE);
        client.commit(window);
        client.roundtrip(&mut compositor);
        run_armed_deadlines(&mut compositor);
        // Where a point of the tile lies on the window's surface, from 0 to 1.
        let on_surface = |(x, y): (i32, i32)| {
            (
                f64::from(geometry.0 + x) / f64::from(twice.0),
                f64::from(geometry.1 + y) / f64::from(twice.1),
            )
        };
        for at in MIDDLES {
            let expected = quarter_at(shown, on_surface(at));
            assert_eq!(colour_at(&mut compositor, at), expected, "{turn:?}, {at:?}");
        }

        let sub = client.add_subsurface_at(window, (20, 185));
        let surface = client.subsurface(sub).surface.clone();
        client.attach_pixels_to(&surface, SIZE.0, SIZE.1, &quarters());
        surface.set_buffer_transform(turn);
        surface.commit();
        client.commit(window);
        client.roundtrip(&mut compositor);
        run_armed_deadlines(&mut compositor);
        // The window's corner cuts its first 10 columns and 15 rows.
        for (x, y) in [(13, 17), (width - 3, 17), (13, height - 3)] {
            let on_it = (
                f64::from(x) / f64::from(width),
                f64::from(y) / f64::from(height),
            );
            let at = (x - 10, y - 15);
            let expected = quarter_at(shown, on_it);
            assert_eq!(colour_at(&mut compositor, at), expected, "{turn:?}, {at:?}");
        }

        let (corner, size) = ((3.0, 5.0), (11.0, 9.0));
        client.set_viewport_source(window, corner, size);
        client.commit(window);
        client.roundtrip(&mut compositor);
        run_armed_deadlines(&mut compositor);
        for at in MIDDLES {
            let (x, y) = on_surface(at);
            let in_source = (
                (corner.0 + x * size.0) / f64::from(width),
                (corner.1 + y * size.1) / f64::from(height),
            );
            let expected = quarter_at(shown, in_source);
            assert_eq!(colour_at(&mut compositor, at), expected, "{turn:?}, {at:?}");
        }
    }
}

/// A surface shown whose client turns its buffer another way, then shows other parts of it.
#[test]
fn a_shown_buffer_turned_again_and_shown_in_other_parts() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let window = open_turned(&mut compositor, &mut client, Turn::Normal, TILE);
    client.commit(window);
    client.roundtrip(&mut compositor);
    let mut frame = 0;
    let mut next_frame = |compositor: &mut Compositor, client: &mut Client| {
        frame += 1;
        advance_to(compositor, client, boundary(start, frame));
    };
    for (turn, shown) in TURNS {
        client.window(window).surface.set_buffer_transform(turn);
        client.attach_pixels(window, SIZE.0, SIZE.1, &quarters());
        client.commit(window);
        client.roundtrip(&mut compositor);
        next_frame(&mut compositor, &mut client);
        assert_eq!(quarters_shown(&mut compositor), shown, "{turn:?}");
    }
    // A turn takes effect with a new buffer.
    client
        .window(window)
        .surface
        .set_buffer_transform(Turn::Normal);
    client.attach_pixels(window, SIZE.0, SIZE.1, &quarters());
    // The last one, of one colour, looks like the one before it.
    for (corner, shown) in [
        ((0.0, 0.0), "RRRR"),
        ((20.0, 0.0), "GGGG"),
        ((22.0, 1.0), "GGGG"),
    ] {
        client.set_viewport_source(window, corner, (10.0, 5.0));
        client.commit(window);
        client.roundtrip(&mut compositor);
        next_frame(&mut compositor, &mut client);
        assert_eq!(quarters_shown(&mut compositor), shown, "from {corner:?}");
    }
}

/// A turned buffer whose client draws again in a part of it, and tells so on its buffer, then on its
/// surface: what the scene is told changed must hold that part, or the check fails.
#[test]
fn a_turned_buffer_drawn_again_in_part() {
    for (turn, shown) in TURNS {
        let mut compositor = manual_compositor();
        let mut client = Client::connect(&mut compositor);
        let start = compositor.now();
        let window = client.open_window(&mut compositor);
        client.ack(window);
        let surface = client.window(window).surface.clone();
        surface.set_buffer_transform(turn);
        client.attach_marked(&surface, SIZE.0, SIZE.1);
        client.commit(window);
        client.roundtrip(&mut compositor);
        advance_to(&mut compositor, &mut client, boundary(start, 1));

        client.damage_marked(&surface, (3, 2, 9, 5));
        client.commit(window);
        client.roundtrip(&mut compositor);
        advance_to(&mut compositor, &mut client, boundary(start, 2));

        // The quarter of the buffer that the surface's top-left quarter shows.
        let half = (SIZE.0 / 2, SIZE.1 / 2);
        let corner = match shown.chars().next() {
            Some('R') => (0, 0),
            Some('G') => (half.0, 0),
            Some('B') => (0, half.1),
            _ => half,
        };
        client.mark(&surface, (corner.0, corner.1, half.0, half.1));
        let (width, height) = if swaps_sides(turn) {
            (half.1, half.0)
        } else {
            half
        };
        surface.damage(0, 0, width, height);
        client.commit(window);
        client.roundtrip(&mut compositor);
        advance_to(&mut compositor, &mut client, boundary(start, 3));
        assert_eq!(compositor.counters().frames_drawn, 3, "{turn:?}");
    }
}

/// A shown window whose client commits a new buffer, turned as the last, and tells no damage.
#[test]
fn a_turned_buffer_replaced_without_damage() {
    for (turn, _) in TURNS {
        let mut compositor = manual_compositor();
        let mut client = Client::connect(&mut compositor);
        let window = open_turned(&mut compositor, &mut client, turn, TILE);
        client.attach(window, SIZE.0, SIZE.1, RED);
        client.commit(window);
        client.roundtrip(&mut compositor);
        run_armed_deadlines(&mut compositor);
        let drawn = compositor.counters().frames_drawn;

        let surface = client.window(window).surface.clone();
        client.attach_without_damage(&surface, SIZE, RED);
        client.commit(window);
        client.roundtrip(&mut compositor);
        run_armed_deadlines(&mut compositor);
        assert_eq!(compositor.counters().frames_drawn, drawn, "{turn:?}");
    }
}

/// A turned buffer whose sides are no multiple of its scale: a client's fault, which shows.
#[test]
fn a_turned_buffer_no_multiple_of_its_scale() {
    for (turn, _) in TURNS {
        let mut compositor = manual_compositor();
        let mut client = Client::connect(&mut compositor);
        let window = client.open_window(&mut compositor);
        client.ack(window);
        client.attach(window, 41, 21, RED);
        let surface = client.window(window).surface.clone();
        surface.set_buffer_transform(turn);
        surface.set_buffer_scale(2);
        client.commit(window);
        client.roundtrip(&mut compositor);
        run_armed_deadlines(&mut compositor);
        assert_eq!(colour_at(&mut compositor, (2, 2)), 'R', "{turn:?}");
        assert_eq!(colour_at(&mut compositor, (8, 8)), 'R', "{turn:?}");
        assert_eq!(colour_at(&mut compositor, (24, 24)), '?', "{turn:?}");
    }
}

/// A shown surface whose client says it opaque, then in part, then not at all, with a new buffer
/// damaged whole each time.
#[test]
fn a_shown_surface_said_opaque_then_not() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let window = client.open_window(&mut compositor);
    client.ack(window);
    let surface = client.window(window).surface.clone();
    let whole = (0, 0, TILE.0, TILE.1);
    let regions: [&[_]; 5] = [&[], &[whole], &[(10, 10, 100, 100)], &[whole], &[]];
    for (frame, region) in (1..).zip(regions) {
        client.attach(window, TILE.0, TILE.1, RED);
        client.set_opaque_region(&surface, region);
        client.commit(window);
        client.roundtrip(&mut compositor);
        advance_to(&mut compositor, &mut client, boundary(start, frame));
        assert_eq!(quarters_shown(&mut compositor), "RRRR", "{region:?}");
    }
}

/// The same of a subsurface over its parent, its new buffers of the same pixels, with no damage.
#[test]
fn an_opaque_region_changed_without_damage() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let window = client.open_window(&mut compositor);
    client.ack(window);
    client.attach(window, TILE.0, TILE.1, BLUE);
    let sub = client.add_subsurface_at(window, (100, 100));
    let surface = client.subsurface(sub).surface.clone();
    client.commit(window);
    client.roundtrip(&mut compositor);
    advance_to(&mut compositor, &mut client, boundary(start, 1));
    let (part, whole) = ((0, 0, 25, 50), (0, 0, 50, 50));
    let regions: [&[_]; 6] = [&[part], &[], &[whole], &[part], &[whole], &[]];
    for (frame, region) in (2..).zip(regions) {
        client.set_opaque_region(&surface, region);
        client.attach_without_damage(&surface, (50, 50), GREEN);
        surface.commit();
        client.roundtrip(&mut compositor);
        advance_to(&mut compositor, &mut client, boundary(start, frame));
        for (at, shown) in [
            ((112, 125), 'G'),
            ((137, 125), 'G'),
            ((95, 125), 'B'),
            ((155, 125), 'B'),
        ] {
            assert_eq!(colour_at(&mut compositor, at), shown, "{region:?}, {at:?}");
        }
    }
}

/// What is said opaque in more than 256 pieces counts for nothing: a half transparent subsurface so said shows
/// its window behind it. Smithay would compare each piece with all the others, at each buffer.
#[test]
fn an_opaque_region_past_its_bound_is_as_none() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let window = client.open_window(&mut compositor);
    client.ack(window);
    client.attach(window, TILE.0, TILE.1, BLUE);
    let sub = client.add_subsurface_at(window, (100, 100));
    let surface = client.subsurface(sub).surface.clone();
    client.attach_without_damage(&surface, (50, 50), 0x80_00_80_00);
    let mut region = vec![(0, 0, 50, 50)];
    region.extend((0..256).map(|n| (n % 50, n / 50, 1, 1)));
    client.set_opaque_region(&surface, &region);
    surface.commit();
    client.commit(window);
    client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    let pixel = compositor.read_pixels(OutputId(1), PixelRect::pixel(180, 180));
    let pixel = pixel.expect("a pixel");
    assert_eq!(pixel[1], 128, "{pixel:?}");
    assert!((126..=128).contains(&pixel[2]), "{pixel:?}");
}

/// Opaque regions whose edges fall between pixels at scale 1.5: rectangles that meet on half a
/// pixel, more of them than the scene keeps, and a content within its shadow.
#[test]
fn an_opaque_region_between_pixels() {
    let (width, height) = TILE;
    let columns = |edges: &[i32]| -> Vec<(i32, i32, i32, i32)> {
        edges
            .windows(2)
            .map(|pair| (pair[0], 0, pair[1] - pair[0], height))
            .collect()
    };
    let nine: Vec<i32> = (0..9).map(|n| 100 * n).chain([width]).collect();
    for (margin, region) in [
        (0, columns(&[0, 33, width])),
        (0, columns(&nine)),
        (30, vec![(30, 30, width, height)]),
        (31, vec![(31, 31, width, height)]),
    ] {
        let mut compositor = manual_compositor();
        let mut client = Client::connect(&mut compositor);
        let window = client.open_window(&mut compositor);
        client.ack(window);
        client.attach_with_margin(window, TILE, (margin, margin), RED, 0x40_00_00_00);
        let surface = client.window(window).surface.clone();
        client.set_opaque_region(&surface, &region);
        client.commit(window);
        client.roundtrip(&mut compositor);
        run_armed_deadlines(&mut compositor);
        assert_eq!(quarters_shown(&mut compositor), "RRRR", "{region:?}");
    }
}
