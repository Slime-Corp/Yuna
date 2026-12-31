//! `ext-image-copy-capture-v1` through `wayland-client`
//! ([ADR-0038](../../../../docs/adr/0038-captures-coordinates-windows-and-wayland.md)): a client
//! captures its own seat's output into its `wl_shm` buffer, in both formats offered; a later frame
//! waits for new content, and costs nothing at rest; a buffer that does not fit and
//! a removed output fail as the protocol says.
//!
//! The output here is 640 × 360 pixels at 60 Hz and scale 1, so that a window's buffer pixel is
//! an output's pixel: its column is (640 − 3 × 16) / 2 = 296 wide, at (16, 16).

use std::time::Duration;

use yuna_clock::ClockMode;
use yuna_core::{
    Compositor, Config, MAX_CAPTURE_SESSIONS, MAX_CAPTURE_SESSIONS_PER_CLIENT, OutputMode,
};
use yuna_types::{OutputId, PixelRect};

use crate::capture_client::{CaptureClient, FailureReason, Format};
use crate::client::Client;
use crate::on_output;
use crate::wlr_capture_client::WlrCaptureClient;
use crate::{BLUE, RED, agents_compositor, assert_rests, run_armed_deadlines};

pub(crate) fn small_output() -> OutputMode {
    OutputMode::new(640, 360, 60.0, 1.0).expect("a mode")
}

/// A manual-clock compositor of one small output on the owner's seat, with a window of `colour`
/// drawn on it.
pub(crate) fn compositor_with_a_window(colour: u32) -> (Compositor, Client) {
    let mut compositor = Compositor::new(Config {
        outputs: vec![small_output()],
        clock: ClockMode::Manual,
        listen: false,
        ..crate::checked()
    })
    .expect("the compositor starts");
    let mut client = Client::connect(&mut compositor);
    let window = client.open_window(&mut compositor);
    client.ack(window);
    let configure = client
        .window(window)
        .configures
        .last()
        .expect("a configure")
        .clone();
    client.attach(window, configure.width, configure.height, colour);
    client.commit(window);
    client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    (compositor, client)
}

/// Pixel (`x`, `y`) of output 1 as the renderer holds it: R, G, B, A.
pub(crate) fn output_pixel(compositor: &mut Compositor, x: i32, y: i32) -> [u8; 4] {
    let pixel = compositor
        .read_pixels(OutputId(1), PixelRect::pixel(on_output(x), on_output(y)))
        .expect("a pixel");
    [pixel[0], pixel[1], pixel[2], pixel[3]]
}

/// A session is told the output's physical size and `wl_shm`'s two formats; its first frame is the frame
/// the output holds, ready at the next refresh with full damage and the time of its boundary, in the
/// buffer's own order of bytes.
#[test]
fn a_client_captures_its_seats_output_into_its_buffer() {
    let (mut compositor, _client) = compositor_with_a_window(RED);
    let background = output_pixel(&mut compositor, 0, 0);
    let mut capture = CaptureClient::connect(&mut compositor);
    let session = capture.start_session("HEADLESS-1");
    capture.roundtrip(&mut compositor);
    let events = capture.session(session).clone();
    assert_eq!(events.buffer_size, Some((640, 360)));
    assert_eq!(events.formats, [Format::Argb8888, Format::Xrgb8888]);
    assert_eq!((events.done, events.stopped), (1, false));

    // A session's first frame waits for nothing new; each format gets a session of its own.
    for format in [Format::Argb8888, Format::Xrgb8888] {
        let session = capture.start_session("HEADLESS-1");
        let frame = capture.capture(session, format, 640, 360);
        capture.roundtrip(&mut compositor);
        run_armed_deadlines(&mut compositor);
        capture.roundtrip(&mut compositor);
        let events = capture.frame(frame).clone();
        assert!(events.ready, "{format:?}: {events:?}");
        assert_eq!(events.failed, None);
        assert_eq!(events.damage, [(0, 0, 640, 360)]);
        let presented = events.presented.expect("a presentation time");
        assert!(presented <= compositor.now() + Duration::from_millis(17));
        let in_memory = |[r, g, b, a]: [u8; 4]| [b, g, r, a];
        assert_eq!(
            capture.pixel(frame, 100, 100),
            in_memory([255, 0, 0, 255]),
            "{format:?}"
        );
        assert_eq!(
            capture.pixel(frame, 15, 100),
            in_memory(background),
            "{format:?}"
        );
        assert_eq!(
            capture.pixel(frame, 16, 100),
            in_memory([255, 0, 0, 255]),
            "{format:?}"
        );
    }
}

