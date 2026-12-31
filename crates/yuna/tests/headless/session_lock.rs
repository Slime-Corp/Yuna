//! `ext-session-lock-v1` ([the rules](../../../../docs/rules/session-lock.md)): from the lock on, no
//! image of any output shows the session, nor does any capture; its locker alone has the keyboard and
//! the pointer; a locker that dies leaves the session locked, and another may take over; one that
//! lives has no rival; locked and at rest, nothing runs.
//!
//! The compositor is an agent's seat, whose outputs are `captures_out.rs`'s, 640 × 360 at scale 1. The
//! session is red on Yuna's background; the locker is green, or blue for the second. An image of a
//! locked output is read whole: each of its pixels is the locker's or black.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use proptest::prelude::*;
use serde_json::json;
use yuna_clock::ClockMode;
use yuna_core::{
    BUTTON_LEFT, CaptureSize, CaptureTarget, CaptureTicket, Compositor, FingerPlace, FrameOutcome,
    HeldFrames, LOCKED, OutputMode, PageLimits, TouchStep,
};
use yuna_ipc::Command;
use yuna_types::{OutputId, PixelRect, WindowId};

use crate::capture_client::{CaptureClient, Format, Options};
use crate::captures::capture_request;
use crate::captures_out::{WHOLE, small_output};
use crate::client::{Client, Parent, Placement};
use crate::input_client::{InputClient, InputEvent, TextEvent};
use crate::lock_client::Locker;
use crate::mcp::Mcp;
use crate::seats::{click, inside, open, windows_of};
use crate::selection_client::{SelectionClient, SourceDragEvent};
use crate::virtual_input_client::{VirtualDriver, wait_for_keymaps};
use crate::wlr_capture_client::WlrCaptureClient;
use crate::x11_client::{Image, WindowSpec, step};
use crate::x11_windows::{X11Seat, at_1, button_press_at, click_at, off, open_drawn, pump, wait};
use crate::{BLUE, RED, agents_compositor, assert_rests, manual_compositor, run_armed_deadlines};

const GREEN: u32 = 0xFF_00_FF_00;
const BLACK: u32 = 0xFF_00_00_00;
const FIRST: &str = "HEADLESS-1";
/// evdev's key A.
const KEY_A: u32 = 30;
const LOCK: &str = "ext_session_lock_v1";
const LOCK_SURFACE: &str = "ext_session_lock_surface_v1";

/// Runs until nothing is drawn, copied nor due.
fn settle(compositor: &mut Compositor) {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        run_armed_deadlines(compositor);
        let wait = Some(Duration::from_millis(1));
        compositor
            .dispatch(wait)
            .expect("the compositor dispatches");
        let is_at_rest = !compositor.is_drawing()
            && compositor.next_deadline().is_none()
            && compositor.captures_copied() == 0;
        if is_at_rest {
            return;
        }
        assert!(Instant::now() < until, "it never rests");
    }
}

/// The colours of `output`'s last image, `0xAARRGGBB`.
fn colours(compositor: &mut Compositor, output: OutputId) -> BTreeSet<u32> {
    let (width, height) = compositor
        .output_descriptions()
        .into_iter()
        .find(|it| it.id == output)
        .map(|it| (it.mode.width(), it.mode.height()))
        .expect("the output");
    let whole = PixelRect {
        x: 0,
        y: 0,
        width,
        height,
    };
    let pixels = compositor.read_pixels(output, whole).expect("its image");
    let pixels = pixels.as_chunks::<4>().0;
    let argb = |&[r, g, b, a]: &[u8; 4]| u32::from_be_bytes([a, r, g, b]);
    distinct(pixels.iter().map(argb))
}

/// The colours among `pixels`, each run of one taken once: an image is long, and its runs are few.
fn distinct(pixels: impl Iterator<Item = u32>) -> BTreeSet<u32> {
    let mut last = None;
    pixels
        .filter(|&pixel| last.replace(pixel) != Some(pixel))
        .collect()
}

/// The outcomes of `output`'s frames after number `after`.
fn outcomes_since(compositor: &Compositor, output: OutputId, after: u64) -> Vec<FrameOutcome> {
    let limits = PageLimits {
        frames: 100,
        records: 100,
    };
    let page = compositor.frames(output, after, limits);
    let frames = page.expect("the output's frames").frames;
    frames.iter().map(|frame| frame.outcome).collect()
}

/// The number of `output`'s last frame.
fn last_frame(compositor: &Compositor, output: OutputId) -> u64 {
    outcomes_since(compositor, output, 0).len() as u64
}

/// The colours of an image of `R, G, B` pixels.
fn colours_of_rgb(image: &[u8]) -> BTreeSet<u32> {
    let pixels = image.as_chunks::<3>().0;
    let argb = |&[r, g, b]: &[u8; 3]| u32::from_be_bytes([0xFF, r, g, b]);
    distinct(pixels.iter().map(argb))
}

/// The colours of an image of `B, G, R, x` pixels.
fn colours_of_bgrx(image: &[u8]) -> BTreeSet<u32> {
    let pixels = image.as_chunks::<4>().0;
    let argb = |&[b, g, r, _]: &[u8; 4]| u32::from_be_bytes([0xFF, r, g, b]);
    distinct(pixels.iter().map(argb))
}

fn only(colour: u32) -> BTreeSet<u32> {
    BTreeSet::from([colour])
}

/// An agent's seat of one output, with a red window that has the keyboard.
struct Session {
    compositor: Compositor,
    output: OutputId,
    app: InputClient,
    window: WindowId,
}

impl Session {
    fn new() -> Session {
        Session::on(agents_compositor())
    }

    /// One whose seat has a touchscreen.
    fn with_touch() -> Session {
        let mut compositor = agents_compositor();
        compositor
            .set_seat_has_touch(true)
            .expect("no program came yet");
        Session::on(compositor)
    }

    fn on(mut compositor: Compositor) -> Session {
        let output = compositor.add_output(small_output()).expect("an output");
        let mut app = InputClient::connect(&mut compositor, "agent-2");
        open(&mut app, &mut compositor);
        settle(&mut compositor);
        let window = windows_of(&compositor)[0];
        app.roundtrip(&mut compositor);
        app.take_events();
        let mut session = Session {
            compositor,
            output,
            app,
            window,
        };
        assert!(session.colours().contains(&RED));
        session
    }

    fn settle(&mut self) {
        settle(&mut self.compositor);
    }

    fn colours(&mut self) -> BTreeSet<u32> {
        colours(&mut self.compositor, self.output)
    }

    /// Another output, with a window on it.
    fn add_output_with_a_window(&mut self) -> OutputId {
        let added = self.compositor.add_output(small_output());
        let added = added.expect("another output");
        self.compositor
            .pointer_move(Some(added), 300.0, 100.0)
            .expect("a move");
        let focus = Command::FocusOutput(added);
        let caller = yuna_ipc::Caller::on_seat(yuna_core::AGENT_SEAT);
        self.compositor.command(caller, focus).expect("focused");
        open(&mut self.app, &mut self.compositor);
        self.settle();
        assert!(colours(&mut self.compositor, added).contains(&RED));
        added
    }

    /// A locker told `locked`, its surface green on the first output.
    fn locked(&mut self) -> (Locker, usize) {
        let mut locker = Locker::connect(&mut self.compositor);
        let lock = locker.lock();
        self.show(&mut locker, lock, FIRST, GREEN);
        assert!(locker.is_told(lock));
        (locker, lock)
    }

    /// Shows a new surface of `locker`'s on the output named `output`, filled with `colour`.
    fn show(&mut self, locker: &mut Locker, lock: usize, output: &str, colour: u32) -> usize {
        let surface = locker.add_surface(lock, output);
        locker.roundtrip(&mut self.compositor);
        locker.show(surface, colour);
        locker.roundtrip(&mut self.compositor);
        self.settle();
        locker.roundtrip(&mut self.compositor);
        surface
    }

    fn capture(&mut self, target: CaptureTarget) -> Result<CaptureTicket, yuna_core::Error> {
        self.compositor.capture(target, CaptureSize::Physical, None)
    }

    fn whole(&self) -> CaptureTarget {
        CaptureTarget::Output {
            output: Some(self.output),
            region: None,
        }
    }

    /// The colours of an agent's capture of the output, asked now.
    fn captured(&mut self) -> BTreeSet<u32> {
        let ticket = self.capture(self.whole()).expect("a capture");
        self.answer(ticket).expect("an image")
    }

