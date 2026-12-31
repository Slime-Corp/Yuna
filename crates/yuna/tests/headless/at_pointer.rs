//! What shows at the pointer in a capture that asks it, the cursor that a program draws and the icon
//! of its drag, and in no other (`src/at_pointer.rs`): where it is, when it is news to a client that
//! waits for some, and that it costs its output nothing.
//!
//! The compositor is `captures_out.rs`'s, with a second window, red too, of the program whose cursor
//! shows. A story compares a capture that asks what shows at the pointer with one that does not.

use std::time::Duration;

use serde_json::{Value, json};
use wayland_client::protocol::wl_surface::WlSurface;
use yuna_clock::ClockMode;
use yuna_core::{BUTTON_LEFT, CaptureSize, CaptureTarget, CapturedFrame, OutputMode};
use yuna_types::WindowId;

use crate::BLUE;
use crate::capture_client::{CaptureClient, FailureReason, Format, Options};
use crate::captures::{capture_request, image_of, wait_for};
use crate::captures_out::{Story, WHOLE, copy_into_a_dmabuf, small_output};
use crate::client::Client;
use crate::input_client::{InputClient, Shape};
use crate::input_net::SEAT;
use crate::mcp::Mcp;
use crate::seats::{inside, open, windows_of};
use crate::selection_client::SelectionClient;
use crate::wlr_capture_client::WlrCaptureClient;

const GREEN: u32 = 0xFF_00_FF_00;
const GREEN_RGB: [u8; 3] = [0, 255, 0];
const BLUE_RGB: [u8; 3] = [0, 0, 255];
/// The point of the cursor's surface that points.
const HOTSPOT: (i32, i32) = (4, 6);

/// A place or a size in an output's pixels: x, y, width, height.
pub(crate) type Place = (u32, u32, u32, u32);

/// A seat whose pointer is in a window of `program`, which drew a cursor of 16 × 16 green units.
pub(crate) struct Pointed {
    pub(crate) story: Story,
    pub(crate) program: InputClient,
    cursor: WlSurface,
    /// The window's place 10 units inside its corner, where the pointer is first.
    pub(crate) at: (f64, f64),
}

/// Fills `surface` with `side` × `side` pixels of `colour`.
fn fill(client: &mut Client, surface: &WlSurface, side: i32, colour: u32) {
    let pixels = vec![colour; (side * side) as usize];
    client.attach_pixels_to(surface, side, side, &pixels);
}

impl Pointed {
    fn new(clock: ClockMode) -> Pointed {
        Pointed::in_story(Story::new(clock))
    }

    pub(crate) fn in_story(mut story: Story) -> Pointed {
        let mut program = InputClient::connect(&mut story.compositor, SEAT);
        open(&mut program, &mut story.compositor);
        story.settle();
        let window = *windows_of(&story.compositor).last().expect("its window");
        let (_, x, y) = inside(&story.compositor, window);
        let cursor = program.client.bare_surface();
        let mut pointed = Pointed {
            story,
            program,
            cursor,
            at: (x, y),
        };
        pointed.move_by((0.0, 0.0));
        pointed.program.roundtrip(&mut pointed.story.compositor);
        let serial = pointed.program.pointer_enter_serial();
        let cursor = pointed.cursor.clone();
        pointed
            .program
            .set_cursor_held_at(serial, Some(&cursor), HOTSPOT);
        fill(&mut pointed.program.client, &cursor, 16, GREEN);
        pointed.commit_cursor();
        pointed
    }

    /// Commits the cursor's surface, and lets Yuna rest.
    fn commit_cursor(&mut self) {
        self.cursor.commit();
        self.settle();
    }

    pub(crate) fn settle(&mut self) {
        self.program.roundtrip(&mut self.story.compositor);
        self.story.settle();
        self.program.roundtrip(&mut self.story.compositor);
    }

    /// Moves the pointer to the place `(dx, dy)` past [`Pointed::at`].
    pub(crate) fn move_by(&mut self, (dx, dy): (f64, f64)) {
        let output = self.story.output;
        let compositor = &mut self.story.compositor;
        compositor
            .pointer_move(Some(output), self.at.0 + dx, self.at.1 + dy)
            .expect("a move");
    }

    /// An agent's capture of the whole output, with what shows at the pointer or without.
    fn capture(&mut self, with_pointer: bool) -> CapturedFrame {
        capture(&mut self.story, with_pointer)
    }