/// After its first frame, a session's next waits for a refresh that draws something: at rest
/// nothing is drawn for it and nothing wakes; a commit that changes the window brings it.
#[test]
fn a_later_frame_waits_for_new_content_and_costs_nothing_at_rest() {
    let (mut compositor, mut client) = compositor_with_a_window(RED);
    let mut capture = CaptureClient::connect(&mut compositor);
    let session = capture.start_session("HEADLESS-1");
    let first = capture.capture(session, Format::Xrgb8888, 640, 360);
    capture.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    capture.roundtrip(&mut compositor);
    assert!(capture.frame(first).ready);
    capture.destroy_frame(first);

    let second = capture.capture(session, Format::Xrgb8888, 640, 360);
    capture.roundtrip(&mut compositor);
    assert_eq!(capture.frame(second).clone(), Default::default());
    assert_rests(&mut compositor);
    capture.roundtrip(&mut compositor);
    assert!(!capture.frame(second).ready);

    let configure = client
        .window(0)
        .configures
        .last()
        .expect("a configure")
        .clone();
    client.attach(0, configure.width, configure.height, BLUE);
    client.commit(0);
    client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    capture.roundtrip(&mut compositor);
    let events = capture.frame(second).clone();
    assert!(events.ready, "{events:?}");
    assert_eq!(capture.pixel(second, 100, 100), [255, 0, 0, 255]);
}

/// A session's first frame asked while a frame is on its way is that frame.
#[test]
fn a_first_frame_is_the_one_on_its_way() {
    let (mut compositor, mut client) = compositor_with_a_window(RED);
    let configure = client
        .window(0)
        .configures
        .last()
        .expect("a configure")
        .clone();
    client.attach(0, configure.width, configure.height, BLUE);
    client.commit(0);
    client.roundtrip(&mut compositor);
    let refresh = compositor.next_deadline().expect("a refresh armed");
    assert!(refresh > compositor.now());
    let mut capture = CaptureClient::connect(&mut compositor);
    let session = capture.start_session("HEADLESS-1");
    let frame = capture.capture(session, Format::Argb8888, 640, 360);
    capture.roundtrip(&mut compositor);
    assert!(!capture.frame(frame).ready);
    compositor
        .advance(refresh - compositor.now())
        .expect("the clock moves");
    capture.roundtrip(&mut compositor);
    assert!(capture.frame(frame).ready);
    assert_eq!(capture.pixel(frame, 100, 100), [255, 0, 0, 255]);
}

/// An agent's seat's client captures the output of its seat, as the owner's does.
#[test]
fn an_agents_client_captures_its_seats_output() {
    let mut compositor = agents_compositor();
    let output = compositor.add_output(small_output()).expect("an output");
    run_armed_deadlines(&mut compositor);

    let mut capture = CaptureClient::connect(&mut compositor);
    let session = capture.start_session(&format!("HEADLESS-{}", output.0));
    capture.roundtrip(&mut compositor);
    assert!(!capture.session(session).stopped);
    let frame = capture.capture(session, Format::Argb8888, 640, 360);
    capture.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    capture.roundtrip(&mut compositor);
    assert!(capture.frame(frame).ready);
}

/// A buffer narrower or shorter than the output fails its frame as not fitting the constraints;
/// the session goes on. `wl_shm` itself refuses a buffer of a format it does not offer.
#[test]
fn a_buffer_that_does_not_fit_fails_its_frame() {
    let (mut compositor, _client) = compositor_with_a_window(RED);
    let mut capture = CaptureClient::connect(&mut compositor);
    let session = capture.start_session("HEADLESS-1");
    let small = capture.capture(session, Format::Argb8888, 320, 360);
    capture.roundtrip(&mut compositor);
    assert_eq!(
        capture.frame(small).failed,
        Some(FailureReason::BufferConstraints)
    );
    capture.destroy_frame(small);
    let short = capture.capture(session, Format::Argb8888, 640, 180);
    capture.roundtrip(&mut compositor);
    assert_eq!(
        capture.frame(short).failed,
        Some(FailureReason::BufferConstraints)
    );
    capture.destroy_frame(short);
    let fits = capture.capture(session, Format::Argb8888, 640, 360);
    capture.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    capture.roundtrip(&mut compositor);
    assert!(capture.frame(fits).ready);
}