    /// The colours of the capture `ticket`, or why it failed.
    fn answer(&mut self, ticket: CaptureTicket) -> Result<BTreeSet<u32>, String> {
        self.settle();
        let captures = self.compositor.take_captures();
        let (_, image) = captures
            .into_iter()
            .find(|(taken, _)| *taken == ticket)
            .expect("the capture is answered");
        image.map(|image| colours_of_rgb(&image.image()))
    }

    /// The colours of a capture of `output`. The first fails if the GPU was lost since the last frame.
    fn shown_by_a_capture(&mut self, output: OutputId) -> BTreeSet<u32> {
        let target = CaptureTarget::Output {
            output: Some(output),
            region: None,
        };
        for _ in 0..2 {
            let ticket = self.capture(target).expect("a capture");
            if let Ok(shown) = self.answer(ticket) {
                return shown;
            }
        }
        let ticket = self.capture(target).expect("a capture");
        self.answer(ticket).expect("an image")
    }

    /// The events of the window's program since the last call, keymaps apart.
    fn app_events(&mut self) -> Vec<InputEvent> {
        self.app.roundtrip(&mut self.compositor);
        let events = self.app.take_events().into_iter();
        events
            .filter(|event| !matches!(event, InputEvent::Keymap))
            .collect()
    }
}

fn has_key(events: &[InputEvent], key: u32) -> bool {
    let is_it = |event: &InputEvent| matches!(event, InputEvent::Key { key: it, pressed: true, .. } if *it == key);
    events.iter().any(is_it)
}

fn has_press(events: &[InputEvent]) -> bool {
    let is_it = |event: &InputEvent| matches!(event, InputEvent::Button { pressed: true, .. });
    events.iter().any(is_it)
}

/// A whole lock: its surface is told its output's size, `locked` comes once the screen shows a frame
/// drawn since, the locker alone has the keyboard and the pointer, and the unlock gives everything
/// back.
#[test]
fn a_locker_alone_is_shown_and_has_the_input_until_it_unlocks() {
    let mut session = Session::new();
    let before = session.colours();
    let mut locker = Locker::connect(&mut session.compositor);
    let lock = locker.lock();
    let surface = locker.add_surface(lock, FIRST);
    locker.roundtrip(&mut session.compositor);
    assert!(session.compositor.is_locked());
    assert_eq!(locker.told_size(surface), Some(WHOLE));
    assert!(!locker.is_told(lock), "the screen still shows the session");
    assert_eq!(session.compositor.keyboard_window(), None);

    session.settle();
    locker.roundtrip(&mut session.compositor);
    assert!(locker.is_told(lock));
    assert_eq!(session.colours(), only(BLACK));

    locker.show(surface, GREEN);
    locker.roundtrip(&mut session.compositor);
    session.settle();
    locker.roundtrip(&mut session.compositor);
    assert_eq!(session.colours(), only(GREEN));
    assert_eq!(locker.surface(surface).called_back, 1);
    assert_eq!(locker.surface(surface).shown, [true]);

    let shown = locker.surface(surface).surface.clone();
    let compositor = &mut session.compositor;
    assert_eq!(compositor.window_at(session.output, (100.0, 100.0)), None);
    compositor
        .pointer_move(Some(session.output), 100.0, 100.0)
        .expect("a move");
    compositor
        .pointer_button(BUTTON_LEFT, true)
        .expect("a press");
    compositor
        .pointer_button(BUTTON_LEFT, false)
        .expect("a release");
    compositor.pointer_scroll(0.0, 2.0).expect("a scroll");
    compositor.tap_keys("a").expect("a key");
    locker.roundtrip(compositor);
    let events = locker.take_events();
    let entered = |event: &InputEvent| match event {
        InputEvent::KeyboardEnter { surface, .. } => *surface == shown,
        _ => false,
    };
    assert!(events.iter().any(entered), "{events:?}");
    let entered = |event: &InputEvent| match event {
        InputEvent::PointerEnter { surface, x, y, .. } => {
            *surface == shown && (*x, *y) == (100.0, 100.0)
        }
        _ => false,
    };
    assert!(events.iter().any(entered), "{events:?}");
    assert!(has_key(&events, KEY_A) && has_press(&events), "{events:?}");
    let window = session.app.client.window(0).surface.clone();
    let events = session.app_events();
    assert!(
        matches!(events.as_slice(), [InputEvent::KeyboardLeave { surface }] if *surface == window),
        "the window loses the keyboard, and is told nothing else: {events:?}"
    );

    locker.unlock(lock);
    locker.roundtrip(&mut session.compositor);
    assert!(!session.compositor.is_locked());
    session.settle();
    assert_eq!(session.colours(), before);
    assert_eq!(session.compositor.keyboard_window(), Some(session.window));
    session.compositor.tap_keys("a").expect("a key");
    click(&mut session.compositor, session.window, BUTTON_LEFT);
    let events = session.app_events();
    assert!(has_key(&events, KEY_A) && has_press(&events), "{events:?}");
    locker.roundtrip(&mut session.compositor);
    let events = locker.take_events();
    assert!(
        !has_key(&events, KEY_A) && !has_press(&events),
        "{events:?}"
    );
    session.settle();
    assert_rests(&mut session.compositor);
}

/// No output shows the session: those whose locker gives no surface are black, one added or resized
/// while the session is locked too; a window that draws or opens behind shows nowhere.
#[test]
fn no_output_shows_the_session_whatever_becomes_of_it() {
    let mut session = Session::new();
    let second = session.add_output_with_a_window();
    let (mut locker, lock) = session.locked();
    assert_eq!(session.colours(), only(GREEN));
    assert_eq!(colours(&mut session.compositor, second), only(BLACK));

    session.app.client.attach(0, 296, 328, RED);
    session.app.client.commit(0);
    open(&mut session.app, &mut session.compositor);
    session.settle();
    assert_eq!(session.colours(), only(GREEN));
    assert_eq!(colours(&mut session.compositor, second), only(BLACK));

    let third = session.compositor.add_output(small_output());
    let third = third.expect("a third output");
    session.settle();
    assert_eq!(colours(&mut session.compositor, third), only(BLACK));
    // The output, then its name.
    locker.roundtrip(&mut session.compositor);
    locker.roundtrip(&mut session.compositor);
    session.show(&mut locker, lock, "HEADLESS-3", BLUE);
    assert_eq!(colours(&mut session.compositor, third), only(BLUE));
    assert_eq!(session.colours(), only(GREEN));

    // Larger: the old image leaves black beside it, until the locker draws the new size.
    let larger = OutputMode::new(1280, 720, 60.0, 1.0).expect("a mode");
    session
        .compositor
        .configure_output(session.output, larger)
        .expect("resized");
    session.settle();
    assert_eq!(session.colours(), BTreeSet::from([GREEN, BLACK]));
    locker.roundtrip(&mut session.compositor);
    assert_eq!(locker.told_size(0), Some((1280, 720)));
    locker.show(0, GREEN);
    locker.roundtrip(&mut session.compositor);
    session.settle();
    assert_eq!(session.colours(), only(GREEN));

    session
        .compositor
        .remove_output(third)
        .expect("the third output goes");
    session.settle();
    locker.unlock(lock);
    locker.roundtrip(&mut session.compositor);
    session.settle();
    for output in [session.output, second] {
        let shown = colours(&mut session.compositor, output);
        assert!(
            shown.contains(&RED) && !shown.contains(&GREEN),
            "{shown:x?}"
        );
    }
}

/// `locked` waits for every output's screen, the slowest included, and for none that went.
#[test]
fn locked_is_told_once_every_output_shows_the_lock() {
    let slow = || OutputMode::new(640, 360, 24.0, 1.0).expect("a mode");
    for goes in [false, true] {
        let mut session = Session::new();
        let second = session.compositor.add_output(slow()).expect("an output");
        session.settle();
        let mut locker = Locker::connect(&mut session.compositor);
        let lock = locker.lock();
        locker.roundtrip(&mut session.compositor);
        assert!(!locker.is_told(lock));
        // A refresh and a half of the first output, less than one of the second.
        let by = Duration::from_millis(25);
        session.compositor.advance(by).expect("the clock moves");
        locker.roundtrip(&mut session.compositor);
        assert_eq!(session.colours(), only(BLACK));
        assert!(!locker.is_told(lock), "the second still shows the session");
        if goes {
            session
                .compositor
                .remove_output(second)
                .expect("the output goes");
        } else {
            session.settle();
        }
        locker.roundtrip(&mut session.compositor);
        assert!(locker.is_told(lock));
    }

    let mut compositor = agents_compositor();
    let mut locker = Locker::connect(&mut compositor);
    let lock = locker.lock();
    locker.roundtrip(&mut compositor);
    assert!(locker.is_told(lock), "without an output, nothing shows");
}