    /// What a capture that asks what shows at the pointer has more than one that does not.
    fn more(&mut self) -> Option<(Place, [u8; 3])> {
        more(&mut self.story)
    }

    /// Where the cursor shows with the pointer `(dx, dy)` past [`Pointed::at`].
    fn cursor_at(&self, (dx, dy): (i32, i32)) -> Place {
        let x = self.at.0 as i32 + dx - HOTSPOT.0;
        let y = self.at.1 as i32 + dy - HOTSPOT.1;
        (x as u32, y as u32, 16, 16)
    }
}

pub(crate) fn rgb(bgrx: [u8; 4]) -> [u8; 3] {
    [bgrx[2], bgrx[1], bgrx[0]]
}

fn advance(pointed: &mut Pointed, by: Duration) {
    let compositor = &mut pointed.story.compositor;
    compositor.advance(by).expect("the clock moves");
}

pub(crate) fn capture(story: &mut Story, with_pointer: bool) -> CapturedFrame {
    let target = CaptureTarget::Output {
        output: Some(story.output),
        region: None,
    };
    let compositor = &mut story.compositor;
    let asked = if with_pointer {
        compositor.capture_with_pointer(target, CaptureSize::Physical, None)
    } else {
        compositor.capture(target, CaptureSize::Physical, None)
    };
    asked.expect("a capture is taken");
    story.settle();
    story.captured().expect("an image")
}

fn more(story: &mut Story) -> Option<(Place, [u8; 3])> {
    let plain = capture(story, false);
    let with_pointer = capture(story, true);
    difference(plain.mapping.width, &plain.image(), &with_pointer.image())
}

/// Where the images `one` and `other`, `width` wide, differ, and the one colour that `other` has all
/// over there; none where they are the same.
#[track_caller]
pub(crate) fn difference(width: u32, one: &[u8], other: &[u8]) -> Option<(Place, [u8; 3])> {
    assert_eq!(one.len(), other.len());
    let pixels = one.as_chunks::<3>().0.iter().zip(other.as_chunks::<3>().0);
    let differ: Vec<(u32, u32, [u8; 3])> = (0..)
        .zip(pixels)
        .filter(|(_, (one, other))| one != other)
        .map(|(at, (_, other))| (at % width, at / width, *other))
        .collect();
    let &(_, top, colour) = differ.first()?;
    let left = differ.iter().map(|(x, ..)| *x).min()?;
    let right = differ.iter().map(|(x, ..)| *x).max()? + 1;
    let bottom = differ.last()?.1 + 1;
    let place = (left, top, right - left, bottom - top);
    assert!(
        differ.iter().all(|(.., other)| *other == colour),
        "one colour in {place:?}"
    );
    assert_eq!(differ.len() as u32, place.2 * place.3, "all of {place:?}");
    Some((place, colour))
}

/// The cursor that the program under the pointer drew shows in the captures that ask it, its hotspot
/// at the pointer, wherever that goes, cut at the output's edge; hidden, or named, nothing shows. The
/// other captures and the output have none, and no frame is drawn for it.
#[test]
fn a_cursor_shows_in_the_captures_that_ask_it_alone() {
    for clock in [ClockMode::Manual, ClockMode::Real] {
        let mut pointed = Pointed::new(clock);
        let drawn = pointed.story.compositor.counters().frames_drawn;
        for moved in [(0, 0), (31, 17), (32, 17)] {
            pointed.move_by((f64::from(moved.0), f64::from(moved.1)));
            let expected = pointed.cursor_at(moved);
            assert_eq!(pointed.more(), Some((expected, GREEN_RGB)), "{moved:?}");
        }
        // Past the output's edge, the pointer at its corner.
        let (x, y) = pointed.at;
        pointed.program.roundtrip(&mut pointed.story.compositor);
        pointed.move_by((-x, -y));
        assert_eq!(pointed.more(), None, "outside the window that drew it");
        pointed.move_by((0.0, 0.0));
        pointed.program.roundtrip(&mut pointed.story.compositor);

        let serial = pointed.program.pointer_enter_serial();
        pointed.program.set_cursor(serial, None);
        pointed.settle();
        assert_eq!(pointed.more(), None, "hidden");
        pointed.program.set_cursor_shape(serial, Shape::Text);
        pointed.settle();
        assert_eq!(pointed.more(), None, "named");
        assert_eq!(pointed.story.compositor.counters().frames_drawn, drawn);
        pointed.story.assert_over();
    }
}

