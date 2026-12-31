//! The cursors that programs only name, in the captures that ask what shows at the pointer
//! (`src/drawing/named_cursors.rs`): each as the theme draws it, at each scale, moving or not, and what happens when the
//! theme's files are faulty or slow to read.
//!
//! The theme is made here, each cursor a square of one colour, so that a capture tells which one it shows and at which size.
//! The stories are `at_pointer.rs`'s.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use yuna_clock::ClockMode;
use yuna_core::rest::Source;
use yuna_core::{BUTTON_LEFT, Config, OutputMode};
use yuna_cursor::{Picture, Theme};

use crate::at_pointer::{Place, Pointed, capture, difference, rgb};
use crate::capture_client::{CaptureClient, Format, Options};
use crate::captures_out::{Story, WHOLE, small_output};
use crate::seats::{inside, windows_of};
use crate::selection_client::SelectionClient;
use crate::theme_file::{Entry, file};

/// The names of `cursor-shape-v1` in its order: shape 1 is the first.
const NAMES: [&str; 36] = [
    "default",
    "context-menu",
    "help",
    "pointer",
    "progress",
    "wait",
    "cell",
    "crosshair",
    "text",
    "vertical-text",
    "alias",
    "copy",
    "move",
    "no-drop",
    "not-allowed",
    "grab",
    "grabbing",
    "e-resize",
    "n-resize",
    "ne-resize",
    "nw-resize",
    "s-resize",
    "se-resize",
    "sw-resize",
    "w-resize",
    "ew-resize",
    "ns-resize",
    "nesw-resize",
    "nwse-resize",
    "col-resize",
    "row-resize",
    "all-scroll",
    "zoom-in",
    "zoom-out",
    "dnd-ask",
    "all-resize",
];
const DEFAULT: u32 = 1;
const POINTER: u32 = 4;
const WAIT: u32 = 6;
const TEXT: u32 = 9;

/// The size asked of the theme.
const SIZE: u32 = 20;
/// The sizes that its files hold: its own at the scales 1, 1.5 and 2.
const SIDES: [u32; 3] = [20, 30, 40];

/// The colour of the cursor `shape`, which no other has, nor the windows.
fn colour(shape: u32) -> [u8; 3] {
    [shape as u8 * 5, 255 - shape as u8, 90]
}

fn hotspot(side: u32) -> (u32, u32) {
    (side / 4, side / 5)
}

/// A square of `side` pixels of one colour, opaque.
fn square(side: u32, [red, green, blue]: [u8; 3], delay_ms: u32) -> Entry {
    let picture = Picture {
        width: side,
        height: side,
        hotspot: hotspot(side),
        delay_ms,
        pixels: [blue, green, red, 255].repeat((side * side) as usize),
    };
    Entry::picture(side, picture)
}

/// A folder of themes, removed when it drops, with one that has each name.
struct Themes(PathBuf);