/// An agent's captures: those asked before the lock and not answered yet, those asked at once after
/// it, and those at rest give the locked image; a window's fail, saying why. The image of the lock is
/// not given either once it is over.
#[test]
fn no_capture_of_an_agent_shows_the_session() {
    let mut session = Session::new();
    let window = CaptureTarget::Window(session.window);
    let mut locker = Locker::connect(&mut session.compositor);
    session.app.client.attach(0, 296, 328, RED);
    session.app.client.commit(0);
    session.app.roundtrip(&mut session.compositor);
    let waiting = session.capture(session.whole()).expect("a capture");
    let of_window = session.capture(window).expect("a capture");
    let lock = locker.lock();
    locker.roundtrip(&mut session.compositor);
    let after = session.capture(session.whole()).expect("a capture");
    session.settle();
    let captures = session.compositor.take_captures();
    assert_eq!(captures.len(), 3);
    for (ticket, image) in captures {
        if ticket == of_window {
            assert_eq!(image.err().as_deref(), Some(LOCKED));
        } else {
            assert!([waiting, after].contains(&ticket));
            let image = image.expect("an image").image();
            assert_eq!(colours_of_rgb(&image), only(BLACK));
        }
    }
    assert_eq!(session.captured(), only(BLACK), "at rest");
    let refusal = session.capture(window).expect_err("refused");
    assert!(refusal.to_string().contains(LOCKED), "{refusal}");

    session.show(&mut locker, lock, FIRST, GREEN);
    assert_eq!(session.captured(), only(GREEN));
    locker.unlock(lock);
    locker.roundtrip(&mut session.compositor);
    let shown = session.captured();
    assert!(
        shown.contains(&RED) && !shown.contains(&GREEN),
        "{shown:x?}"
    );
    let ticket = session.capture(window).expect("a window's capture again");
    assert_eq!(session.answer(ticket), Ok(only(RED)));
}

/// A capture of a frame that the GPU still draws as the session locks takes the next one: that frame shows
/// the session.
#[test]
fn a_capture_of_a_frame_in_flight_as_the_session_locks_waits_for_the_next() {
    let mut session = Session::new();
    let mut locker = Locker::connect(&mut session.compositor);
    session.compositor.hold_frames(HeldFrames::InFlight);
    session.app.client.attach(0, 296, 328, BLUE);
    session.app.client.commit(0);
    session.app.roundtrip(&mut session.compositor);
    let before = session.capture(session.whole()).expect("a capture");
    run_armed_deadlines(&mut session.compositor);
    assert!(session.compositor.is_drawing());
    let during = session.capture(session.whole()).expect("a capture");
    let last = last_frame(&session.compositor, session.output);
    locker.lock();
    locker.roundtrip(&mut session.compositor);
    session.compositor.hold_frames(HeldFrames::Free);
    session.settle();
    // Nor is that frame given to the output's screen.
    let outcomes = outcomes_since(&session.compositor, session.output, last);
    assert_eq!(outcomes, [FrameOutcome::Failed, FrameOutcome::Drawn]);
    let captures = session.compositor.take_captures();
    assert_eq!(captures.len(), 2);
    for (ticket, image) in captures {
        assert!([before, during].contains(&ticket));
        let image = image.expect("an image").image();
        assert_eq!(colours_of_rgb(&image), only(BLACK));
    }
}

/// The programs' captures, by both protocols: those that wait for something new as the session locks,
/// those asked since, those of a region.
#[test]
fn no_capture_of_a_program_shows_the_session() {
    let mut session = Session::new();
    let mut ext = CaptureClient::connect(&mut session.compositor);
    let mut wlr = WlrCaptureClient::connect(&mut session.compositor);
    let stream = ext.start_session(FIRST);
    let seen = ext.capture(stream, Format::Xrgb8888, WHOLE.0, WHOLE.1);
    ext.roundtrip(&mut session.compositor);
    session.settle();
    ext.roundtrip(&mut session.compositor);
    assert!(ext.frame(seen).ready);
    let image = colours_of_bgrx(&ext.image(seen, WHOLE.0, WHOLE.1));
    assert!(image.contains(&RED));
    ext.destroy_frame(seen);
    let waiting = ext.capture(stream, Format::Xrgb8888, WHOLE.0, WHOLE.1);
    ext.roundtrip(&mut session.compositor);
    session.settle();
    ext.roundtrip(&mut session.compositor);
    assert!(!ext.frame(waiting).ready, "nothing is new yet");
    let mut locker = Locker::connect(&mut session.compositor);
    // What is new comes in the same round as the lock: its frame is asked, not drawn yet.
    let region = Some((20, 20, 30, 20));
    let before = [wlr.frame(FIRST, None), wlr.frame(FIRST, region)];
    wlr.roundtrip(&mut session.compositor);
    session.app.client.attach(0, 296, 328, RED);
    session.app.client.commit(0);
    session.app.client.send();
    wlr.copy(before[0], Format::Xrgb8888, WHOLE, true);
    wlr.copy(before[1], Format::Xrgb8888, (30, 20), false);
    wlr.client.send();
    locker.lock();
    locker.roundtrip(&mut session.compositor);
    let late = CaptureClient::connect(&mut session.compositor);
    let mut late = (late, 0);
    late.1 = late.0.start_session_with(FIRST, Options::PaintCursors);
    let now = late.0.capture(late.1, Format::Xrgb8888, WHOLE.0, WHOLE.1);
    late.0.roundtrip(&mut session.compositor);
    let after = wlr.frame_with_pointer(FIRST, None);
    wlr.copy(after, Format::Xrgb8888, WHOLE, false);
    wlr.roundtrip(&mut session.compositor);
    session.settle();
    ext.roundtrip(&mut session.compositor);
    late.0.roundtrip(&mut session.compositor);
    wlr.roundtrip(&mut session.compositor);
    for (client, frame) in [(&ext, waiting), (&late.0, now)] {
        assert!(client.frame(frame).ready, "{:?}", client.frame(frame));
        let image = client.image(frame, WHOLE.0, WHOLE.1);
        let colours = colours_of_bgrx(&image);
        assert_eq!(colours, only(BLACK), "{:?}", client.frame(frame));
    }
    for (frame, (width, height)) in [(before[0], WHOLE), (before[1], (30, 20)), (after, WHOLE)] {
        assert!(wlr.events(frame).ready(), "{:?}", wlr.events(frame));
        for (x, y) in (0..height).flat_map(|y| (0..width).step_by(7).map(move |x| (x, y))) {
            assert_eq!(wlr.pixel(frame, x, y)[..3], [0, 0, 0], "at {x}, {y}");
        }
    }
}

/// What held the pointer or the keyboard lets go as the session locks: the button pressed is let go
/// to nobody, a menu is dismissed, a drag is cancelled; and what a program behind asks since, with a
/// serial it was given before, gives it nothing.
#[test]
fn the_lock_takes_the_input_from_what_held_it() {
    let mut session = Session::new();
    let (output, x, y) = inside(&session.compositor, session.window);
    session
        .compositor
        .pointer_move(Some(output), x, y)
        .expect("a move");
    session
        .compositor
        .pointer_button(BUTTON_LEFT, true)
        .expect("a press");
    session.app.roundtrip(&mut session.compositor);
    session.app.client.bind_keyboard(&mut session.compositor);
    let serial = session.app.client.enter_serial();
    let menu = Placement::below_right((100, 80), (10, 10, 1, 1));
    let popup = session.app.client.create_popup(Parent::Window(0), menu);
    session.app.client.grab_popup(popup, serial);
    session.app.client.commit_popup(popup);
    session.app.roundtrip(&mut session.compositor);
    session.app.client.ack_popup(popup);
    session.app.client.attach_popup(popup, 100, 80, BLUE);
    session.app.client.commit_popup(popup);
    session.app.roundtrip(&mut session.compositor);
    session.settle();
    assert!(session.colours().contains(&BLUE), "the menu shows");
    session.app_events();

    let (mut locker, lock) = session.locked();
    assert_eq!(session.colours(), only(GREEN));
    locker.take_events();
    let compositor = &mut session.compositor;
    compositor
        .pointer_button(BUTTON_LEFT, false)
        .expect("a release");
    compositor
        .pointer_move(Some(output), x + 5.0, y)
        .expect("a move");
    locker.roundtrip(compositor);
    let events = locker.take_events();
    let is_button = |event: &InputEvent| matches!(event, InputEvent::Button { .. });
    assert!(!events.iter().any(is_button), "{events:?}");
    let events = session.app_events();
    assert!(session.app.client.popup(popup).done);
    let is_input = |event: &InputEvent| {
        matches!(
            event,
            InputEvent::Button { .. }
                | InputEvent::Motion { .. }
                | InputEvent::Key { .. }
                | InputEvent::PointerEnter { .. }
        )
    };
    assert!(!events.iter().any(is_input), "{events:?}");
    // The menu gives the keyboard back to its window, from which the lock takes it.
    let is_focus = |event: &&InputEvent| {
        matches!(
            event,
            InputEvent::KeyboardEnter { .. } | InputEvent::KeyboardLeave { .. }
        )
    };
    let last = events.iter().rfind(is_focus);
    assert!(
        matches!(last, Some(InputEvent::KeyboardLeave { .. })),
        "{events:?}"
    );

    let late = session.app.client.create_popup(Parent::Window(0), menu);
    session.app.client.grab_popup(late, serial);
    session.app.client.commit_popup(late);
    let origin = session.app.client.window(0).surface.clone();
    session.app.start_drag(&origin, serial);
    session.app.roundtrip(&mut session.compositor);
    session.settle();
    assert!(session.app.client.popup(late).done);
    let compositor = &mut session.compositor;
    compositor.pointer_move(Some(output), x, y).expect("a move");
    compositor.tap_keys("a").expect("a key");
    locker.roundtrip(compositor);
    let events = locker.take_events();
    assert!(has_key(&events, KEY_A), "{events:?}");
    let events = session.app_events();
    assert!(!events.iter().any(is_input), "{events:?}");
    assert_eq!(session.colours(), only(GREEN));
    locker.unlock(lock);
    locker.roundtrip(&mut session.compositor);
    session.settle();
    assert_eq!(session.compositor.keyboard_window(), Some(session.window));
}