/// A cursor's next picture shows in the next capture; the offset of its commit moves it from the
/// pointer. The frame callback of an animated one comes with a capture that shows it, and with no
/// other.
#[test]
fn a_cursors_next_picture_shows_where_its_commit_moved_it() {
    let mut pointed = Pointed::new(ClockMode::Manual);
    let cursor = pointed.cursor.clone();
    fill(&mut pointed.program.client, &cursor, 8, BLUE);
    cursor.offset(3, -2);
    pointed.program.client.request_frame_of(&cursor, 0);
    pointed.commit_cursor();
    pointed.capture(false);
    pointed.settle();
    let called_back = |pointed: &Pointed| pointed.program.client.window(0).frames.len();
    assert_eq!(called_back(&pointed), 0, "it did not show");
    let (x, y, ..) = pointed.cursor_at((0, 0));
    let place = (x + 3, y - 2, 8, 8);
    assert_eq!(pointed.more(), Some((place, BLUE_RGB)));
    pointed.settle();
    assert_eq!(called_back(&pointed), 1);
}

/// At a scale of 1.5, a cursor of 16 units is 24 pixels, at the pixel nearest to its place.
#[test]
fn a_cursor_shows_at_its_outputs_scale() {
    let mut story = Story::new(ClockMode::Manual);
    let mode = OutputMode::new(960, 540, 60.0, 1.5).expect("a mode");
    let output = story.output;
    story
        .compositor
        .configure_output(output, mode)
        .expect("the output takes it");
    story.settle();
    let mut pointed = Pointed::in_story(story);
    let (x, y, ..) = pointed.cursor_at((1, 1));
    pointed.move_by((1.0, 1.0));
    let pixel = |unit: u32| (f64::from(unit) * 1.5).round() as u32;
    let place = (pixel(x), pixel(y), 24, 24);
    assert_eq!(pointed.more(), Some((place, GREEN_RGB)));
}

/// What shows at the pointer is news to a session that asks cursors painted, and to no other: the
/// pointer that moves answers its frame that waits, with what it left and where it went as damage.
/// Its output draws no frame for it, and rests.
#[test]
fn a_pointer_that_moves_answers_a_session_that_asks_cursors() {
    let mut pointed = Pointed::new(ClockMode::Manual);
    let name = pointed.story.name();
    let mut capture = pointed.story.ext();
    let painted = capture.start_session_with(&name, Options::PaintCursors);
    let plain = capture.start_session(&name);
    let ask = |capture: &mut CaptureClient, session| {
        capture.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1)
    };
    let first = [painted, plain].map(|session| ask(&mut capture, session));
    pointed.story.serve_ext(&mut capture);
    let (x, y, ..) = pointed.cursor_at((0, 0));
    assert!(first.iter().all(|&frame| capture.frame(frame).ready));
    assert_eq!(rgb(capture.pixel(first[0], x, y)), GREEN_RGB);
    assert_ne!(rgb(capture.pixel(first[1], x, y)), GREEN_RGB);
    for frame in first {
        capture.destroy_frame(frame);
    }

    let next = [painted, plain].map(|session| ask(&mut capture, session));
    pointed.story.serve_ext(&mut capture);
    assert!(
        next.iter().all(|&frame| !capture.frame(frame).ready),
        "at rest"
    );
    let drawn = pointed.story.compositor.counters().frames_drawn;
    pointed.move_by((40.0, 0.0));
    pointed.story.serve_ext(&mut capture);
    let told = capture.frame(next[0]).clone();
    assert!(told.ready, "{told:?}");
    assert!(!capture.frame(next[1]).ready, "nothing new to it");
    // Each with the pixel around it that a fraction may reach.
    let around = |(x, y, width, height): Place| {
        (
            x as i32 - 1,
            y as i32 - 1,
            width as i32 + 2,
            height as i32 + 2,
        )
    };
    let gone = around(pointed.cursor_at((0, 0)));
    let come = around(pointed.cursor_at((40, 0)));
    assert_eq!(told.damage, [gone, come]);
    assert_eq!(rgb(capture.pixel(next[0], x + 40, y)), GREEN_RGB);
    assert_ne!(rgb(capture.pixel(next[0], x, y)), GREEN_RGB);
    capture.destroy_frame(next[0]);

    // It goes: news too.
    let last = ask(&mut capture, painted);
    let serial = pointed.program.pointer_enter_serial();
    capture.roundtrip(&mut pointed.story.compositor);
    pointed.program.set_cursor(serial, None);
    pointed.settle();
    pointed.story.serve_ext(&mut capture);
    assert_eq!(capture.frame(last).damage, [come]);
    assert!(capture.frame(last).ready);
    assert_eq!(pointed.story.compositor.counters().frames_drawn, drawn);
    capture.destroy_frame(next[1]);
    capture.roundtrip(&mut pointed.story.compositor);
    pointed.story.assert_over();
}