/// A removed output stops its sessions, and fails the frame that waited on it.
#[test]
fn a_removed_output_stops_its_sessions() {
    let mut compositor = Compositor::new(Config {
        outputs: vec![small_output(), small_output()],
        clock: ClockMode::Manual,
        listen: false,
        ..crate::checked()
    })
    .expect("the compositor starts");
    run_armed_deadlines(&mut compositor);
    let mut capture = CaptureClient::connect(&mut compositor);
    let session = capture.start_session("HEADLESS-2");
    let first = capture.capture(session, Format::Argb8888, 640, 360);
    capture.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    capture.roundtrip(&mut compositor);
    assert!(capture.frame(first).ready);
    capture.destroy_frame(first);
    let waiting = capture.capture(session, Format::Argb8888, 640, 360);
    capture.roundtrip(&mut compositor);
    compositor.remove_output(OutputId(2)).expect("removed");
    capture.roundtrip(&mut compositor);
    assert!(capture.session(session).stopped);
    assert_eq!(capture.frame(waiting).failed, Some(FailureReason::Stopped));
}

/// A client keeps at most 4 sessions, and all clients 16 together; a session past either bound
/// is stopped at once, and one closed makes room.
#[test]
fn capture_sessions_are_bounded_per_client_and_in_all() {
    let (mut compositor, _client) = compositor_with_a_window(RED);
    let mut clients: Vec<CaptureClient> = Vec::new();
    for _ in 0..MAX_CAPTURE_SESSIONS / MAX_CAPTURE_SESSIONS_PER_CLIENT {
        let mut capture = CaptureClient::connect(&mut compositor);
        let sessions: Vec<usize> = (0..=MAX_CAPTURE_SESSIONS_PER_CLIENT)
            .map(|_| capture.start_session("HEADLESS-1"))
            .collect();
        capture.roundtrip(&mut compositor);
        let stopped: Vec<bool> = sessions
            .iter()
            .map(|&s| capture.session(s).stopped)
            .collect();
        assert_eq!(stopped.iter().filter(|&&s| s).count(), 1);
        assert!(stopped[MAX_CAPTURE_SESSIONS_PER_CLIENT]);
        clients.push(capture);
    }
    let mut last = CaptureClient::connect(&mut compositor);
    let refused = last.start_session("HEADLESS-1");
    last.roundtrip(&mut compositor);
    assert!(last.session(refused).stopped);
    drop(clients.pop());
    compositor
        .dispatch(Some(Duration::ZERO))
        .expect("the compositor dispatches");
    let kept = last.start_session("HEADLESS-1");
    last.roundtrip(&mut compositor);
    assert!(!last.session(kept).stopped);
}

/// A client that leaves with a frame waiting takes nothing with it: Yuna draws the next change
/// and rests.
#[test]
fn a_client_that_leaves_with_a_frame_waiting_leaves_nothing() {
    let (mut compositor, mut client) = compositor_with_a_window(RED);
    let mut capture = CaptureClient::connect(&mut compositor);
    let session = capture.start_session("HEADLESS-1");
    let first = capture.capture(session, Format::Argb8888, 640, 360);
    capture.roundtrip(&mut compositor);
    capture.destroy_frame(first);
    capture.capture(session, Format::Argb8888, 640, 360);
    capture.roundtrip(&mut compositor);
    assert_eq!(compositor.pending_captures(), 1);
    drop(capture);
    compositor
        .dispatch(Some(Duration::ZERO))
        .expect("the compositor dispatches");
    assert_eq!(
        compositor.pending_captures(),
        0,
        "the frame of a client gone still waits"
    );
    let configure = client
        .window(0)
        .configures
        .last()
        .expect("a configure")
        .clone();
    client.attach(0, configure.width, configure.height, BLUE);
    client.commit(0);
    client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    assert_eq!(output_pixel(&mut compositor, 100, 100), [0, 0, 255, 255]);
    assert_rests(&mut compositor);
}

/// Content drawn after a session's frame and before its next is not lost: the next frame is
/// the newest, at the output's next refresh, though nothing changes after it is asked.
#[test]
fn content_drawn_between_two_frames_is_the_next_frame() {
    let (mut compositor, mut client) = compositor_with_a_window(RED);
    let mut capture = CaptureClient::connect(&mut compositor);
    let session = capture.start_session("HEADLESS-1");
    let first = capture.capture(session, Format::Xrgb8888, 640, 360);
    capture.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    capture.roundtrip(&mut compositor);
    assert!(capture.frame(first).ready);
    capture.destroy_frame(first);
    // The window turns blue, and the output draws it, while the client reads its frame.
    let configure = client
        .window(0)
        .configures
        .last()
        .expect("a configure")
        .clone();
    client.attach(0, configure.width, configure.height, BLUE);
    client.commit(0);
    client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    let second = capture.capture(session, Format::Xrgb8888, 640, 360);
    capture.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    capture.roundtrip(&mut compositor);
    assert!(capture.frame(second).ready, "{:?}", capture.frame(second));
    assert_eq!(capture.pixel(second, 100, 100), [255, 0, 0, 255]);
    assert_rests(&mut compositor);
}