/// A finger down as the session locks is taken from its program, which is told to forget it: neither
/// its motion nor its lift reaches one behind, nor a finger put down since, which is the locker's.
#[test]
fn the_lock_takes_the_fingers_down() {
    let mut session = Session::with_touch();
    session.app.take_touch("agent-2");
    let (output, x, y) = inside(&session.compositor, session.window);
    let at = |finger: u32, dx: f64| FingerPlace {
        finger,
        output: Some(output),
        x: x + dx,
        y,
    };
    session.app.roundtrip(&mut session.compositor);
    session
        .compositor
        .touch(TouchStep::Down(&[at(0, 0.0), at(1, 20.0)]))
        .expect("two fingers");
    let is_down = |event: &&InputEvent| matches!(event, InputEvent::TouchDown { .. });
    assert_eq!(session.app_events().iter().filter(is_down).count(), 2);

    let (mut locker, lock) = session.locked();
    let told = session.app_events();
    let of_touch = |event: &&InputEvent| {
        matches!(
            event,
            InputEvent::TouchDown { .. }
                | InputEvent::TouchMotion { .. }
                | InputEvent::TouchUp { .. }
                | InputEvent::TouchFrame
                | InputEvent::TouchCancel
        )
    };
    let touches: Vec<&InputEvent> = told.iter().filter(of_touch).collect();
    assert_eq!(touches, [&InputEvent::TouchCancel]);
    locker.input.take_touch("agent-2");
    locker.roundtrip(&mut session.compositor);
    locker.take_events();
    let compositor = &mut session.compositor;
    let moved = compositor.touch(TouchStep::Move(&[at(0, 5.0)]));
    moved.expect("it is down still");
    let lifted = compositor.touch(TouchStep::Up(&[0]));
    lifted.expect("it is down still");
    let touched = compositor.touch(TouchStep::Down(&[at(0, 0.0)]));
    touched.expect("another touch");
    locker.roundtrip(compositor);
    let events = locker.take_events();
    assert!(
        matches!(
            events[..],
            [
                InputEvent::TouchDown { finger: 0, .. },
                InputEvent::TouchFrame
            ]
        ),
        "{events:?}"
    );
    assert_eq!(session.app_events(), []);
    let windows = session.compositor.fingers().into_iter();
    assert!(windows.map(|finger| finger.window).all(|it| it.is_none()));

    // The one down since before the lock is still nobody's once it is open.
    locker.unlock(lock);
    locker.roundtrip(&mut session.compositor);
    session.settle();
    session.app_events();
    let compositor = &mut session.compositor;
    let moved = compositor.touch(TouchStep::Move(&[at(1, 30.0)]));
    moved.expect("it is down still");
    assert_eq!(session.app_events(), []);
}

/// A window whose button is held as the session locks has the pointer no more: neither its motion nor the
/// button's release.
#[test]
fn the_lock_takes_the_pointer_from_a_button_held() {
    let mut session = Session::new();
    let (output, x, y) = inside(&session.compositor, session.window);
    let compositor = &mut session.compositor;
    compositor.pointer_move(Some(output), x, y).expect("a move");
    compositor
        .pointer_button(BUTTON_LEFT, true)
        .expect("a press");
    assert!(has_press(&session.app_events()));
    let (mut locker, _) = session.locked();
    let left = |event: &InputEvent| matches!(event, InputEvent::PointerLeave { .. });
    let events = session.app_events();
    assert!(events.iter().any(left), "{events:?}");
    locker.take_events();
    let compositor = &mut session.compositor;
    compositor
        .pointer_move(Some(output), x + 5.0, y)
        .expect("a move");
    compositor
        .pointer_button(BUTTON_LEFT, false)
        .expect("a release");
    assert_eq!(session.app_events(), []);
    locker.roundtrip(&mut session.compositor);
    let events = locker.take_events();
    let is_button = |event: &InputEvent| matches!(event, InputEvent::Button { .. });
    assert!(!events.iter().any(is_button), "{events:?}");
}

/// A menu of a window behind does not take the keyboard from the lock surface, even one of the locker's
/// own program, which names a press that its lock surface was given.
#[test]
fn a_menu_behind_does_not_take_the_keyboard_from_the_lock() {
    let mut session = Session::new();
    let mut locker = Locker::connect(&mut session.compositor);
    open(&mut locker.input, &mut session.compositor);
    session.settle();
    let lock = locker.lock();
    session.show(&mut locker, lock, FIRST, GREEN);
    let output = session.output;
    let compositor = &mut session.compositor;
    compositor
        .pointer_move(Some(output), 30.0, 30.0)
        .expect("a move");
    compositor
        .pointer_button(BUTTON_LEFT, true)
        .expect("a press");
    locker.roundtrip(compositor);
    let events = locker.take_events();
    let pressed = events.iter().find_map(|event| match event {
        InputEvent::Button { serial, .. } => Some(*serial),
        _ => None,
    });
    let serial = pressed.expect("the lock surface is pressed");
    let menu = Placement::below_right((100, 80), (10, 10, 1, 1));
    let client = &mut locker.input.client;
    let popup = client.create_popup(Parent::Window(0), menu);
    client.grab_popup(popup, serial);
    client.commit_popup(popup);
    locker.roundtrip(&mut session.compositor);
    session.settle();
    locker.roundtrip(&mut session.compositor);
    assert!(locker.input.client.popup(popup).done);
    let events = locker.take_events();
    let left = |event: &InputEvent| matches!(event, InputEvent::KeyboardLeave { .. });
    assert!(!events.iter().any(left), "{events:?}");
}

/// A drag in the hand as the session locks is cancelled, its icon in no capture, and the button let go
/// drops nothing.
#[test]
fn the_lock_cancels_a_drag() {
    let mut session = Session::new();
    let mut source = SelectionClient::connect(&mut session.compositor);
    source.take_pointer(&mut session.compositor);
    crate::drags::open(&mut session.compositor, &mut source.client);
    let own = *windows_of(&session.compositor).last().expect("its window");
    let (output, x, y) = inside(&session.compositor, own);
    let compositor = &mut session.compositor;
    compositor.pointer_move(Some(output), x, y).expect("a move");
    compositor
        .pointer_button(BUTTON_LEFT, true)
        .expect("a press");
    source.roundtrip(compositor);
    let icon = source.client.bare_surface();
    let origin = source.client.window(0).surface.clone();
    let dragged = source.start_drag_with_icon(&origin, &icon, source.press_serial());
    let pixels = [BLUE; 32 * 32];
    source.client.attach_pixels_to(&icon, 32, 32, &pixels);
    icon.commit();
    source.roundtrip(compositor);
    session.settle();
    let whole = session.whole();
    let with_pointer = |session: &mut Session| {
        let size = CaptureSize::Physical;
        let ticket = session.compositor.capture_with_pointer(whole, size, None);
        let shown = session.answer(ticket.expect("a capture"));
        shown.expect("an image")
    };
    assert!(with_pointer(&mut session).contains(&BLUE), "its icon shows");

    let (_locker, _) = session.locked();
    source.roundtrip(&mut session.compositor);
    let told = &source.source(dragged).drag;
    assert!(told.contains(&SourceDragEvent::Cancelled), "{told:?}");
    assert_eq!(with_pointer(&mut session), only(GREEN));
    session
        .compositor
        .pointer_button(BUTTON_LEFT, false)
        .expect("a release");
    session.settle();
    source.roundtrip(&mut session.compositor);
    let told = &source.source(dragged).drag;
    assert!(!told.contains(&SourceDragEvent::DropPerformed), "{told:?}");
}