/// A program that draws after the pointer moved, whenever it does, is shown at the next refresh, as
/// without the session that asks cursors, whose frame has both.
#[test]
fn a_session_that_asks_cursors_delays_no_frame() {
    for after in (1..36).map(Duration::from_millis) {
        let mut pointed = Pointed::new(ClockMode::Manual);
        let name = pointed.story.name();
        let mut capture = pointed.story.ext();
        let session = capture.start_session_with(&name, Options::PaintCursors);
        let ask = |capture: &mut CaptureClient| {
            capture.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1)
        };
        let first = ask(&mut capture);
        pointed.story.serve_ext(&mut capture);
        capture.destroy_frame(first);
        let mut next = ask(&mut capture);
        pointed.story.serve_ext(&mut capture);
        advance(&mut pointed, Duration::from_millis(1_003));
        pointed.move_by((40.0, 0.0));
        for by in [Duration::ZERO, Duration::ZERO, after] {
            advance(&mut pointed, by);
        }
        capture.roundtrip(&mut pointed.story.compositor);
        if capture.frame(next).ready {
            // The cursor alone, before the program drew.
            capture.destroy_frame(next);
            next = ask(&mut capture);
            capture.roundtrip(&mut pointed.story.compositor);
        }
        let committed = pointed.story.compositor.now();
        pointed.story.commit(BLUE);
        pointed.story.serve_ext(&mut capture);
        let told = capture.frame(next).clone();
        assert!(told.ready, "{after:?}: {told:?}");
        assert_eq!(rgb(capture.pixel(next, 100, 100)), BLUE_RGB, "{after:?}");
        let waited = told.presented.expect("a time") - committed;
        assert!(waited < Duration::from_millis(17), "{after:?}: {waited:?}");
    }
}

/// A program's frame too late for the refresh that a moved pointer waits for is drawn as late as without it.
#[test]
fn a_moved_pointer_has_no_frame_drawn_ahead() {
    let mut pointed = Pointed::new(ClockMode::Manual);
    let name = pointed.story.name();
    let mut capture = pointed.story.ext();
    let session = capture.start_session_with(&name, Options::PaintCursors);
    let ask =
        |capture: &mut CaptureClient| capture.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
    let first = ask(&mut capture);
    pointed.story.serve_ext(&mut capture);
    capture.destroy_frame(first);
    let next = ask(&mut capture);
    capture.roundtrip(&mut pointed.story.compositor);
    advance(&mut pointed, Duration::from_millis(1_003));
    pointed.story.commit(BLUE);
    advance(&mut pointed, Duration::ZERO);
    capture.roundtrip(&mut pointed.story.compositor);
    let shown = capture.frame(next).presented.expect("a frame");
    capture.destroy_frame(next);
    ask(&mut capture);
    capture.roundtrip(&mut pointed.story.compositor);
    pointed.move_by((40.0, 0.0));
    advance(&mut pointed, Duration::ZERO);
    // 1 ms before the refresh after: too late for it.
    let before = shown + Duration::from_micros(15_600) - pointed.story.compositor.now();
    advance(&mut pointed, before);
    pointed.story.commit(GREEN);
    let drawn = pointed.story.compositor.counters().frames_drawn;
    advance(&mut pointed, Duration::from_millis(3));
    assert_eq!(
        pointed.story.compositor.counters().frames_drawn,
        drawn,
        "drawn ahead"
    );
    advance(&mut pointed, Duration::from_millis(13));
    assert_eq!(pointed.story.compositor.counters().frames_drawn, drawn + 1);
}