impl Themes {
    fn new(story: &str) -> Themes {
        let folder =
            std::env::temp_dir().join(format!("yuna-cursors-{story}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("squares/cursors")).expect("the theme's folder");
        let themes = Themes(folder);
        for (shape, name) in (1..).zip(NAMES) {
            themes.write(
                name,
                &file(&SIDES.map(|side| square(side, colour(shape), 0))),
            );
        }
        themes
    }

    /// Writes the theme's file of the cursor `name`.
    fn write(&self, name: &str, bytes: &[u8]) {
        fs::write(self.0.join("squares/cursors").join(name), bytes).expect("a cursor's file");
    }

    /// Of a seat that shows this theme's cursors.
    fn config(&self, clock: ClockMode) -> Config {
        Config {
            clock,
            cursor_theme: Some(Theme::new("squares", SIZE, vec![self.0.clone()])),
            ..crate::of_an_agents_seat()
        }
    }

    /// A seat that shows this theme's cursors, on an output of `scale`, whose pointer is in a window.
    fn story(&self, clock: ClockMode, scale: f64) -> Pointed {
        let mut story = Story::with(self.config(clock));
        if scale != 1.0 {
            let (width, height) = (WHOLE.0 as f64 * scale, WHOLE.1 as f64 * scale);
            let mode = OutputMode::new(width as u32, height as u32, 60.0, scale).expect("a mode");
            let output = story.output;
            story
                .compositor
                .configure_output(output, mode)
                .expect("the output takes it");
            story.settle();
        }
        Pointed::in_story(story)
    }
}

impl Drop for Themes {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Has the program under the pointer name the cursor `shape`.
fn name(pointed: &mut Pointed, shape: u32) {
    let serial = pointed.program.pointer_enter_serial();
    pointed.program.set_cursor_shape_numbered(serial, shape);
    pointed.program.roundtrip(&mut pointed.story.compositor);
}

/// Where the cursor shows on an output of `scale` with the pointer `(dx, dy)` past [`Pointed::at`].
fn place(pointed: &Pointed, (dx, dy): (f64, f64), scale: f64) -> Place {
    let side = (f64::from(SIZE) * scale) as u32;
    let pixel = |place: f64, hotspot: u32| (place * scale).round() as u32 - hotspot;
    let (x, y) = hotspot(side);
    (
        pixel(pointed.at.0 + dx, x),
        pixel(pointed.at.1 + dy, y),
        side,
        side,
    )
}

/// A session of `capture` that paints cursors, with its first frame, which came.
fn recorder(
    pointed: &mut Pointed,
) -> (CaptureClient, impl Fn(&mut CaptureClient) -> usize + use<>) {
    let output = pointed.story.name();
    let mut capture = pointed.story.ext();
    let session = capture.start_session_with(&output, Options::PaintCursors);
    let ask = move |capture: &mut CaptureClient| {
        capture.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1)
    };
    let first = ask(&mut capture);
    serve(pointed, &mut capture, |capture| capture.frame(first).ready);
    capture.destroy_frame(first);
    (capture, ask)
}

/// Serves `capture`, the time still but for the refreshes due within 40 ms, until `is_over`.
fn serve(
    pointed: &mut Pointed,
    capture: &mut CaptureClient,
    is_over: impl Fn(&CaptureClient) -> bool,
) {
    let compositor = &mut pointed.story.compositor;
    let until = Instant::now() + Duration::from_secs(20);
    while !is_over(capture) {
        assert!(Instant::now() < until, "the frame does not come");
        capture.roundtrip(compositor);
        if compositor.clock_mode() == ClockMode::Manual
            && let Some(at) = compositor.next_deadline()
            && at <= compositor.now() + Duration::from_millis(40)
        {
            compositor
                .advance(at.saturating_sub(compositor.now()))
                .expect("the clock moves");
        }
        compositor
            .dispatch(Some(Duration::from_millis(1)))
            .expect("the compositor dispatches");
    }
}

/// Each name shows as the theme draws it, pixel for pixel at the output's scale, its hotspot at the pixel nearest to the
/// pointer; and no frame is drawn for it.
#[test]
fn each_name_shows_as_the_theme_draws_it_at_each_scale() {
    let themes = Themes::new("names");
    for scale in [1.0, 1.5, 2.0] {
        let mut pointed = themes.story(ClockMode::Manual, scale);
        let drawn = pointed.story.compositor.counters().frames_drawn;
        let plain = capture(&mut pointed.story, false);
        for (shape, css) in (1..).zip(NAMES) {
            name(&mut pointed, shape);
            // A place between two pixels at 1.5.
            let moved = (f64::from(shape % 3), f64::from(shape));
            pointed.move_by(moved);
            let shown = capture(&mut pointed.story, true);
            let more = difference(plain.mapping.width, &plain.image(), &shown.image());
            let expected = place(&pointed, moved, scale);
            assert_eq!(more, Some((expected, colour(shape))), "{css} at {scale}");
        }
        assert_eq!(pointed.story.compositor.counters().frames_drawn, drawn);
        pointed.settle();
        pointed.story.assert_over();
    }
}

/// Over no program's window, and before a program asks another, the arrow shows; past the output's edges, cut there.
#[test]
fn the_arrow_shows_where_no_program_asks_another() {
    let themes = Themes::new("arrow");
    let mut pointed = themes.story(ClockMode::Manual, 1.0);
    let (x, y) = pointed.at;
    let plain = capture(&mut pointed.story, false);
    let (dx, dy) = hotspot(SIZE);
    for (at, place) in [
        ((0.0, 0.0), (0, 0, SIZE - dx, SIZE - dy)),
        (
            (f64::from(WHOLE.0) - 1.0, 2.0),
            (WHOLE.0 - 1 - dx, 0, dx + 1, SIZE - dy + 2),
        ),
    ] {
        pointed.move_by((at.0 - x, at.1 - y));
        pointed.program.roundtrip(&mut pointed.story.compositor);
        let shown = capture(&mut pointed.story, true);
        let more = difference(plain.mapping.width, &plain.image(), &shown.image());
        assert_eq!(more, Some((place, colour(DEFAULT))), "at {at:?}");
    }
}

/// On the real clock the theme is read apart: the capture that needs a cursor first waits for it, no longer than its read,
/// and has it.
#[test]
fn a_capture_waits_for_the_cursor_to_be_read() {
    let themes = Themes::new("read");
    let mut pointed = themes.story(ClockMode::Real, 1.0);
    let plain = capture(&mut pointed.story, false);
    let waited = (POINTER..POINTER + 5).map(|shape| {
        name(&mut pointed, shape);
        let began = Instant::now();
        let shown = capture(&mut pointed.story, true);
        let waited = began.elapsed();
        // A machine under load may take as long as a disk that does not answer.
        if waited < Duration::from_millis(250) {
            let more = difference(plain.mapping.width, &plain.image(), &shown.image());
            let expected = place(&pointed, (0.0, 0.0), 1.0);
            assert_eq!(more, Some((expected, colour(shape))));
        }
        waited
    });
    let waited = waited.min().expect("five");
    assert!(waited < Duration::from_millis(200), "{waited:?}");
    pointed.story.assert_over();
}

/// A disk that does not answer costs a capture a quarter of a second, once, and the cursor alone; which is news to a recorder
/// once it is read.
#[test]
fn a_cursor_slow_to_read_is_not_waited_for_long() {
    let themes = Themes::new("slow");
    let mut pointed = themes.story(ClockMode::Real, 1.0);
    let plain = capture(&mut pointed.story, false);
    pointed.story.compositor.hold_cursor_reads(true);
    name(&mut pointed, POINTER);
    let began = Instant::now();
    let (mut recorder, ask) = recorder(&mut pointed);
    let waited = began.elapsed();
    assert!(waited >= Duration::from_millis(250), "it waited");
    assert!(waited < Duration::from_secs(5), "{waited:?}");
    // The least of four, for a machine under load.
    let waited = (0..4).map(|_| {
        let began = Instant::now();
        let shown = capture(&mut pointed.story, true);
        assert_eq!(difference(WHOLE.0, &plain.image(), &shown.image()), None);
        began.elapsed()
    });
    let waited = waited.min().expect("four");
    assert!(waited < Duration::from_millis(200), "once: {waited:?}");
    name(&mut pointed, TEXT);
    let shown = capture(&mut pointed.story, true);
    assert_eq!(
        difference(WHOLE.0, &plain.image(), &shown.image()),
        None,
        "nor another meanwhile"
    );

    name(&mut pointed, POINTER);
    let next = ask(&mut recorder);
    recorder.roundtrip(&mut pointed.story.compositor);
    pointed.settle();
    recorder.roundtrip(&mut pointed.story.compositor);
    assert!(!recorder.frame(next).ready, "nothing new");
    // The thread is over by now, but for a machine under load.
    std::thread::sleep(Duration::from_millis(50));
    pointed.story.compositor.hold_cursor_reads(false);
    serve(&mut pointed, &mut recorder, |it| it.frame(next).ready);
    let (x, y, ..) = place(&pointed, (0.0, 0.0), 1.0);
    assert_eq!(rgb(recorder.pixel(next, x, y)), colour(POINTER));
}

/// A recorder that waits has each picture of an animated cursor at its time, without a frame drawn on the output; and Yuna
/// rests once none waits.
#[test]
fn an_animated_cursor_moves_while_a_capture_waits() {
    let themes = Themes::new("animated");
    let pictures = [(1, 200), (2, 300)].map(|(mark, delay)| square(SIZE, colour(40 + mark), delay));
    themes.write("wait", &file(&pictures));
    let mut pointed = themes.story(ClockMode::Manual, 1.0);
    name(&mut pointed, WAIT);
    let drawn = pointed.story.compositor.counters().frames_drawn;
    let (mut recorder, ask) = recorder(&mut pointed);
    let read_by = pointed.story.compositor.now();
    let (x, y, ..) = place(&pointed, (0.0, 0.0), 1.0);
    let mut changed_at = Vec::new();
    for mark in [2, 1, 2, 1] {
        let next = ask(&mut recorder);
        recorder.roundtrip(&mut pointed.story.compositor);
        let at = pointed
            .story
            .compositor
            .next_deadline()
            .expect("the next picture's time");
        let compositor = &mut pointed.story.compositor;
        let wait = at.saturating_sub(compositor.now());
        compositor
            .advance(wait - Duration::from_millis(1))
            .expect("the clock moves");
        recorder.roundtrip(compositor);
        assert!(!recorder.frame(next).ready, "too soon");
        compositor
            .advance(Duration::from_millis(1))
            .expect("the clock moves");
        changed_at.push(compositor.now());
        serve(&mut pointed, &mut recorder, |it| it.frame(next).ready);
        assert_eq!(rgb(recorder.pixel(next, x, y)), colour(40 + mark));
        recorder.destroy_frame(next);
        recorder.roundtrip(&mut pointed.story.compositor);
    }
    let first = changed_at[0].saturating_sub(read_by);
    assert!(first <= Duration::from_millis(200), "{first:?}");
    let steps: Vec<_> = changed_at.windows(2).map(|two| two[1] - two[0]).collect();
    assert_eq!(steps, [300, 200, 300].map(Duration::from_millis));
    assert_eq!(pointed.story.compositor.counters().frames_drawn, drawn);
    pointed.story.assert_over();
}

/// A picture whose delay is 0 stays for good: a recorder waits for it at rest.
#[test]
fn a_picture_that_stays_wakes_nothing() {
    let themes = Themes::new("stays");
    themes.write(
        "wait",
        &file(&[1, 2].map(|mark| square(SIZE, colour(40 + mark), 0))),
    );
    let mut pointed = themes.story(ClockMode::Manual, 1.0);
    name(&mut pointed, WAIT);
    let (mut recorder, ask) = recorder(&mut pointed);
    let next = ask(&mut recorder);
    pointed.story.serve_ext(&mut recorder);
    crate::assert_rests(&mut pointed.story.compositor);
    assert!(!recorder.frame(next).ready);
}

/// A name whose own file is faulty has the theme's arrow; where every file is, or none is there, it has Yuna's own, at the
/// output's scale.
#[test]
fn a_faulty_file_costs_its_cursor_alone() {
    let themes = Themes::new("faulty");
    let whole = file(&[square(SIZE, colour(TEXT), 0)]);
    themes.write("text", &whole[..whole.len() - 1]);
    let mut pointed = themes.story(ClockMode::Manual, 1.0);
    let plain = capture(&mut pointed.story, false);
    name(&mut pointed, TEXT);
    let mut more = || {
        let shown = capture(&mut pointed.story, true);
        difference(WHOLE.0, &plain.image(), &shown.image())
    };
    assert_eq!(more().map(|(_, colour)| colour), Some(colour(DEFAULT)));

    for css in NAMES {
        themes.write(css, b"Xcur, or so it says");
    }
    let mut pointed = themes.story(ClockMode::Manual, 1.0);
    name(&mut pointed, TEXT);
    assert_yunas_arrow_shows(&mut pointed, 1.0);
    pointed.story.assert_over();

    let nothing = Themes::new("nothing");
    fs::remove_dir_all(nothing.0.join("squares")).expect("its theme goes");
    for scale in [1.0, 1.5, 2.0] {
        let mut pointed = nothing.story(ClockMode::Manual, scale);
        name(&mut pointed, TEXT);
        assert_yunas_arrow_shows(&mut pointed, scale);
    }
}

/// That a capture has Yuna's own arrow over what is there, its tip at the pointer, and nothing else.
#[track_caller]
fn assert_yunas_arrow_shows(pointed: &mut Pointed, scale: f64) {
    let plain = capture(&mut pointed.story, false);
    let shown = capture(&mut pointed.story, true).image();
    let arrow = yuna_cursor::arrow((f64::from(SIZE) * scale) as u32);
    let corner = |place: f64, hotspot: u32| (place * scale).round() as u32 - hotspot;
    let (left, top) = (
        corner(pointed.at.0, arrow.hotspot.0),
        corner(pointed.at.1, arrow.hotspot.1),
    );
    let mut expected = plain.image();
    for y in 0..arrow.height {
        for x in 0..arrow.width {
            let from = ((y * arrow.width + x) * 4) as usize;
            let to = (((top + y) * plain.mapping.width + left + x) * 3) as usize;
            let [blue, green, red, alpha] = arrow.pixels[from..from + 4] else {
                unreachable!("four bytes");
            };
            for (at, its) in [red, green, blue].into_iter().enumerate() {
                let below = f64::from(expected[to + at]) * f64::from(255 - alpha) / 255.0;
                expected[to + at] = (f64::from(its) + below).round() as u8;
            }
        }
    }
    let farthest = shown
        .iter()
        .zip(&expected)
        .map(|(one, other)| one.abs_diff(*other));
    assert!(farthest.max() <= Some(1), "it is not the arrow, at {scale}");
    assert_ne!(shown, plain.image());
}

/// During a drag, the cursor shows over the icon that the program draws.
#[test]
fn a_named_cursor_shows_over_a_drags_icon() {
    let themes = Themes::new("drag");
    let mut story = Story::with(themes.config(ClockMode::Manual));
    let mut program = SelectionClient::connect(&mut story.compositor);
    program.take_pointer(&mut story.compositor);
    crate::drags::open(&mut story.compositor, &mut program.client);
    let own = *windows_of(&story.compositor).last().expect("its window");
    let (_, x, y) = inside(&story.compositor, own);
    let output = Some(story.output);
    let compositor = &mut story.compositor;
    compositor.pointer_move(output, x, y).expect("a move");
    compositor
        .pointer_button(BUTTON_LEFT, true)
        .expect("a press");
    program.roundtrip(compositor);
    let icon = program.client.bare_surface();
    let origin = program.client.window(0).surface.clone();
    program.start_drag_with_icon(&origin, &icon, program.press_serial());
    let pixels = [crate::BLUE; 32 * 32];
    program.client.attach_pixels_to(&icon, 32, 32, &pixels);
    icon.commit();
    program.roundtrip(compositor);
    story.settle();

    let shown = capture(&mut story, true).image();
    let at = |x: u32, y: u32| {
        let first = (y * WHOLE.0 + x) as usize * 3;
        [shown[first], shown[first + 1], shown[first + 2]]
    };
    let (x, y) = (x as u32, y as u32);
    assert_eq!(
        at(x + 2, y + 2),
        colour(DEFAULT),
        "the cursor over the icon"
    );
    assert_eq!(at(x + 25, y + 25), [0, 0, 255], "the icon beside it");
}

/// Serves `pointed`'s seat and `capture` for `long`.
fn serve_for(pointed: &mut Pointed, capture: &mut CaptureClient, long: Duration) {
    let until = Instant::now() + long;
    while Instant::now() < until {
        capture.roundtrip(&mut pointed.story.compositor);
        pointed.program.roundtrip(&mut pointed.story.compositor);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Serves the clients until no deadline is armed.
fn serve_until_rest(pointed: &mut Pointed, capture: &mut CaptureClient) {
    let until = Instant::now() + Duration::from_secs(20);
    while pointed.story.compositor.next_deadline().is_some() {
        assert!(Instant::now() < until, "a deadline stays armed");
        serve_for(pointed, capture, Duration::from_millis(5));
    }
}

/// A capture waits a quarter of a second at most, whatever the cursors that the pointer crosses meanwhile, each slow to read:
/// the next is named before the last is read, or once it is.
#[test]
fn a_capture_waits_once_for_all_the_cursors_it_crosses() {
    for is_named_first in [true, false] {
        let themes = Themes::new("crossed");
        let mut pointed = themes.story(ClockMode::Real, 1.0);
        let output = pointed.story.name();
        let mut capture = pointed.story.ext();
        let session = capture.start_session_with(&output, Options::PaintCursors);
        pointed.story.compositor.hold_cursor_reads(true);
        name(&mut pointed, 1);
        let frame = capture.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
        let crossed = (2..12).find(|&shape| {
            serve_for(&mut pointed, &mut capture, Duration::from_millis(100));
            if is_named_first {
                name(&mut pointed, shape);
            }
            pointed.story.compositor.hold_cursor_reads(false);
            pointed.story.compositor.hold_cursor_reads(true);
            if !is_named_first {
                name(&mut pointed, shape);
            }
            capture.frame(frame).ready
        });
        assert!(
            crossed.is_some_and(|shape| shape <= 6),
            "{crossed:?}, named first: {is_named_first}"
        );
    }
}

/// A capture that waits for a cursor ends as any other: cancelled, its output removed or changed, the GPU lost, the cursor
/// hidden; and nothing is left of it.
#[test]
fn a_capture_that_waits_for_a_cursor_ends_as_any_other() {
    for what in ["cancelled", "removed", "resized", "lost", "hidden"] {
        let themes = Themes::new(what);
        let mut pointed = themes.story(ClockMode::Real, 1.0);
        let second = pointed.story.compositor.add_output(small_output());
        second.expect("another output");
        pointed.settle();
        let output = pointed.story.name();
        let mut capture = pointed.story.ext();
        let session = capture.start_session_with(&output, Options::PaintCursors);
        pointed.story.compositor.hold_cursor_reads(true);
        name(&mut pointed, POINTER);
        let frame = capture.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
        serve_for(&mut pointed, &mut capture, Duration::from_millis(30));
        let output = pointed.story.output;
        match what {
            "cancelled" => capture.destroy_frame(frame),
            "removed" => pointed
                .story
                .compositor
                .remove_output(output)
                .expect("it goes"),
            "resized" => {
                let mode = OutputMode::new(800, 600, 60.0, 1.5).expect("a mode");
                let compositor = &mut pointed.story.compositor;
                compositor
                    .configure_output(output, mode)
                    .expect("the output takes it");
            }
            "lost" => {
                pointed.story.compositor.lose_gpu();
                pointed.story.commit(crate::BLUE);
            }
            _ => {
                let serial = pointed.program.pointer_enter_serial();
                pointed.program.set_cursor(serial, None);
            }
        }
        if what != "cancelled" {
            serve(&mut pointed, &mut capture, |it| {
                let told = it.frame(frame);
                told.ready || told.failed.is_some()
            });
            assert_eq!(capture.frame(frame).ready, what == "hidden", "{what}");
        }
        capture.roundtrip(&mut pointed.story.compositor);
        // Nobody waits for the cursor any more: the end of that wait never comes due. What else is under way, such as
        // drawing all again after a loss, takes the time it takes.
        let ends_of_waits = |pointed: &Pointed| {
            let counts = pointed.story.compositor.rest_counts();
            counts.whole.wakes_by(Source::ClockCursors)
        };
        let before = ends_of_waits(&pointed);
        serve_until_rest(&mut pointed, &mut capture);
        assert_eq!(ends_of_waits(&pointed), before, "{what}");
        pointed.story.compositor.hold_cursor_reads(false);
        serve_for(&mut pointed, &mut capture, Duration::from_millis(50));
        serve_until_rest(&mut pointed, &mut capture);
        assert_eq!(pointed.story.compositor.pending_captures(), 0, "{what}");
        assert_eq!(ends_of_waits(&pointed), before, "{what}");
    }
}

/// A capture that waits for a cursor goes on at once when the program hides it, or names one that is read already.
#[test]
fn a_capture_waits_for_no_cursor_that_shows_no_more() {
    let themes = Themes::new("no-more");
    let mut pointed = themes.story(ClockMode::Real, 1.0);
    let output = pointed.story.name();
    let mut shapes = 10..;
    for hides in [true, false] {
        name(&mut pointed, POINTER);
        // Read from here on.
        capture(&mut pointed.story, true);
        let mut waits = || {
            name(&mut pointed, shapes.next().expect("a shape"));
            pointed.story.compositor.hold_cursor_reads(true);
            // A new session's first frame waits for nothing new.
            let mut capture = pointed.story.ext();
            let session = capture.start_session_with(&output, Options::PaintCursors);
            let began = Instant::now();
            let frame = capture.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
            // Until it has its memory, then waits.
            serve_for(&mut pointed, &mut capture, Duration::from_millis(30));
            assert!(!capture.frame(frame).ready, "it waits");
            if hides {
                let serial = pointed.program.pointer_enter_serial();
                pointed.program.set_cursor(serial, None);
                pointed.program.roundtrip(&mut pointed.story.compositor);
            } else {
                name(&mut pointed, POINTER);
            }
            serve(&mut pointed, &mut capture, |it| it.frame(frame).ready);
            let waited = began.elapsed();
            pointed.story.compositor.hold_cursor_reads(false);
            serve_for(&mut pointed, &mut capture, Duration::from_millis(50));
            waited
        };
        // The least of five, for a machine under load.
        let waited = (0..5).map(|_| waits()).min().expect("five");
        assert!(
            waited < Duration::from_millis(200),
            "{waited:?}, hides: {hides}"
        );
    }
}

/// An animated cursor over the border of two outputs of different scales shows its part and its size on each.
#[test]
fn a_cursor_shows_on_both_outputs_it_is_on() {
    let themes = Themes::new("border");
    let picture =
        |side| [(1, 200), (2, 300)].map(|(mark, delay)| square(side, colour(40 + mark), delay));
    let entries: Vec<Entry> = SIDES.into_iter().flat_map(picture).collect();
    themes.write("default", &file(&entries));
    let mut pointed = themes.story(ClockMode::Manual, 1.0);
    let mode = OutputMode::new(WHOLE.0 * 2, WHOLE.1 * 2, 60.0, 2.0).expect("a mode");
    let other = pointed
        .story
        .compositor
        .add_output(mode)
        .expect("another output");
    pointed.settle();
    let (x, y) = pointed.at;
    pointed.move_by((f64::from(WHOLE.0) - 2.0 - x, 100.0 - y));
    pointed.settle();
    // Two units before the border, a hotspot of a quarter of its side: 7 pixels here, 26 there.
    let parts = [
        (pointed.story.output, (WHOLE.0 - 7, 96, 7, 20)),
        (other, (0, 192, 26, 40)),
    ];
    for (output, place) in parts {
        pointed.story.output = output;
        let plain = capture(&mut pointed.story, false);
        let shown = capture(&mut pointed.story, true);
        let (place_shown, its_colour) =
            difference(plain.mapping.width, &plain.image(), &shown.image()).expect("a cursor");
        assert_eq!(place_shown, place);
        assert!([colour(41), colour(42)].contains(&its_colour));
    }
}

/// Two recorders at rest, on outputs of different scales, of a cursor too heavy for both its sizes to be kept in the usual
/// room: each is read once all the same, and Yuna rests.
#[test]
fn a_heavy_cursor_on_two_scales_is_read_once() {
    let themes = Themes::new("heavy");
    let heavy: Vec<Entry> = SIDES
        .into_iter()
        .flat_map(|size| {
            let mut entry = square(512, colour(POINTER), 0);
            entry.size = size;
            std::iter::repeat_n(entry, 10)
        })
        .collect();
    themes.write("pointer", &file(&heavy));
    let mut pointed = themes.story(ClockMode::Real, 1.0);
    let mode = OutputMode::new(WHOLE.0, WHOLE.1, 60.0, 2.0).expect("a mode");
    let other = pointed
        .story
        .compositor
        .add_output(mode)
        .expect("another output");
    pointed.settle();
    name(&mut pointed, POINTER);
    let names = [pointed.story.name(), format!("HEADLESS-{}", other.0)];
    let mut capture = pointed.story.ext();
    let sessions = names.map(|name| capture.start_session_with(&name, Options::PaintCursors));
    let ask = |capture: &mut CaptureClient, session| {
        capture.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1)
    };
    for session in sessions {
        let first = ask(&mut capture, session);
        serve(&mut pointed, &mut capture, |it| it.frame(first).ready);
        capture.destroy_frame(first);
    }
    // As a recorder does, each asks its next frame once it has one.
    let mut waiting = sessions.map(|session| ask(&mut capture, session));
    let until = Instant::now() + Duration::from_secs(1);
    while Instant::now() < until {
        serve_for(&mut pointed, &mut capture, Duration::from_millis(5));
        for (frame, session) in waiting.iter_mut().zip(sessions) {
            if capture.frame(*frame).ready {
                capture.destroy_frame(*frame);
                *frame = ask(&mut capture, session);
            }
        }
    }
    let counts = pointed.story.compositor.rest_counts();
    let reads = counts.whole.wakes_by(Source::CursorRead);
    // The arrow's too, before the program asked another.
    assert!(reads <= 4, "{reads} reads");
}

/// A capture of an output far from the pointer reads no cursor.
#[test]
fn an_output_far_from_the_pointer_needs_no_cursor() {
    let themes = Themes::new("far");
    let mut pointed = themes.story(ClockMode::Manual, 1.0);
    let far = (0..3).map(|_| pointed.story.compositor.add_output(small_output()));
    let far = far.last().expect("one").expect("an output");
    pointed.settle();
    themes.write("pointer", b"not yet");
    name(&mut pointed, POINTER);
    let near = std::mem::replace(&mut pointed.story.output, far);
    capture(&mut pointed.story, true);
    pointed.story.output = near;
    themes.write("pointer", &file(&[square(SIZE, colour(POINTER), 0)]));
    let plain = capture(&mut pointed.story, false);
    let shown = capture(&mut pointed.story, true);
    let more = difference(WHOLE.0, &plain.image(), &shown.image());
    assert_eq!(more.map(|(_, colour)| colour), Some(colour(POINTER)));
}

/// A cursor that could not be read is looked for again, later; until then the theme's arrow shows in its place, or Yuna's.
#[test]
fn a_cursor_not_found_is_looked_for_again() {
    for has_an_arrow in [true, false] {
        let themes = Themes::new("later");
        for css in NAMES.into_iter().filter(|_| !has_an_arrow) {
            themes.write(css, b"not yet");
        }
        themes.write("pointer", b"not yet");
        let mut pointed = themes.story(ClockMode::Manual, 1.0);
        name(&mut pointed, POINTER);
        let assert_arrow = |pointed: &mut Pointed| {
            if has_an_arrow {
                assert_eq!(colour_shown(pointed), colour(DEFAULT));
            } else {
                assert_yunas_arrow_shows(pointed, 1.0);
            }
        };
        assert_arrow(&mut pointed);
        let wait = |pointed: &mut Pointed| {
            let compositor = &mut pointed.story.compositor;
            compositor
                .advance(Duration::from_secs(10))
                .expect("the clock moves");
        };
        wait(&mut pointed);
        assert_arrow(&mut pointed);
        themes.write("pointer", &file(&[square(SIZE, colour(POINTER), 0)]));
        // Not at once.
        assert_arrow(&mut pointed);
        wait(&mut pointed);
        assert_eq!(colour_shown(&mut pointed), colour(POINTER));
    }
}

/// The one colour of the cursor that a capture shows.
#[track_caller]
fn colour_shown(pointed: &mut Pointed) -> [u8; 3] {
    let plain = capture(&mut pointed.story, false);
    let shown = capture(&mut pointed.story, true);
    let more = difference(plain.mapping.width, &plain.image(), &shown.image());
    more.expect("a cursor").1
}

/// Nothing of a named cursor stays on the GPU once the program draws its own, whose image is as large.
#[test]
fn a_named_cursor_leaves_no_texture_behind() {
    let themes = Themes::new("texture");
    let kept = [17, 18].map(|side| {
        let mut pointed = themes.story(ClockMode::Manual, 1.0);
        name(&mut pointed, POINTER);
        capture(&mut pointed.story, true);
        let cursor = pointed.program.client.bare_surface();
        let serial = pointed.program.pointer_enter_serial();
        pointed.program.set_cursor(serial, Some(&cursor));
        // With a pixel around it, one of 18 has the rectangle of a named one of 20.
        let pixels = vec![crate::BLUE; (side * side) as usize];
        pointed
            .program
            .client
            .attach_pixels_to(&cursor, side, side, &pixels);
        cursor.commit();
        pointed.settle();
        capture(&mut pointed.story, true);
        pointed.program.set_cursor(serial, None);
        cursor.destroy();
        pointed.settle();
        for colour in [crate::RED, crate::BLUE] {
            pointed.story.paint(colour);
            capture(&mut pointed.story, false);
        }
        pointed.story.compositor.texture_bytes()
    });
    assert_eq!(kept[0], kept[1]);
}