/// The cursor that a program behind draws is in no capture of the lock, before the pointer moves nor
/// after; the locker's own is.
#[test]
fn the_cursor_of_a_program_behind_shows_nowhere() {
    let draw_cursor = |input: &mut InputClient, colour| {
        let cursor = input.client.bare_surface();
        let serial = input.pointer_enter_serial();
        input.set_cursor_held_at(serial, Some(&cursor), (0, 0));
        let pixels = [colour; 16 * 16];
        input.client.attach_pixels_to(&cursor, 16, 16, &pixels);
        cursor.commit();
    };
    let with_pointer = |session: &mut Session| {
        let size = CaptureSize::Physical;
        let whole = session.whole();
        let ticket = session.compositor.capture_with_pointer(whole, size, None);
        let shown = session.answer(ticket.expect("a capture"));
        shown.expect("an image")
    };
    const YELLOW: u32 = 0xFF_FF_FF_00;
    let mut session = Session::new();
    let (output, x, y) = inside(&session.compositor, session.window);
    let compositor = &mut session.compositor;
    compositor.pointer_move(Some(output), x, y).expect("a move");
    session.app.roundtrip(compositor);
    draw_cursor(&mut session.app, BLUE);
    session.app.roundtrip(&mut session.compositor);
    session.settle();
    assert!(with_pointer(&mut session).contains(&BLUE));

    let mut locker = Locker::connect(&mut session.compositor);
    let lock = locker.lock();
    locker.roundtrip(&mut session.compositor);
    session.settle();
    assert_eq!(with_pointer(&mut session), only(BLACK));
    session.show(&mut locker, lock, FIRST, GREEN);
    assert_eq!(with_pointer(&mut session), only(GREEN));
    let compositor = &mut session.compositor;
    compositor
        .pointer_move(Some(output), x + 1.0, y)
        .expect("a move");
    locker.roundtrip(compositor);
    assert_eq!(with_pointer(&mut session), only(GREEN));
    draw_cursor(&mut locker.input, YELLOW);
    locker.roundtrip(&mut session.compositor);
    session.settle();
    let shown = with_pointer(&mut session);
    assert_eq!(shown, BTreeSet::from([GREEN, YELLOW]));
}

/// A text field loses the lock's keyboard with its window, and text goes to the locker; so does what
/// a program that drives the seat types and clicks.
#[test]
fn text_and_virtual_devices_reach_the_locker_alone() {
    let mut session = Session::new();
    session.app.enable_text_field(true);
    session.app.roundtrip(&mut session.compositor);
    assert!(session.compositor.text_field_enabled());
    session.app.state.received.clear();
    session.app.state.text_events.clear();
    let (mut locker, _) = session.locked();
    session.app.roundtrip(&mut session.compositor);
    let left = &session.app.state.text_events;
    assert!(matches!(left.as_slice(), [TextEvent::Leave(_)]), "{left:?}");
    assert!(!session.compositor.text_field_enabled());
    assert!(session.compositor.compose_text("に").is_err());
    session.compositor.type_text("secret é").expect("typed");
    locker.roundtrip(&mut session.compositor);
    assert_eq!(locker.input.state.received, "secret é");

    let mut driver = VirtualDriver::connect(&mut session.compositor);
    let pointer = driver.add_pointer(None);
    let keyboard = driver.add_keyboard("agent-2", "us");
    driver.roundtrip(&mut session.compositor);
    wait_for_keymaps(&mut session.compositor);
    locker.roundtrip(&mut session.compositor);
    locker.take_events();
    driver.move_to(pointer, (30, 30), WHOLE);
    driver.button(pointer, BUTTON_LEFT, true);
    driver.button(pointer, BUTTON_LEFT, false);
    driver.key(keyboard, KEY_A, true);
    driver.key(keyboard, KEY_A, false);
    driver.roundtrip(&mut session.compositor);
    locker.roundtrip(&mut session.compositor);
    let events = locker.take_events();
    assert!(has_key(&events, KEY_A) && has_press(&events), "{events:?}");
    let events = session.app_events();
    assert!(
        !has_key(&events, KEY_A) && !has_press(&events),
        "{events:?}"
    );
    assert_eq!(session.app.state.received, "");
}

/// A locker that dies, before it is told `locked` or after, leaves every output black and the input
/// nowhere. Another takes over, is told `locked` at once, and unlocks.
#[test]
fn a_dead_locker_leaves_the_session_locked_and_another_takes_over() {
    for is_told in [true, false] {
        let mut session = Session::new();
        let locker = if is_told {
            session.locked().0
        } else {
            let mut locker = Locker::connect(&mut session.compositor);
            let lock = locker.lock();
            locker.roundtrip(&mut session.compositor);
            assert!(!locker.is_told(lock));
            locker
        };
        session.app_events();
        drop(locker);
        session.settle();
        assert!(session.compositor.is_locked());
        assert_eq!(session.colours(), only(BLACK));
        assert_eq!(session.captured(), only(BLACK));
        assert_eq!(session.compositor.keyboard_window(), None);
        let (output, x, y) = inside_whatever(&session);
        let compositor = &mut session.compositor;
        compositor.pointer_move(Some(output), x, y).expect("a move");
        compositor
            .pointer_button(BUTTON_LEFT, true)
            .expect("a press");
        compositor
            .pointer_button(BUTTON_LEFT, false)
            .expect("a release");
        compositor.tap_keys("a").expect("a key");
        assert_eq!(session.app_events(), []);
        assert_rests(&mut session.compositor);

        let mut heir = Locker::connect(&mut session.compositor);
        let lock = heir.lock();
        heir.roundtrip(&mut session.compositor);
        assert!(heir.is_told(lock), "the outputs show the lock already");
        assert_eq!(session.colours(), only(BLACK));
        session.show(&mut heir, lock, FIRST, BLUE);
        assert_eq!(session.colours(), only(BLUE));
        heir.unlock(lock);
        heir.roundtrip(&mut session.compositor);
        session.settle();
        assert!(!session.compositor.is_locked());
        assert!(session.colours().contains(&RED));
    }
}

/// Where the session's window is, though it is hidden.
fn inside_whatever(session: &Session) -> (OutputId, f64, f64) {
    (session.output, 30.0, 30.0)
}

/// A second locker is told `finished` while the first lives, shows nothing, and unlocks nothing.
#[test]
fn a_second_locker_is_refused_while_the_first_lives() {
    let mut session = Session::new();
    let (mut first, lock) = session.locked();
    let mut second = Locker::connect(&mut session.compositor);
    let refused = second.lock();
    let surface = second.add_surface(refused, FIRST);
    second.roundtrip(&mut session.compositor);
    assert!(second.is_refused(refused));
    assert_eq!(second.told_size(surface), None);
    second.state.locks[refused].lock.destroy();
    let again = first.lock();
    first.roundtrip(&mut session.compositor);
    assert!(first.is_refused(again), "nor may the first twice");
    session.settle();
    assert_eq!(session.colours(), only(GREEN));

    let refused = second.lock();
    second.unlock(refused);
    let error = second.protocol_error(&mut session.compositor);
    assert_eq!(error, (LOCK.to_owned(), 1), "it was never told `locked`");
    assert!(session.compositor.is_locked());
    first.unlock(lock);
    first.roundtrip(&mut session.compositor);
    assert!(!session.compositor.is_locked());

    // Another session's lock starts anew.
    let mut third = Locker::connect(&mut session.compositor);
    let lock = third.lock();
    third.roundtrip(&mut session.compositor);
    assert!(!third.is_told(lock));
    session.settle();
    third.roundtrip(&mut session.compositor);
    assert!(third.is_told(lock));
    assert_eq!(session.colours(), only(BLACK));
}