/// A recorder that asks frames without a pause has one a refresh at most while the pointer moves, a
/// shortest refresh apart where the rate varies.
#[test]
fn a_moving_pointer_gives_a_frame_a_refresh() {
    let fast = OutputMode::new(WHOLE.0, WHOLE.1, 240.0, 1.0).expect("a mode");
    let variable = fast.with_vrr(48.0).expect("a range");
    for (mode, period) in [(small_output(), 16_666), (variable, 4_166)] {
        let mut pointed = Pointed::new(ClockMode::Manual);
        let output = pointed.story.output;
        let compositor = &mut pointed.story.compositor;
        compositor.configure_output(output, mode).expect("a mode");
        pointed.settle();
        let name = pointed.story.name();
        let mut capture = pointed.story.ext();
        let session = capture.start_session_with(&name, Options::PaintCursors);
        let mut last = capture.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
        let mut times = Vec::new();
        for step in 0..120 {
            pointed.move_by((f64::from(step % 50), 0.0));
            advance(&mut pointed, Duration::from_millis(1));
            capture.roundtrip(&mut pointed.story.compositor);
            capture.roundtrip(&mut pointed.story.compositor);
            if capture.frame(last).ready {
                times.push(capture.frame(last).presented.expect("a time"));
                capture.destroy_frame(last);
                last = capture.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
                capture.roundtrip(&mut pointed.story.compositor);
            }
        }
        // The steps of 1 ms may miss a refresh, never by more than one of them.
        let most = 120_000 / period + 1;
        let fewest = 120_000 / (period + 1_000) - 1;
        assert!((fewest..=most).contains(&times.len()), "{times:?}");
        let period = Duration::from_micros(period as u64);
        assert!(
            times.windows(2).all(|two| two[1] - two[0] >= period),
            "{times:?}"
        );
    }
}

/// An agent's capture without the cursor does not wait for the refresh of one that asks it; a
/// client's, which comes at a refresh, shares it, and nothing is drawn for either.
#[test]
fn an_agents_capture_without_the_cursor_waits_for_no_other() {
    let mut pointed = Pointed::new(ClockMode::Manual);
    // At rest, and between two refreshes: at one, a capture that waits for it would come at once.
    advance(&mut pointed, Duration::from_millis(1_008));
    let target = CaptureTarget::Output {
        output: Some(pointed.story.output),
        region: None,
    };
    let compositor = &mut pointed.story.compositor;
    let with = compositor.capture_with_pointer(target, CaptureSize::Physical, None);
    with.expect("a capture is taken");
    let name = pointed.story.name();
    let mut capture = pointed.story.ext();
    let session = capture.start_session(&name);
    let plain = capture.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
    capture.roundtrip(&mut pointed.story.compositor);
    let began = pointed.story.compositor.now();
    let drawn = pointed.story.compositor.counters().frames_drawn;
    pointed.story.capture().expect("a capture is taken");
    pointed.story.captured().expect("an image, at once");
    capture.roundtrip(&mut pointed.story.compositor);
    assert_eq!(pointed.story.compositor.now(), began);
    assert!(!capture.frame(plain).ready, "copied before its refresh");

    pointed.story.serve_ext(&mut capture);
    let told = capture.frame(plain).clone();
    assert!(told.ready, "{told:?}");
    let waited = told.presented.expect("a time") - began;
    assert!(waited < Duration::from_millis(17), "{waited:?}");
    assert_eq!(pointed.story.compositor.counters().frames_drawn, drawn);
}

/// What a cursor shows is news however it came to: drawn while it was hidden, or another part of its
/// buffer shown by a commit with none.
#[test]
fn a_cursor_that_looks_otherwise_is_news() {
    let mut pointed = Pointed::new(ClockMode::Manual);
    let name = pointed.story.name();
    let mut capture = pointed.story.ext();
    let session = capture.start_session_with(&name, Options::PaintCursors);
    let ask =
        |capture: &mut CaptureClient| capture.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
    let (x, y, ..) = pointed.cursor_at((0, 0));
    let first = ask(&mut capture);
    pointed.story.serve_ext(&mut capture);
    assert_eq!(rgb(capture.pixel(first, x, y)), GREEN_RGB);
    capture.destroy_frame(first);

    let cursor = pointed.cursor.clone();
    let serial = pointed.program.pointer_enter_serial();
    pointed.program.set_cursor(serial, None);
    // Its left half blue, the other green.
    let halves: Vec<u32> = (0..32 * 16)
        .map(|at| if at % 32 < 16 { BLUE } else { GREEN })
        .collect();
    pointed
        .program
        .client
        .attach_pixels_to(&cursor, 32, 16, &halves);
    let viewport = pointed.program.client.viewport_of(&cursor);
    viewport.set_source(0.0, 0.0, 16.0, 16.0);
    cursor.commit();
    pointed
        .program
        .set_cursor_held_at(serial, Some(&cursor), HOTSPOT);
    pointed.settle();
    let next = ask(&mut capture);
    pointed.story.serve_ext(&mut capture);
    assert!(capture.frame(next).ready, "it is blue now");
    assert_eq!(rgb(capture.pixel(next, x, y)), BLUE_RGB);
    capture.destroy_frame(next);

    let last = ask(&mut capture);
    pointed.story.serve_ext(&mut capture);
    assert!(!capture.frame(last).ready, "nothing changed");
    viewport.set_source(16.0, 0.0, 16.0, 16.0);
    pointed.commit_cursor();
    pointed.story.serve_ext(&mut capture);
    assert!(capture.frame(last).ready, "it is green again");
    assert_eq!(rgb(capture.pixel(last, x, y)), GREEN_RGB);
}