/// A frame is copied at an output's refresh, never at once: sessions made one after another
/// cost one copy a refresh, all their first frames together, and a refresh with nothing new
/// draws nothing.
#[test]
fn first_frames_wait_for_the_outputs_refresh_and_draw_nothing() {
    let (mut compositor, mut client) = compositor_with_a_window(RED);
    // The output just drew: its next refresh waits for a boundary.
    let configure = client
        .window(0)
        .configures
        .last()
        .expect("a configure")
        .clone();
    client.attach(0, configure.width, configure.height, RED);
    client.commit(0);
    client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    let drawn = compositor.counters().frames_drawn;
    let mut capture = CaptureClient::connect(&mut compositor);
    let frames: Vec<usize> = (0..3)
        .map(|_| {
            let session = capture.start_session("HEADLESS-1");
            capture.capture(session, Format::Argb8888, 640, 360)
        })
        .collect();
    capture.roundtrip(&mut compositor);
    assert!(frames.iter().all(|&f| !capture.frame(f).ready));
    let refresh = compositor
        .next_deadline()
        .expect("a refresh armed for the frames");
    assert!(refresh > compositor.now());
    compositor
        .advance(refresh - compositor.now())
        .expect("the clock moves");
    capture.roundtrip(&mut compositor);
    assert!(frames.iter().all(|&f| capture.frame(f).ready));
    assert_eq!(compositor.counters().frames_drawn, drawn);
    assert_rests(&mut compositor);
}

/// A buffer with rows longer than its pixels and an offset in its pool takes the frame, each row at
/// its stride.
#[test]
fn a_buffer_with_its_own_stride_and_offset_takes_the_frame() {
    let (mut compositor, _client) = compositor_with_a_window(RED);
    let background = output_pixel(&mut compositor, 0, 0);
    let mut capture = CaptureClient::connect(&mut compositor);
    let session = capture.start_session("HEADLESS-1");
    let frame = capture.capture_into(session, Format::Argb8888, (640, 360), 640 * 4 + 64, 4096);
    capture.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    capture.roundtrip(&mut compositor);
    assert!(capture.frame(frame).ready, "{:?}", capture.frame(frame));
    let [r, g, b, a] = background;
    assert_eq!(capture.pixel(frame, 0, 0), [b, g, r, a]);
    assert_eq!(capture.pixel(frame, 100, 100), [0, 0, 255, 255]);
    assert_eq!(capture.pixel(frame, 100, 359), [b, g, r, a]);
}

/// A buffer larger than the session was told fails at once, as a smaller one: its edges would keep what
/// they held.
#[test]
fn a_buffer_of_another_size_fails() {
    let (mut compositor, _client) = compositor_with_a_window(RED);
    let mut capture = CaptureClient::connect(&mut compositor);
    for size in [(641, 360), (640, 361), (639, 360), (640, 359)] {
        let session = capture.start_session("HEADLESS-1");
        let frame = capture.capture(session, Format::Argb8888, size.0, size.1);
        capture.roundtrip(&mut compositor);
        let failed = capture.frame(frame).failed;
        assert_eq!(failed, Some(FailureReason::BufferConstraints), "{size:?}");
        capture.destroy_session(session);
    }
}

/// The sessions of a cursor alone are stopped, and asking a second of one cursor session ends its client
/// alone.
#[test]
fn a_cursors_session_is_stopped_and_a_second_ends_its_client() {
    let mut compositor = agents_compositor();
    let output = compositor.add_output(small_output()).expect("an output");
    let name = format!("HEADLESS-{}", output.0);
    let mut other = CaptureClient::connect(&mut compositor);
    let mut capture = CaptureClient::connect(&mut compositor);
    let session = capture.start_cursor_sessions(&name, 1);
    capture.roundtrip(&mut compositor);
    assert!(capture.session(session).stopped);

    capture.start_cursor_sessions(&name, 2);
    let error = capture.client.protocol_error(&mut compositor);
    let cursors = "ext_image_copy_capture_cursor_session_v1".to_owned();
    assert_eq!((error.interface, error.code), (cursors, 1));
    assert_captures(&mut compositor, &mut other, &name);
}