/// Locked and at rest, nothing runs, with a window behind that asks a frame at each one it gets, once
/// the last is told; and a window behind is not told that it shows.
#[test]
fn a_locked_seat_at_rest_does_not_wake() {
    let mut session = Session::new();
    let (mut locker, lock) = session.locked();
    assert_rests(&mut session.compositor);

    let frames = session.app.client.window(0).frames.len();
    session.app.client.attach(0, 296, 328, RED);
    session.app.client.request_frame(0);
    session.app.client.request_feedback(0);
    session.app.client.commit(0);
    session.app.roundtrip(&mut session.compositor);
    let drawn = session.compositor.counters().frames_drawn;
    session.settle();
    session.app.roundtrip(&mut session.compositor);
    let window = session.app.client.window(0);
    assert_eq!(window.frames.len(), frames + 1, "as a hidden window's");
    let last = window.feedback.last();
    assert!(
        matches!(last, Some(crate::client::Feedback::Discarded)),
        "{last:?}"
    );
    assert_eq!(session.compositor.counters().frames_drawn, drawn);
    assert_rests(&mut session.compositor);

    // A frame of the locker's calls back nobody but the locker: the window waits for its second.
    session.app.client.request_frame(0);
    session.app.client.commit(0);
    session.settle();
    session.app.roundtrip(&mut session.compositor);
    session.settle();
    session.app.roundtrip(&mut session.compositor);
    let frames = session.app.client.window(0).frames.len();
    session.app.client.request_frame(0);
    session.app.client.commit(0);
    session.app.roundtrip(&mut session.compositor);
    locker.ask_frame(0);
    locker.show_again(0, BLUE);
    locker.roundtrip(&mut session.compositor);
    let by = Duration::from_millis(100);
    session.compositor.advance(by).expect("the clock moves");
    session.app.roundtrip(&mut session.compositor);
    locker.roundtrip(&mut session.compositor);
    assert_eq!(locker.surface(0).called_back, 2);
    assert_eq!(session.app.client.window(0).frames.len(), frames);
    session.settle();
    session.app.roundtrip(&mut session.compositor);
    assert_eq!(session.app.client.window(0).frames.len(), frames + 1);
    assert_rests(&mut session.compositor);

    locker.unlock(lock);
    locker.roundtrip(&mut session.compositor);
    session.settle();
    assert_rests(&mut session.compositor);
}

/// One mistake of a locker, from its lock already told `locked`.
type Mistake = fn(&mut Session, &mut Locker, usize);

/// Each error of the protocol ends its client alone, and leaves the session locked.
#[test]
fn a_protocol_error_ends_its_locker_alone_and_the_session_stays_locked() {
    let mistakes: [(&str, u32, Mistake); 10] = [
        (LOCK, 0, |_, locker, lock| {
            locker.state.locks[lock].lock.destroy();
        }),
        (LOCK, 2, |session, locker, lock| {
            let window = locker.input.client.open_window(&mut session.compositor);
            let surface = locker.input.client.window(window).surface.clone();
            let output = locker.input.client.output(FIRST);
            locker.add_surface_of(lock, surface, &output);
        }),
        (LOCK, 3, |_, locker, lock| {
            locker.add_surface(lock, FIRST);
            locker.add_surface(lock, FIRST);
        }),
        (LOCK, 4, |_, locker, lock| {
            let surface = locker.input.client.bare_surface();
            let pixels = [GREEN; 16];
            locker
                .input
                .client
                .attach_pixels_to(&surface, 4, 4, &pixels);
            let output = locker.input.client.output(FIRST);
            locker.add_surface_of(lock, surface, &output);
        }),
        (LOCK_SURFACE, 0, |_, locker, lock| {
            let index = locker.add_surface(lock, FIRST);
            locker.attach(index, (640, 360), GREEN);
            locker.surface(index).surface.commit();
        }),
        (LOCK_SURFACE, 1, |session, locker, lock| {
            let index = locker.add_surface(lock, FIRST);
            locker.roundtrip(&mut session.compositor);
            locker.ack(index);
            locker.surface(index).surface.commit();
        }),
        (LOCK_SURFACE, 1, |session, locker, lock| {
            let index = session.show(locker, lock, FIRST, GREEN);
            let surface = &locker.surface(index).surface;
            surface.attach(None, 0, 0);
            surface.commit();
        }),
        (LOCK_SURFACE, 2, |session, locker, lock| {
            let index = locker.add_surface(lock, FIRST);
            locker.roundtrip(&mut session.compositor);
            locker.ack(index);
            locker.attach(index, (639, 360), GREEN);
            locker.surface(index).surface.commit();
        }),
        (LOCK_SURFACE, 3, |session, locker, lock| {
            let index = locker.add_surface(lock, FIRST);
            locker.roundtrip(&mut session.compositor);
            let serial = locker.surface(index).configures[0].0;
            locker
                .surface(index)
                .role
                .ack_configure(serial.wrapping_add(1000));
        }),
        (LOCK_SURFACE, 3, |session, locker, lock| {
            let index = locker.add_surface(lock, FIRST);
            locker.roundtrip(&mut session.compositor);
            locker.ack(index);
            locker.ack(index);
        }),
    ];
    for (at, (interface, code, make)) in mistakes.into_iter().enumerate() {
        let mut session = Session::new();
        let mut locker = Locker::connect(&mut session.compositor);
        let lock = locker.lock();
        locker.roundtrip(&mut session.compositor);
        session.settle();
        locker.roundtrip(&mut session.compositor);
        assert!(locker.is_told(lock));
        make(&mut session, &mut locker, lock);
        let error = locker.protocol_error(&mut session.compositor);
        assert_eq!(error, (interface.to_owned(), code), "mistake {at}");
        drop(locker);
        session.settle();
        assert!(session.compositor.is_locked(), "mistake {at}");
        assert_eq!(session.colours(), only(BLACK), "mistake {at}");
        assert_eq!(session.captured(), only(BLACK), "mistake {at}");
        session.app.roundtrip(&mut session.compositor);
    }
}

/// A lock given up before `locked` unlocks what hid nothing yet; an unlock before `locked` is an
/// error, and leaves the session locked.
#[test]
fn a_lock_given_up_before_it_is_told_unlocks() {
    let mut session = Session::new();
    let before = session.colours();
    let mut locker = Locker::connect(&mut session.compositor);
    let lock = locker.lock();
    locker.roundtrip(&mut session.compositor);
    locker.state.locks[lock].lock.destroy();
    locker.roundtrip(&mut session.compositor);
    assert!(!session.compositor.is_locked());
    session.settle();
    assert_eq!(session.colours(), before);
    assert_eq!(session.compositor.keyboard_window(), Some(session.window));

    let lock = locker.lock();
    locker.unlock(lock);
    let error = locker.protocol_error(&mut session.compositor);
    assert_eq!(error, (LOCK.to_owned(), 1));
    session.settle();
    assert!(session.compositor.is_locked());
    assert_eq!(session.colours(), only(BLACK));
}

/// The GPU lost as the session locks, or once it is locked: the images drawn by the one opened again
/// are locked, and `locked` still comes.
#[test]
fn a_gpu_lost_while_locked_shows_nothing_of_the_session() {
    let mut session = Session::new();
    let mut locker = Locker::connect(&mut session.compositor);
    let lock = locker.lock();
    locker.roundtrip(&mut session.compositor);
    session.compositor.lose_gpu();
    session.settle();
    locker.roundtrip(&mut session.compositor);
    assert!(locker.is_told(lock));
    assert_eq!(session.colours(), only(BLACK));
    session.show(&mut locker, lock, FIRST, GREEN);

    session.compositor.lose_gpu();
    session.app.client.attach(0, 296, 328, RED);
    session.app.client.commit(0);
    session.app.roundtrip(&mut session.compositor);
    locker.show_again(0, GREEN);
    locker.roundtrip(&mut session.compositor);
    session.settle();
    assert_eq!(session.colours(), only(GREEN));
    let added = session.compositor.add_output(small_output());
    let added = added.expect("an output");
    session.settle();
    assert_eq!(colours(&mut session.compositor, added), only(BLACK));

    locker.unlock(lock);
    locker.roundtrip(&mut session.compositor);
    session.settle();
    assert!(session.colours().contains(&RED));
}