/// Only what shows at the pointer is news: neither a cursor's commit that draws nothing, nor one of a
/// surface that is the cursor no more.
#[test]
fn a_commit_that_changes_nothing_at_the_pointer_is_no_news() {
    let mut pointed = Pointed::new(ClockMode::Manual);
    let name = pointed.story.name();
    let mut capture = pointed.story.ext();
    let session = capture.start_session_with(&name, Options::PaintCursors);
    let ask =
        |capture: &mut CaptureClient| capture.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
    let first = ask(&mut capture);
    pointed.story.serve_ext(&mut capture);
    capture.destroy_frame(first);
    let next = ask(&mut capture);
    pointed.story.serve_ext(&mut capture);
    let cursor = pointed.cursor.clone();
    pointed.program.client.request_frame_of(&cursor, 0);
    pointed.commit_cursor();
    pointed.story.serve_ext(&mut capture);
    assert!(!capture.frame(next).ready, "nothing was drawn");

    // Another surface takes its place.
    let other = pointed.program.client.bare_surface();
    let serial = pointed.program.pointer_enter_serial();
    pointed.program.set_cursor(serial, Some(&other));
    fill(&mut pointed.program.client, &other, 8, BLUE);
    other.commit();
    pointed.settle();
    pointed.story.serve_ext(&mut capture);
    assert!(capture.frame(next).ready);
    capture.destroy_frame(next);
    let last = ask(&mut capture);
    pointed.story.serve_ext(&mut capture);
    fill(&mut pointed.program.client, &cursor, 16, GREEN);
    pointed.commit_cursor();
    pointed.story.serve_ext(&mut capture);
    assert!(!capture.frame(last).ready, "it shows no more");
}

/// A wlr frame given while an earlier one of its region is still copied tells the place of the cursor
/// in that one too.
#[test]
fn damage_counts_the_cursors_of_the_copies_still_out() {
    let mut pointed = Pointed::new(ClockMode::Manual);
    let name = pointed.story.name();
    let mut wlr = pointed.story.wlr();
    let ask = |wlr: &mut WlrCaptureClient| {
        let frame = wlr.frame_with_pointer(&name, None);
        wlr.copy(frame, Format::Xrgb8888, WHOLE, true);
        frame
    };
    let first = ask(&mut wlr);
    pointed.story.serve_wlr(&mut wlr);
    assert!(wlr.events(first).ready());
    pointed.story.compositor.hold_captures(true);
    pointed.move_by((40.0, 0.0));
    let second = ask(&mut wlr);
    pointed.story.serve_wlr(&mut wlr);
    // Back where the first copy has it.
    pointed.move_by((0.0, 0.0));
    let third = ask(&mut wlr);
    pointed.story.serve_wlr(&mut wlr);
    pointed.story.compositor.hold_captures(false);
    pointed.story.serve_wlr(&mut wlr);
    assert!(wlr.events(second).ready() && wlr.events(third).ready());
    let (x, y, ..) = pointed.cursor_at((40, 0));
    let told = &wlr.events(third).damage;
    let holds = |&(left, top, width, height): &Place| {
        left <= x && top <= y && x + 16 <= left + width && y + 16 <= top + height
    };
    assert!(told.iter().any(holds), "{told:?} without ({x}, {y})");
}

/// With as many outputs as Yuna has at most, the cursor shows still.
#[test]
fn a_cursor_shows_with_every_output_there_can_be() {
    let mut pointed = Pointed::new(ClockMode::Manual);
    let compositor = &mut pointed.story.compositor;
    while compositor.add_output(small_output()).is_ok() {}
    assert_eq!(compositor.output_descriptions().len(), 16);
    pointed.settle();
    let expected = pointed.cursor_at((0, 0));
    assert_eq!(pointed.more(), Some((expected, GREEN_RGB)));
}

