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
use yuna_core::{Config, OutputMode};
use yuna_cursor::{Picture, Theme};

use crate::at_pointer::{Place, Pointed, capture, difference, rgb};
use crate::capture_client::{CaptureClient, Format, Options};
use crate::captures_out::{Story, WHOLE};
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

    /// A seat that shows this theme's cursors, on an output of `scale`, whose pointer is in a window.
    fn story(&self, clock: ClockMode, scale: f64) -> Pointed {
        let mut story = Story::with(Config {
            clock,
            cursor_theme: Some(Theme::new("squares", SIZE, vec![self.0.clone()])),
            ..crate::of_an_agents_seat()
        });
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

/// On the real clock the theme is read apart: the capture that needs a cursor first waits for it, and has it.
#[test]
fn a_capture_waits_for_the_cursor_to_be_read() {
    let themes = Themes::new("read");
    let mut pointed = themes.story(ClockMode::Real, 1.0);
    let plain = capture(&mut pointed.story, false);
    for shape in [POINTER, TEXT, POINTER] {
        name(&mut pointed, shape);
        let shown = capture(&mut pointed.story, true);
        let more = difference(plain.mapping.width, &plain.image(), &shown.image());
        let expected = place(&pointed, (0.0, 0.0), 1.0);
        assert_eq!(more, Some((expected, colour(shape))));
    }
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
    assert!(began.elapsed() >= Duration::from_millis(250), "it waited");
    let shown = capture(&mut pointed.story, true);
    assert_eq!(difference(WHOLE.0, &plain.image(), &shown.image()), None);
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

/// A cursor whose files are all faulty does not show, and its capture comes; a name whose own file is faulty has the
/// theme's arrow.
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
    let shown = capture(&mut pointed.story, true);
    assert_eq!(difference(WHOLE.0, &plain.image(), &shown.image()), None);
    pointed.story.assert_over();
}