/// A lock surface whose output goes is called back a second after it asks, not never: a locker may wait
/// for that before it hears that the output went. Nothing wakes Yuna once it asks no more.
#[test]
fn a_lock_surface_without_an_output_is_still_called_back() {
    let mut session = Session::new();
    let second = session.compositor.add_output(small_output());
    let second = second.expect("another output");
    session.settle();
    let mut locker = Locker::connect(&mut session.compositor);
    let lock = locker.lock();
    session.show(&mut locker, lock, FIRST, GREEN);
    let name = format!("HEADLESS-{}", second.0);
    session.show(&mut locker, lock, &name, BLUE);
    // Asked while the output still draws the frame before, so that it goes without an answer.
    session.compositor.hold_frames(HeldFrames::InFlight);
    locker.show_again(1, GREEN);
    locker.roundtrip(&mut session.compositor);
    run_armed_deadlines(&mut session.compositor);
    assert!(session.compositor.is_drawing());
    let before = locker.surface(1).called_back;
    let told = locker.surface(1).shown.len();
    locker.ask_frame(1);
    locker.surface(1).surface.commit();
    locker.roundtrip(&mut session.compositor);
    session
        .compositor
        .remove_output(second)
        .expect("it is removed");
    session.compositor.hold_frames(HeldFrames::Free);
    locker.roundtrip(&mut session.compositor);
    assert_eq!(locker.surface(1).called_back, before);
    session.settle();
    locker.roundtrip(&mut session.compositor);
    assert_eq!(locker.surface(1).called_back, before + 1);
    assert_eq!(locker.surface(1).shown[told..], [false]);

    locker.ask_frame(1);
    locker.surface(1).surface.commit();
    locker.roundtrip(&mut session.compositor);
    session
        .compositor
        .advance(Duration::from_millis(990))
        .expect("the clock moves");
    locker.roundtrip(&mut session.compositor);
    assert_eq!(locker.surface(1).called_back, before + 1, "once a second");
    session.settle();
    locker.roundtrip(&mut session.compositor);
    assert_eq!(locker.surface(1).called_back, before + 2);
    assert_eq!(locker.surface(1).shown[told..], [false, false]);

    // One that goes as it waits leaves nothing to do.
    locker.ask_frame(1);
    locker.surface(1).surface.commit();
    locker.roundtrip(&mut session.compositor);
    locker.surface(1).role.destroy();
    locker.surface(1).surface.destroy();
    locker.roundtrip(&mut session.compositor);
    session.settle();
    assert_rests(&mut session.compositor);
}

/// An output given another scale tells its lock surface, though it has drawn nothing yet: its client
/// then draws once, at the right one.
#[test]
fn a_lock_surface_that_did_not_draw_yet_is_told_a_new_scale() {
    let mut session = Session::new();
    let mut locker = Locker::connect(&mut session.compositor);
    let lock = locker.lock();
    let index = locker.add_surface(lock, FIRST);
    locker.roundtrip(&mut session.compositor);
    let mode = OutputMode::new(WHOLE.0, WHOLE.1, 60.0, 2.0).expect("a mode");
    let configured = session.compositor.configure_output(session.output, mode);
    configured.expect("another scale");
    locker.roundtrip(&mut session.compositor);
    assert_eq!(locker.surface(index).scales.last(), Some(&240));
    let half = (WHOLE.0 / 2, WHOLE.1 / 2);
    assert_eq!(locker.told_size(index), Some(half));
}

/// A surface may be drawn at its output's own pixels: by its viewport at 1.5, its size told in logical
/// units.
#[test]
fn a_lock_surface_is_sharp_at_a_fractional_scale() {
    let mut compositor = manual_compositor();
    let mut app = Client::connect(&mut compositor);
    crate::open_and_commit(&mut compositor, &mut app, RED);
    settle(&mut compositor);
    let mut locker = Locker::connect_to(&mut compositor, "seat0");
    let asked = locker.lock();
    let index = locker.add_surface(asked, FIRST);
    locker.roundtrip(&mut compositor);
    assert_eq!(locker.told_size(index), Some((2560, 1440)));
    locker.ack(index);
    let surface = locker.surface(index).surface.clone();
    let viewport = locker.input.client.viewport_of(&surface);
    viewport.set_destination(2560, 1440);
    let (width, height) = (3840, 2160);
    let checks: Vec<u32> = (0..width * height)
        .map(|at| [GREEN, BLUE][((at % width + at / width) % 2) as usize])
        .collect();
    locker
        .input
        .client
        .attach_pixels_to(&surface, width, height, &checks);
    surface.commit();
    locker.roundtrip(&mut compositor);
    settle(&mut compositor);
    // Drawn pixel for pixel, or the colours of its neighbours would mix.
    assert_eq!(
        colours(&mut compositor, crate::OUTPUT),
        BTreeSet::from([GREEN, BLUE])
    );
}

/// An agent's capture of a window of a locked seat says why it fails, and so does one that waits as the
/// seat locks. `accessibility` is `yuna-mcp`'s to test, which needs a program on the seat's bus.
#[test]
fn an_agent_is_told_that_its_seat_is_locked() {
    let mut mcp = Mcp::new(ClockMode::Manual);
    let seat = mcp.seat();
    let mut app = InputClient::connect(mcp.server.compositor(), "agent-2");
    open(&mut app, mcp.server.compositor());
    settle(mcp.server.compositor());
    let window = windows_of(mcp.server.compositor())[0].0;
    let mut locker = Locker::connect(mcp.server.compositor());
    app.client.attach(0, 400, 300, RED);
    app.client.commit(0);
    app.roundtrip(mcp.server.compositor());
    let waiting = 1000;
    mcp.send(&capture_request(
        waiting,
        json!({"seat": seat, "window": window}),
    ));
    assert!(mcp.replies().is_empty(), "its frame is still to come");
    locker.lock();
    locker.roundtrip(mcp.server.compositor());
    let failed = mcp.reply_to(waiting);
    assert!(failed.to_string().contains(LOCKED), "{failed}");
    let refused = mcp.call("capture", json!({"seat": seat, "window": window}));
    assert_eq!(refused["isError"], json!(true), "{refused}");
    assert!(refused.to_string().contains(LOCKED), "{refused}");
}

/// The X11 windows and menus of a seat are behind its lock as the others are.
#[test]
fn an_x11_program_is_behind_the_lock() {
    let mut seat = X11Seat::new("locked", &[at_1()], ClockMode::Real, off());
    let output = seat.outputs[0];
    let client = seat.client();
    let (client, window, described, _) =
        open_drawn(&mut seat.compositor, client, &WindowSpec::named("behind"));
    let spec = WindowSpec::menu("menu", 200, 200, 200, 100);
    let (client, ()) = step(&mut seat.compositor, client, move |client| {
        let menu = client.open(&spec)?;
        client.draw(menu, &Image::menu(200, 100))
    });
    wait(&mut seat.compositor, "the menu is drawn", |compositor| {
        (!compositor.drawn_x11_menus(output).is_empty()).then_some(())
    });

    // One over no window, as a tray's.
    let alone = seat.client();
    let spec = WindowSpec::menu("alone", 900, 200, 200, 100);
    let (_alone, ()) = step(&mut seat.compositor, alone, move |client| {
        let menu = client.open(&spec)?;
        client.draw(menu, &Image::menu(200, 100))
    });
    wait(&mut seat.compositor, "both menus are drawn", |compositor| {
        (compositor.drawn_x11_menus(output).len() == 2).then_some(())
    });

    let mut locker = Locker::connect(&mut seat.compositor);
    let lock = locker.lock();
    let surface = locker.add_surface(lock, FIRST);
    locker.roundtrip(&mut seat.compositor);
    locker.show(surface, GREEN);
    locker.roundtrip(&mut seat.compositor);
    wait(&mut seat.compositor, "the locker shows", |compositor| {
        (colours(compositor, output) == only(GREEN)).then_some(())
    });
    assert!(seat.compositor.drawn_x11_menus(output).is_empty());
    let (client, _) = step(&mut seat.compositor, client, |client| client.take_events());
    click_at(&mut seat, output, 100.0, 100.0);
    seat.compositor.tap_keys("a").expect("a key");
    for _ in 0..50 {
        pump(&mut seat.compositor);
    }
    locker.roundtrip(&mut seat.compositor);
    let events = locker.take_events();
    assert!(has_key(&events, KEY_A) && has_press(&events), "{events:?}");
    let (client, events) = step(&mut seat.compositor, client, |client| client.take_events());
    let is_input = |event: &x11rb::protocol::Event| {
        use x11rb::protocol::Event;
        matches!(
            event,
            Event::ButtonPress(_) | Event::KeyPress(_) | Event::MotionNotify(_)
        )
    };
    assert!(!events.iter().any(is_input), "{events:?}");
    assert_eq!(colours(&mut seat.compositor, output), only(GREEN));

    locker.unlock(lock);
    locker.roundtrip(&mut seat.compositor);
    wait(&mut seat.compositor, "the window is back", |compositor| {
        (compositor.keyboard_window() == Some(described.id)).then_some(())
    });
    click_at(&mut seat, output, 500.0, 500.0);
    button_press_at(&mut seat.compositor, client, window);
}