/// `overlay_cursor` shows it to a wlr frame, whole or of a region, in `wl_shm` or a dmabuf; a frame
/// with damage that asks it waits for it alone, whatever the frames without it copied.
#[test]
fn a_wlr_frame_shows_the_cursor_it_asks() {
    let mut pointed = Pointed::new(ClockMode::Manual);
    let name = pointed.story.name();
    let mut wlr = pointed.story.wlr();
    let (x, y, ..) = pointed.cursor_at((0, 0));
    let region = (x as i32, y as i32, 30, 20);
    let green = [0, 255, 0];
    let whole = wlr.frame_with_pointer(&name, None);
    let part = wlr.frame_with_pointer(&name, Some(region));
    let plain = wlr.frame(&name, None);
    wlr.copy(whole, Format::Xrgb8888, WHOLE, true);
    wlr.copy(part, Format::Xrgb8888, (30, 20), true);
    wlr.copy(plain, Format::Xrgb8888, WHOLE, true);
    pointed.story.serve_wlr(&mut wlr);
    for frame in [whole, part, plain] {
        assert!(wlr.events(frame).ready(), "{:?}", wlr.events(frame));
    }
    assert_eq!(wlr.pixel(whole, x, y)[..3], green);
    assert_eq!(wlr.pixel(part, 0, 0)[..3], green);
    assert_eq!(wlr.pixel(part, 15, 15)[..3], green);
    assert_ne!(wlr.pixel(part, 16, 15)[..3], green);
    assert_ne!(wlr.pixel(plain, x, y)[..3], green);

    // A dmabuf where the renderer writes one.
    let asked = wlr.frame_with_pointer(&name, None);
    wlr.roundtrip(&mut pointed.story.compositor);
    if wlr.events(asked).dmabuf.is_some() {
        copy_into_a_dmabuf(&mut wlr, asked, true);
    } else {
        wlr.copy(asked, Format::Xrgb8888, WHOLE, true);
    }
    let still = wlr.frame(&name, None);
    wlr.copy(still, Format::Xrgb8888, WHOLE, true);
    pointed.story.serve_wlr(&mut wlr);
    assert!(!wlr.events(asked).ready() && !wlr.events(still).ready());
    pointed.move_by((40.0, 0.0));
    pointed.story.serve_wlr(&mut wlr);
    assert!(wlr.events(asked).ready(), "{:?}", wlr.events(asked));
    assert!(!wlr.events(still).ready());
    assert_eq!(wlr.pixel(asked, x + 40, y)[..3], green);
    assert_ne!(wlr.pixel(asked, x, y)[..3], green);
}

/// A drag's icon shows under the pointer in the captures that ask it, moved by its commits' offsets,
/// until the drag ends; an output never draws it.
#[test]
fn a_drags_icon_shows_in_the_captures_that_ask_it_alone() {
    let mut story = Story::new(ClockMode::Manual);
    let mut program = SelectionClient::connect(&mut story.compositor);
    program.take_pointer(&mut story.compositor);
    let window = windows_of(&story.compositor)[0];
    crate::drags::open(&mut story.compositor, &mut program.client);
    let own = *windows_of(&story.compositor).last().expect("its window");
    assert_ne!(own, window);
    let (_, x, y) = inside(&story.compositor, own);
    let output = story.output;
    let move_to = |story: &mut Story, (x, y): (f64, f64)| {
        story
            .compositor
            .pointer_move(Some(output), x, y)
            .expect("a move");
    };
    move_to(&mut story, (x, y));
    story
        .compositor
        .pointer_button(BUTTON_LEFT, true)
        .expect("a press");
    program.roundtrip(&mut story.compositor);
    let icon = program.client.bare_surface();
    let origin = program.client.window(0).surface.clone();
    let serial = program.press_serial();
    program.start_drag_with_icon(&origin, &icon, serial);
    fill(&mut program.client, &icon, 32, GREEN);
    icon.commit();
    program.roundtrip(&mut story.compositor);
    story.settle();

    let (x, y) = (x + 30.0, y + 30.0);
    move_to(&mut story, (x, y));
    let drawn = story.compositor.counters().frames_drawn;
    let (left, top) = (x as u32, y as u32);
    assert_eq!(more(&mut story), Some(((left, top, 32, 32), GREEN_RGB)));
    fill(&mut program.client, &icon, 32, GREEN);
    icon.offset(-5, 7);
    icon.commit();
    program.roundtrip(&mut story.compositor);
    story.settle();
    let moved = (left - 5, top + 7, 32, 32);
    assert_eq!(more(&mut story), Some((moved, GREEN_RGB)));
    assert_eq!(story.compositor.counters().frames_drawn, drawn);

    story
        .compositor
        .pointer_button(BUTTON_LEFT, false)
        .expect("a release");
    program.roundtrip(&mut story.compositor);
    story.settle();
    assert_eq!(more(&mut story), None, "the drag is over");
}