/// What the protocol does not allow ends its client with the error that it names, and Yuna goes on.
#[test]
fn what_a_frame_does_not_allow_ends_its_client_alone() {
    type Step = fn(&mut CaptureClient, &str, usize);
    const FRAME: &str = "ext_image_copy_capture_frame_v1";
    let cases: [(&str, u32, &str, Step); 6] = [
        (
            "ext_image_copy_capture_manager_v1",
            1,
            "an unknown option",
            |capture, name, _| {
                capture.start_session_with_bits(name, 2);
            },
        ),
        (
            "ext_image_copy_capture_session_v1",
            1,
            "a second frame",
            |capture, _, session| {
                capture.frame_alone(session);
                capture.frame_alone(session);
            },
        ),
        (FRAME, 1, "no buffer", |capture, _, session| {
            capture.frame_alone(session).capture();
        }),
        (FRAME, 2, "damage of no size", |capture, _, session| {
            capture.frame_alone(session).damage_buffer(0, 0, 0, 1);
        }),
        (FRAME, 3, "captured twice", |capture, _, session| {
            let frame = capture.capture(session, Format::Argb8888, 640, 360);
            capture.request_capture(frame);
        }),
        (FRAME, 3, "damage once captured", |capture, _, session| {
            let frame = capture.capture(session, Format::Argb8888, 640, 360);
            capture.frame_object(frame).damage_buffer(0, 0, 1, 1);
        }),
    ];
    let mut compositor = agents_compositor();
    let output = compositor.add_output(small_output()).expect("an output");
    let name = format!("HEADLESS-{}", output.0);
    let mut other = CaptureClient::connect(&mut compositor);
    for (interface, code, what, step) in cases {
        let mut capture = CaptureClient::connect(&mut compositor);
        let session = capture.start_session(&name);
        step(&mut capture, &name, session);
        let error = capture.client.protocol_error(&mut compositor);
        let given = (error.interface.as_str(), error.code);
        assert_eq!(given, (interface, code), "{what}");
    }
    assert_captures(&mut compositor, &mut other, &name);
}

/// Asserts that `client`, connected while another was ended, still captures the output `name`.
fn assert_captures(compositor: &mut Compositor, client: &mut CaptureClient, name: &str) {
    let session = client.start_session(name);
    let frame = client.capture(session, Format::Argb8888, 640, 360);
    client.roundtrip(compositor);
    run_armed_deadlines(compositor);
    client.roundtrip(compositor);
    assert!(client.frame(frame).ready, "{:?}", client.frame(frame));
}

/// A frame made before its output went, and captured after, is answered.
#[test]
fn a_frame_captured_once_its_session_is_over_fails() {
    let mut compositor = agents_compositor();
    compositor.add_output(small_output()).expect("an output");
    let output = compositor.add_output(small_output()).expect("another");
    let name = format!("HEADLESS-{}", output.0);
    let mut capture = CaptureClient::connect(&mut compositor);
    let session = capture.start_session(&name);
    let frame = capture.attach(session, Format::Argb8888, (640, 360), 640 * 4, 0);
    capture.roundtrip(&mut compositor);
    compositor.remove_output(output).expect("removed");
    capture.request_capture(frame);
    capture.roundtrip(&mut compositor);
    assert!(capture.session(session).stopped);
    assert_eq!(capture.frame(frame).failed, Some(FailureReason::Stopped));
}

/// Nothing is kept of a client that captured through both protocols and left: neither its objects, nor
/// what it last copied.
#[test]
fn nothing_is_kept_of_a_client_that_captured() {
    let mut compositor = agents_compositor();
    let output = compositor.add_output(small_output()).expect("an output");
    let name = format!("HEADLESS-{}", output.0);
    let mut capture = CaptureClient::connect(&mut compositor);
    capture.start_cursor_sessions(&name, 1);
    let session = capture.start_session(&name);
    let frame = capture.capture(session, Format::Argb8888, 640, 360);
    capture.roundtrip(&mut compositor);
    let mut older = WlrCaptureClient::connect(&mut compositor);
    let copied = older.frame(&name, None);
    older.copy(copied, Format::Xrgb8888, (640, 360), false);
    older.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    capture.roundtrip(&mut compositor);
    older.roundtrip(&mut compositor);
    assert!(capture.frame(frame).ready && older.events(copied).ready());
    // Two sources, a cursor's session, two sessions, a frame and a last copy; a manager, a frame and a last
    // copy.
    assert_eq!(compositor.capture_records(), [7, 3]);

    drop((capture, older));
    for _ in 0..4 {
        compositor
            .dispatch(Some(Duration::ZERO))
            .expect("dispatched");
    }
    assert_eq!(compositor.capture_records(), [0, 0]);
}