/// What a random story does next.
#[derive(Debug, Clone, Copy)]
enum Step {
    /// Locker `who` asks a lock.
    Lock {
        who: usize,
    },
    /// It makes a surface of its last lock for output `output`.
    AddSurface {
        who: usize,
        output: usize,
    },
    /// It draws its last surface at the size told, or at another.
    Show {
        who: usize,
        right: bool,
    },
    DestroySurface {
        who: usize,
    },
    /// It unlocks, though it may not.
    Unlock {
        who: usize,
    },
    /// It destroys its last lock.
    Destroy {
        who: usize,
    },
    /// It goes, and another comes.
    Die {
        who: usize,
    },
    /// The window draws, or another opens.
    Draw,
    Open,
    AddOutput,
    RemoveOutput {
        output: usize,
    },
    Resize {
        output: usize,
        larger: bool,
    },
    /// The pointer clicks there, and a key is typed.
    Input {
        x: u32,
        y: u32,
    },
    LoseGpu,
    /// Time passes: a refresh, or what is needed for all to rest.
    Wait {
        long: bool,
    },
}

fn random_step() -> impl Strategy<Value = Step> {
    let who = || 0..2_usize;
    let output = || 0..3_usize;
    prop_oneof![
        4 => who().prop_map(|who| Step::Lock { who }),
        4 => (who(), output()).prop_map(|(who, output)| Step::AddSurface { who, output }),
        6 => (who(), prop::bool::weighted(0.9)).prop_map(|(who, right)| Step::Show { who, right }),
        1 => who().prop_map(|who| Step::DestroySurface { who }),
        2 => who().prop_map(|who| Step::Unlock { who }),
        1 => who().prop_map(|who| Step::Destroy { who }),
        1 => who().prop_map(|who| Step::Die { who }),
        2 => Just(Step::Draw),
        1 => Just(Step::Open),
        1 => Just(Step::AddOutput),
        1 => output().prop_map(|output| Step::RemoveOutput { output }),
        1 => (output(), any::<bool>())
            .prop_map(|(output, larger)| Step::Resize { output, larger }),
        3 => (0..640_u32, 0..360_u32).prop_map(|(x, y)| Step::Input { x, y }),
        1 => Just(Step::LoseGpu),
        4 => any::<bool>().prop_map(|long| Step::Wait { long }),
    ]
}

/// The lockers of a random story, each connected again once it is ended.
struct Lockers([Option<Locker>; 2]);

impl Lockers {
    fn get(&mut self, compositor: &mut Compositor, who: usize) -> &mut Locker {
        self.0[who].get_or_insert_with(|| Locker::connect(compositor))
    }

    /// Lets each say what it has to, and drops those that an error ended.
    fn roundtrip(&mut self, compositor: &mut Compositor) {
        for slot in &mut self.0 {
            let ended = |locker: &mut Locker| locker.try_roundtrip(compositor).is_err();
            slot.take_if(ended);
        }
    }
}

/// Whether every colour of an image is one of the lockers' or black.
fn is_locked_image(shown: &BTreeSet<u32>) -> bool {
    shown.iter().all(|it| [GREEN, BLUE, BLACK].contains(it))
}

fn run_story(steps: &[Step]) {
    let mut session = Session::new();
    let mut lockers = Lockers([None, None]);
    for &step in steps {
        let outputs = session.compositor.outputs();
        let compositor = &mut session.compositor;
        match step {
            Step::Lock { who } => {
                lockers.get(compositor, who).lock();
            }
            Step::AddSurface { who, output } => {
                let locker = lockers.get(compositor, who);
                let output = outputs[output % outputs.len()];
                if let Some(lock) = locker.state.locks.len().checked_sub(1) {
                    // The outputs, then their names.
                    let _ = locker.try_roundtrip(compositor);
                    let is_up = locker.try_roundtrip(compositor).is_ok();
                    let name = format!("HEADLESS-{}", output.0);
                    let is_known = locker.input.client.output_named(&name).is_some();
                    if is_up && is_known && locker.is_live(lock) {
                        locker.add_surface(lock, &name);
                    }
                }
            }
            Step::Show { who, right } => {
                let locker = lockers.get(compositor, who);
                let last = locker.state.surfaces.len().checked_sub(1);
                if let Some(index) = last.filter(|&it| locker.told_size(it).is_some()) {
                    let colour = [GREEN, BLUE][who];
                    if right {
                        locker.show_again(index, colour);
                    } else {
                        locker.attach(index, (10, 10), colour);
                        locker.surface(index).surface.commit();
                    }
                }
            }
            Step::DestroySurface { who } => {
                let locker = lockers.get(compositor, who);
                if let Some(surface) = locker.state.surfaces.pop() {
                    surface.role.destroy();
                    surface.surface.destroy();
                }
            }
            Step::Unlock { who } | Step::Destroy { who } => {
                let locker = lockers.get(compositor, who);
                if let Some(lock) = locker.state.locks.len().checked_sub(1)
                    && locker.is_live(lock)
                {
                    if matches!(step, Step::Unlock { .. }) {
                        locker.unlock(lock);
                    } else {
                        locker.state.locks[lock].lock.destroy();
                    }
                }
            }
            Step::Die { who } => lockers.0[who] = None,
            Step::Draw => {
                session.app.client.attach(0, 296, 328, RED);
                session.app.client.commit(0);
            }
            Step::Open => {
                if windows_of(compositor).len() < 4 {
                    open(&mut session.app, compositor);
                }
            }
            Step::AddOutput => {
                if outputs.len() < 3 {
                    // Refused while a loss of the GPU is not found yet.
                    let _ = compositor.add_output(small_output());
                }
            }
            Step::RemoveOutput { output } => {
                if outputs.len() > 1 {
                    let output = outputs[output % outputs.len()];
                    compositor.remove_output(output).expect("removed");
                }
            }
            Step::Resize { output, larger } => {
                let output = outputs[output % outputs.len()];
                let (width, height) = if larger { (800, 600) } else { WHOLE };
                let mode = OutputMode::new(width, height, 60.0, 1.0).expect("a mode");
                let _ = compositor.configure_output(output, mode);
            }
            Step::Input { x, y } => {
                let output = outputs[0];
                let (x, y) = (f64::from(x), f64::from(y));
                compositor.pointer_move(Some(output), x, y).expect("a move");
                compositor
                    .pointer_button(BUTTON_LEFT, true)
                    .expect("a press");
                compositor
                    .pointer_button(BUTTON_LEFT, false)
                    .expect("a release");
                compositor.tap_keys("a").expect("a key");
            }
            Step::LoseGpu => compositor.lose_gpu(),
            Step::Wait { long: true } => settle(compositor),
            Step::Wait { long: false } => compositor
                .advance(Duration::from_millis(17))
                .expect("the clock moves"),
        }
        // What was typed before a lock came is the window's: only what it gets under one counts.
        let was_locked = session.compositor.is_locked();
        lockers.roundtrip(&mut session.compositor);
        let events = session.app_events();
        if was_locked && session.compositor.is_locked() && matches!(step, Step::Input { .. }) {
            assert!(
                !has_key(&events, KEY_A) && !has_press(&events),
                "{events:?}"
            );
        }
        // Told yet or not, and though its locker died.
        if session.compositor.is_locked() {
            for output in session.compositor.outputs() {
                let shown = session.shown_by_a_capture(output);
                assert!(is_locked_image(&shown), "{shown:x?}");
            }
        }
    }
    settle(&mut session.compositor);
    for output in session.compositor.outputs() {
        let shown = session.shown_by_a_capture(output);
        if session.compositor.is_locked() {
            assert!(is_locked_image(&shown), "{shown:x?}");
        } else {
            assert!(
                !shown.contains(&GREEN) && !shown.contains(&BLUE),
                "{shown:x?}"
            );
        }
    }
    // Whatever came, a locker may still lock, or take over, and unlock.
    lockers.0 = [None, None];
    settle(&mut session.compositor);
    let mut last = Locker::connect(&mut session.compositor);
    let lock = last.lock();
    last.roundtrip(&mut session.compositor);
    settle(&mut session.compositor);
    last.roundtrip(&mut session.compositor);
    assert!(last.is_told(lock));
    last.unlock(lock);
    last.roundtrip(&mut session.compositor);
    settle(&mut session.compositor);
    assert!(!session.compositor.is_locked());
    assert_rests(&mut session.compositor);
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 32,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Whatever two lockers ask, in whatever order, valid or not, no output of a locked session
    /// shows it, no input reaches it, and it can always be unlocked.
    #[test]
    fn random_lockers_never_show_the_session(
        steps in prop::collection::vec(random_step(), 1..40),
    ) {
        run_story(&steps);
    }
}