/// A GPU lost, or an output removed, while a capture with the cursor is copied or waits: each is
/// answered once, and the next one has it.
#[test]
fn a_loss_or_an_output_removed_ends_the_captures_with_the_cursor() {
    let mut pointed = Pointed::new(ClockMode::Manual);
    let name = pointed.story.name();
    let mut capture = pointed.story.ext();
    let session = capture.start_session_with(&name, Options::PaintCursors);
    pointed.story.compositor.hold_captures(true);
    let lost = capture.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
    pointed.story.serve_ext(&mut capture);
    assert_eq!(pointed.story.compositor.captures_copied(), 1);
    pointed.story.compositor.lose_gpu();
    pointed.story.compositor.hold_captures(false);
    pointed.story.serve_ext(&mut capture);
    assert_eq!(capture.frame(lost).failed, Some(FailureReason::Unknown));
    capture.destroy_frame(lost);
    let expected = pointed.cursor_at((0, 0));
    assert_eq!(pointed.more(), Some((expected, GREEN_RGB)));

    let given = capture.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
    pointed.story.serve_ext(&mut capture);
    assert!(capture.frame(given).ready);
    capture.destroy_frame(given);
    let another = small_output();
    pointed
        .story
        .compositor
        .add_output(another)
        .expect("another output");
    pointed.settle();
    let waiting = capture.capture(session, Format::Xrgb8888, WHOLE.0, WHOLE.1);
    pointed.story.serve_ext(&mut capture);
    assert!(!capture.frame(waiting).ready);
    let output = pointed.story.output;
    pointed
        .story
        .compositor
        .remove_output(output)
        .expect("it goes");
    pointed.story.serve_ext(&mut capture);
    assert_eq!(capture.frame(waiting).failed, Some(FailureReason::Stopped));
    pointed.story.assert_over();
}

/// MCP's `capture` shows it with `cursor`, and not without.
#[test]
fn an_agent_asks_the_cursor() {
    let mut mcp = Mcp::new(ClockMode::Manual);
    let created = mcp.call(
        "seat",
        json!({"action": "create", "width": 640, "height": 360, "scale": 1}),
    );
    let seat = created["json"]["seat"].as_u64().expect("a handle");
    let compositor = mcp.server.compositor();
    let mut program = InputClient::connect(compositor, SEAT);
    open(&mut program, compositor);
    crate::seats::settle(compositor);
    let window: WindowId = windows_of(compositor)[0];
    let (output, x, y) = inside(compositor, window);
    compositor.pointer_move(Some(output), x, y).expect("a move");
    program.roundtrip(compositor);
    let cursor = program.client.bare_surface();
    program.set_cursor(program.pointer_enter_serial(), Some(&cursor));
    fill(&mut program.client, &cursor, 16, GREEN);
    cursor.commit();
    program.roundtrip(compositor);
    let mut image = |id: u64, arguments: Value| {
        mcp.send(&capture_request(id, arguments));
        mcp.replies();
        // The manual clock never passes real time.
        std::thread::sleep(Duration::from_millis(25));
        let moved = mcp.call("clock", json!({"action": "advance", "by_ms": 20}));
        assert_eq!(moved["isError"], json!(false), "{moved}");
        let reply = wait_for(&mut mcp, id, Duration::from_secs(10));
        image_of(&reply.expect("a reply"))
    };
    let (width, _, plain) = image(900, json!({"seat": seat}));
    let (.., with_cursor) = image(901, json!({"seat": seat, "cursor": true}));
    let place = (x as u32, y as u32, 16, 16);
    assert_eq!(
        difference(width, &plain, &with_cursor),
        Some((place, GREEN_RGB))
    );
}
