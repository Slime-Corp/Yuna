//! What a program is told of the pointer, the keyboard, their grabs, the drags and the virtual
//! devices, event for event, where no other test holds it. Written on Smithay's seat, before
//! Yuna's own replaced it
//! ([ADR-0223](../../../../docs/adr/0223-the-seats-rules-a-pure-crate-and-one-input-chain.md)):
//! what it changed for a program is on `docs/rules/seat.md`. A story that names a milestone holds
//! what `docs/debt.md` says is wrong today, and changes at that milestone, on purpose.
//!
//! One seat of an agent, `agent-2`, with one output of 1920 × 1080 at scale 1. A client's events are read as lines ([`told`]), so that a
//! story shows the whole conversation, its order and its frames included.

use std::io::ErrorKind::WouldBlock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use wayland_client::backend::{ReadEventsGuard, WaylandError};
use wayland_client::protocol::wl_surface::WlSurface;
use yuna_core::{
    AGENT_SEAT, BUTTON_LEFT, BUTTON_RIGHT, Compositor, KeyboardLayout, OutputMode,
    PointerDescription,
};
use yuna_ipc::Event;
use yuna_types::{OutputId, PixelRect, SeatId, WindowId};

use crate::client::{Parent, Placement};
use crate::drags::AgentDrag;
use crate::input_client::{DragSource, InputClient, InputEvent, Shape};
use crate::seats::{inside, open, settle, windows_of};
use crate::selection_client::{DragEvent, SelectionClient};
use crate::virtual_input_client::VirtualDriver;
use crate::{RED, agents_compositor};

pub(crate) const SEAT: &str = "agent-2";
pub(crate) const EXTENT: (u32, u32) = (1920, 1080);
/// A place of the output that no window covers.
pub(crate) const NOWHERE: (f64, f64) = (1900.0, 1070.0);
/// What a program told nothing was told.
pub(crate) const NOTHING: [&str; 0] = [];
/// XKB's mask of Caps Lock.
const CAPS_LOCK: u32 = 2;
const GREEN: u32 = 0xFF_00_FF_00;

/// Linux's codes of the keys pressed.
const KEY_ESC: u32 = 1;
pub(crate) const KEY_Q: u32 = 16;
const KEY_LEFT_CTRL: u32 = 29;
pub(crate) const KEY_A: u32 = 30;

/// A Yuna with an agent's seat and its output.
pub(crate) struct Scene {
    pub(crate) compositor: Compositor,
    pub(crate) seat: SeatId,
    pub(crate) output: OutputId,
}

impl Scene {
    pub(crate) fn new() -> Scene {
        let mut compositor = agents_compositor();
        let seat = AGENT_SEAT;
        let mode = OutputMode::new(1920, 1080, 60.0, 1.0).expect("a mode");
        let output = compositor.add_output(mode).expect("an output");
        Scene {
            compositor,
            seat,
            output,
        }
    }

    /// A program with a drawn window, which takes the keyboard; what it was told is read.
    pub(crate) fn program(&mut self) -> (InputClient, WindowId) {
        let mut program = InputClient::connect(&mut self.compositor, SEAT);
        let window = self.window(&mut program);
        (program, window)
    }

    /// Opens a drawn window of `program`, which takes the keyboard, and reads what it was told.
    pub(crate) fn window(&mut self, program: &mut InputClient) -> WindowId {
        open(program, &mut self.compositor);
        settle(&mut self.compositor);
        self.lines(program);
        *windows_of(&self.compositor).last().expect("the window")
    }

    pub(crate) fn driver(&mut self) -> VirtualDriver {
        VirtualDriver::connect(&mut self.compositor)
    }

    /// The place `(dx, dy)` past the point 10 units inside `window`'s corner, on the output.
    pub(crate) fn place(&self, window: WindowId, (dx, dy): (f64, f64)) -> (f64, f64) {
        let (_, x, y) = inside(&self.compositor, window);
        (x + dx, y + dy)
    }

    pub(crate) fn move_to(&mut self, (x, y): (f64, f64)) -> PointerDescription {
        self.compositor
            .pointer_move(Some(self.output), x, y)
            .expect("a move");
        self.compositor.pointer()
    }

    pub(crate) fn button(&mut self, button: u32, pressed: bool) -> PointerDescription {
        self.compositor
            .pointer_button(button, pressed)
            .expect("a button");
        self.compositor.pointer()
    }

    pub(crate) fn key(&mut self, code: u32, pressed: bool) {
        self.compositor.key_code(code, pressed).expect("a key");
    }

    /// What `program` was told since it was last read, once Yuna read its requests.
    pub(crate) fn lines(&mut self, program: &mut InputClient) -> Vec<String> {
        program.roundtrip(&mut self.compositor);
        told(program)
    }

    /// Reads what every program was told, and forgets it.
    pub(crate) fn forget(&mut self, programs: &mut [&mut InputClient]) {
        for program in programs {
            self.lines(program);
        }
    }
}

/// What `surface` is to `program`: `window 0`, `popup 0`, `part 0` for a subsurface.
fn name(program: &InputClient, surface: &WlSurface) -> String {
    let state = &program.client.state;
    let windows = state.windows.iter().map(|window| &window.surface);
    let parts = state.subsurfaces.iter().map(|part| &part.surface);
    if let Some(index) = windows.into_iter().position(|own| own == surface) {
        format!("window {index}")
    } else if let Some(index) = parts.into_iter().position(|own| own == surface) {
        format!("part {index}")
    } else if let Some(index) =
        (0..program.client.popup_count()).position(|i| program.client.popup(i).surface == *surface)
    {
        format!("popup {index}")
    } else {
        "a surface gone".to_owned()
    }
}

/// The events `program` read since the last call, a line each.
pub(crate) fn told(program: &mut InputClient) -> Vec<String> {
    let events = program.take_events();
    let of = |surface: &WlSurface| name(program, surface);
    let side = |horizontal: bool| if horizontal { "across" } else { "down" };
    let way = |pressed: bool| if pressed { "press" } else { "release" };
    events
        .iter()
        .map(|event| match event {
            InputEvent::PointerEnter { surface, x, y, .. } => {
                format!("enter {} at {x},{y}", of(surface))
            }
            InputEvent::PointerLeave { surface } => format!("leave {}", of(surface)),
            InputEvent::Motion { x, y } => format!("motion {x},{y}"),
            InputEvent::Button {
                button, pressed, ..
            } => match *button {
                BUTTON_LEFT => format!("{} left", way(*pressed)),
                BUTTON_RIGHT => format!("{} right", way(*pressed)),
                other => format!("{} button {other:#x}", way(*pressed)),
            },
            InputEvent::Axis { horizontal, value } => {
                format!("scroll {} {value}", side(*horizontal))
            }
            InputEvent::Value120 { horizontal, steps } => {
                format!("wheel {} {steps}/120", side(*horizontal))
            }
            InputEvent::Discrete { horizontal, steps } => {
                format!("wheel {} {steps}", side(*horizontal))
            }
            InputEvent::AxisSource(source) => format!("from a {source:?}").to_lowercase(),
            InputEvent::AxisStop { horizontal } => format!("stop {}", side(*horizontal)),
            InputEvent::AxisDirection {
                horizontal,
                identical,
            } => format!(
                "{} {}",
                if *identical { "with" } else { "against" },
                side(*horizontal)
            ),
            InputEvent::Frame => "frame".to_owned(),
            InputEvent::KeyboardEnter { surface, keys, .. } => {
                // The protocol gives them no order.
                let mut keys = keys.clone();
                keys.sort_unstable();
                format!("keyboard on {} holding {keys:?}", of(surface))
            }
            InputEvent::KeyboardLeave { surface } => format!("keyboard off {}", of(surface)),
            InputEvent::Key { key, pressed, .. } => format!("{} key {key}", way(*pressed)),
            InputEvent::Modifiers { depressed } => format!("modifiers {depressed}"),
            InputEvent::Keymap => "keymap".to_owned(),
            InputEvent::DragEnter { surface, .. } => format!("drag over {}", of(surface)),
            InputEvent::DragMotion { .. } => "drag motion".to_owned(),
            InputEvent::DragLeave => "drag off".to_owned(),
            InputEvent::Drop => "drop".to_owned(),
            InputEvent::TouchDown {
                surface,
                finger,
                x,
                y,
                ..
            } => format!("finger {finger} on {} at {x},{y}", of(surface)),
            InputEvent::TouchMotion { finger, x, y } => format!("finger {finger} at {x},{y}"),
            InputEvent::TouchUp { finger } => format!("finger {finger} lifted"),
            InputEvent::TouchFrame => "touch frame".to_owned(),
            InputEvent::TouchCancel => "touch cancelled".to_owned(),
        })
        .collect()
}

/// The serial of the last press of a button `program` read, and forgets its events.
pub(crate) fn press_serial(program: &mut InputClient) -> u32 {
    program
        .take_events()
        .iter()
        .rev()
        .find_map(|event| match event {
            InputEvent::Button {
                pressed: true,
                serial,
                ..
            } => Some(*serial),
            _ => None,
        })
        .expect("a press")
}

/// A menu of 100 × 80 whose corner is `at` in window 0 of `program`, drawn; with `serial`, it
/// takes a grab.
pub(crate) fn menu(
    scene: &mut Scene,
    program: &mut InputClient,
    at: (i32, i32),
    serial: Option<u32>,
) -> usize {
    let placement = Placement::below_right((100, 80), (at.0 - 1, at.1 - 1, 1, 1));
    let popup = program.client.create_popup(Parent::Window(0), placement);
    if let Some(serial) = serial {
        let seat = program.wl_seat(SEAT);
        program.client.grab_popup_on(popup, &seat, serial);
    }
    program.client.commit_popup(popup);
    program.roundtrip(&mut scene.compositor);
    program.client.ack_popup(popup);
    program.client.attach_popup(popup, 100, 80, RED);
    program.client.commit_popup(popup);
    program.roundtrip(&mut scene.compositor);
    popup
}

// The pointer.

/// Over a window, onto a subsurface of it, back and off: each surface left and entered with the
/// place in it, each in a frame of its own.
#[test]
fn each_surface_crossed_is_left_then_entered() {
    let mut scene = Scene::new();
    let (mut program, window) = scene.program();
    program.client.add_subsurface_at(0, (50, 0));
    program.client.commit(0);
    scene.lines(&mut program);
    settle(&mut scene.compositor);
    for dx in [0.0, 5.0, 45.0, 0.0] {
        scene.move_to(scene.place(window, (dx, 0.0)));
    }
    scene.move_to(NOWHERE);
    assert_eq!(
        scene.lines(&mut program),
        [
            "enter window 0 at 10,10",
            "frame",
            "motion 15,10",
            "frame",
            "leave window 0",
            "frame",
            "enter part 0 at 5,10",
            "frame",
            "leave part 0",
            "frame",
            "enter window 0 at 10,10",
            "frame",
            "leave window 0",
            "frame",
        ]
    );
}

/// A program destroys the surface of a part of its window under a still pointer, and commits
/// nothing: the window behind it is entered at once, and nothing names the surface gone.
#[test]
fn a_part_destroyed_under_a_still_pointer_leaves_it_to_the_window() {
    let mut scene = Scene::new();
    let (mut program, window) = scene.program();
    program.client.add_subsurface_at(0, (50, 0));
    program.client.commit(0);
    scene.lines(&mut program);
    settle(&mut scene.compositor);
    scene.move_to(scene.place(window, (45.0, 0.0)));
    assert_eq!(scene.lines(&mut program), ["enter part 0 at 5,10", "frame"]);
    program.client.state.subsurfaces[0].surface.destroy();
    assert_eq!(
        scene.lines(&mut program),
        ["enter window 0 at 55,10", "frame"]
    );
}

/// A window destroyed under the pointer is not named to a pointer that its program takes after that.
#[test]
fn a_pointer_taken_after_its_window_went_is_told_nothing() {
    let mut scene = Scene::new();
    let (mut program, window) = scene.program();
    scene.move_to(scene.place(window, (0.0, 0.0)));
    assert_eq!(
        scene.lines(&mut program),
        ["enter window 0 at 10,10", "frame"]
    );
    program.client.close(0);
    program.client.destroy_surface(0);
    scene.forget(&mut [&mut program]);
    program.take_pointer(SEAT);
    assert_eq!(scene.lines(&mut program), NOTHING);
}

/// While a button is held, the pointer stays on the window pressed, told places outside it, and
/// the window under it is told nothing; a second button changes nothing. The last release ends it:
/// the window under the pointer is entered at once, and a click without a motion reaches it.
#[test]
fn a_button_held_keeps_the_pointer_on_its_window_until_the_last_release() {
    let mut scene = Scene::new();
    let (mut first, one) = scene.program();
    let (mut second, two) = scene.program();
    scene.move_to(scene.place(one, (0.0, 0.0)));
    scene.button(BUTTON_LEFT, true);
    // The press gave its window the keyboard: arranged now, so that nothing is at the release.
    settle(&mut scene.compositor);
    scene.forget(&mut [&mut first, &mut second]);

    scene.button(BUTTON_RIGHT, true);
    scene.move_to(scene.place(two, (0.0, 0.0)));
    scene.button(BUTTON_LEFT, false);
    scene.move_to(scene.place(two, (1.0, 0.0)));
    let released = scene.button(BUTTON_RIGHT, false);
    settle(&mut scene.compositor);
    let across = scene.place(two, (0.0, 0.0)).0 - scene.place(one, (0.0, 0.0)).0;
    assert_eq!(
        scene.lines(&mut first),
        [
            "press right".to_owned(),
            "frame".to_owned(),
            format!("motion {},10", across + 10.0),
            "frame".to_owned(),
            "release left".to_owned(),
            "frame".to_owned(),
            format!("motion {},10", across + 11.0),
            "frame".to_owned(),
            "release right".to_owned(),
            "frame".to_owned(),
            "leave window 0".to_owned(),
            "frame".to_owned(),
        ]
    );
    assert_eq!(released.window, Some(two), "the window under it");
    assert_eq!(
        scene.lines(&mut second),
        ["enter window 0 at 11,10", "frame"]
    );

    scene.button(BUTTON_LEFT, true);
    scene.button(BUTTON_LEFT, false);
    assert_eq!(scene.lines(&mut first), NOTHING);
    assert_eq!(
        scene.lines(&mut second),
        ["press left", "frame", "release left", "frame"]
    );
}

/// A menu opens under a pointer that does not move, and is entered: a click there is its own. It
/// goes, its surface destroyed: the window under it is entered.
#[test]
fn a_menu_under_a_still_pointer_is_entered_as_it_opens() {
    let mut scene = Scene::new();
    let (mut program, window) = scene.program();
    scene.move_to(scene.place(window, (0.0, 0.0)));
    scene.forget(&mut [&mut program]);
    let popup = menu(&mut scene, &mut program, (5, 5), None);
    settle(&mut scene.compositor);
    assert_eq!(
        scene.lines(&mut program),
        ["leave window 0", "frame", "enter popup 0 at 5,5", "frame"]
    );

    program.client.destroy_popup(popup);
    settle(&mut scene.compositor);
    assert_eq!(
        scene.lines(&mut program),
        ["enter window 0 at 10,10", "frame"]
    );
}

/// A window whose input region leaves the still pointer out is left at once: a click there is not
/// its own.
#[test]
fn an_input_region_changed_under_a_still_pointer_counts_at_once() {
    let mut scene = Scene::new();
    let (mut program, window) = scene.program();
    scene.move_to(scene.place(window, (0.0, 0.0)));
    scene.button(BUTTON_LEFT, true);
    scene.button(BUTTON_LEFT, false);
    settle(&mut scene.compositor);
    scene.forget(&mut [&mut program]);
    let surface = program.client.window(0).surface.clone();
    program
        .client
        .set_input_region(&surface, &[(200, 0, 100, 300)]);
    program.client.commit(0);
    settle(&mut scene.compositor);
    assert_eq!(scene.lines(&mut program), ["leave window 0", "frame"]);
    scene.button(BUTTON_LEFT, true);
    scene.button(BUTTON_LEFT, false);
    assert_eq!(scene.lines(&mut program), NOTHING);
}

/// An output shrunk under the pointer brings it to the closest place that is left; a relative motion
/// goes on from there.
#[test]
fn a_pointer_on_an_output_that_shrinks_stays_on_it() {
    let mut scene = Scene::new();
    assert_eq!(scene.move_to(NOWHERE).output, Some(scene.output));
    let smaller = OutputMode::new(1280, 720, 60.0, 1.0).expect("a mode");
    scene
        .compositor
        .configure_output(scene.output, smaller)
        .expect("a mode change");
    settle(&mut scene.compositor);
    let kept = scene.compositor.pointer();
    assert_eq!(kept.output, Some(scene.output));
    assert!(kept.x > 1279.0 && kept.y > 719.0, "{kept:?}");

    let mut driver = scene.driver();
    let pointer = driver.add_pointer(None);
    driver.move_by(pointer, -1.0, 0.0);
    driver.roundtrip(&mut scene.compositor);
    let back = scene.compositor.pointer();
    assert_eq!(back.output, Some(scene.output));
    assert!(
        back.x > 1278.0 && back.x < 1279.0 && back.y == kept.y,
        "from the corner nearest: {back:?}"
    );
}

/// A program takes a second pointer and a second keyboard while the first are on its window, a
/// key held, as a second toolkit in one program does: they are told so at once, the keymap first
/// and the key held in the `enter`; each event then reaches both.
#[test]
fn a_pointer_and_a_keyboard_taken_late_are_told_where_they_are() {
    let mut scene = Scene::new();
    let (mut program, window) = scene.program();
    scene.move_to(scene.place(window, (0.0, 0.0)));
    scene.key(KEY_A, true);
    scene.forget(&mut [&mut program]);
    program.take_pointer_and_keyboard_again();
    assert_eq!(
        scene.lines(&mut program),
        [
            "enter window 0 at 10,10",
            "frame",
            "keymap",
            "keyboard on window 0 holding [30]",
            "modifiers 0",
        ]
    );
    scene.move_to(scene.place(window, (1.0, 0.0)));
    scene.key(KEY_A, false);
    let lines = scene.lines(&mut program);
    for line in ["motion 11,10", "frame", "release key 30"] {
        assert_eq!(
            lines.iter().filter(|told| *told == line).count(),
            2,
            "{line} for each of the two: {lines:?}"
        );
    }
    assert_eq!(lines.len(), 6, "{lines:?}");
}

/// A program whose `wl_seat` is older than version 8 is told a wheel's whole steps alone: parts
/// of a step scroll, and count towards the next whole one, each way.
#[test]
fn an_older_program_is_told_a_wheels_whole_steps() {
    let mut scene = Scene::new();
    let mut program = InputClient::connect_at(&mut scene.compositor, SEAT, 7);
    let window = scene.window(&mut program);
    scene.move_to(scene.place(window, (0.0, 0.0)));
    scene.forget(&mut [&mut program]);
    let mut lines = Vec::new();
    for steps in [0.25, 0.25, 0.75, 2.0, -0.25, -1.0] {
        scene
            .compositor
            .pointer_scroll(0.0, steps)
            .expect("a scroll");
        lines.push(scene.lines(&mut program).join(", "));
    }
    assert_eq!(
        lines,
        [
            "from a wheel, scroll down 3.75, frame",
            "from a wheel, scroll down 3.75, frame",
            "from a wheel, wheel down 1, scroll down 11.25, frame",
            "from a wheel, wheel down 2, scroll down 30, frame",
            "from a wheel, scroll down -3.75, frame",
            "from a wheel, wheel down -1, scroll down -15, frame",
        ]
    );
}

/// A window goes while its button and a key are held: the key goes with the keyboard to the
/// window next focused, told held and then released; the button's release is told to the window
/// pressed, whose surface lives on, and which the pointer leaves then.
#[test]
fn a_window_that_goes_keeps_the_button_held_on_it() {
    let mut scene = Scene::new();
    let (mut first, one) = scene.program();
    let (mut second, _) = scene.program();
    scene.move_to(scene.place(one, (0.0, 0.0)));
    scene.button(BUTTON_LEFT, true);
    scene.key(KEY_A, true);
    settle(&mut scene.compositor);
    scene.forget(&mut [&mut first, &mut second]);
    first.client.close(0);
    first.roundtrip(&mut scene.compositor);
    settle(&mut scene.compositor);
    scene.lines(&mut first);
    assert_eq!(
        scene.lines(&mut second),
        ["keyboard on window 0 holding [30]", "modifiers 0"]
    );
    assert_eq!(scene.compositor.pointer().window, None);

    scene.button(BUTTON_LEFT, false);
    scene.key(KEY_A, false);
    assert_eq!(
        scene.lines(&mut first),
        ["release left", "frame", "leave window 0", "frame"]
    );
    assert_eq!(
        scene.lines(&mut second),
        ["enter window 0 at 10,10", "frame", "release key 30"]
    );
}

/// The cursor is the one asked by the program the pointer is on: another's request changes
/// nothing, with its own old serial or with the serial of the one entered. Off every window it is
/// the default again, and stays so when the pointer comes back, until it is asked anew.
#[test]
fn a_cursor_is_asked_by_the_program_under_the_pointer_alone() {
    let mut scene = Scene::new();
    let (mut first, one) = scene.program();
    let (mut second, two) = scene.program();
    let cursor = |scene: &Scene| scene.compositor.pointer().cursor;
    scene.move_to(scene.place(one, (0.0, 0.0)));
    first.roundtrip(&mut scene.compositor);
    let old = first.pointer_enter_serial();
    scene.move_to(scene.place(two, (0.0, 0.0)));
    second.roundtrip(&mut scene.compositor);
    let new = second.pointer_enter_serial();
    second.set_cursor_shape(new, Shape::Text);
    second.roundtrip(&mut scene.compositor);
    assert_eq!(cursor(&scene), "text");
    for serial in [old, new] {
        first.set_cursor_shape(serial, Shape::Wait);
        first.roundtrip(&mut scene.compositor);
        assert_eq!(cursor(&scene), "text");
    }
    scene.move_to(NOWHERE);
    assert_eq!(cursor(&scene), "default");
    scene.move_to(scene.place(two, (0.0, 0.0)));
    assert_eq!(cursor(&scene), "default");
}

// The keyboard.

/// Keys held as another window takes the keyboard are not told released to the window left; the
/// window entered is told they are held, their modifiers, then their releases.
#[test]
fn keys_held_follow_the_keyboard_to_another_window() {
    let mut scene = Scene::new();
    let (mut first, one) = scene.program();
    let (mut second, _) = scene.program();
    scene.key(KEY_LEFT_CTRL, true);
    scene.key(KEY_A, true);
    scene.move_to(scene.place(one, (0.0, 0.0)));
    scene.forget(&mut [&mut first, &mut second]);
    scene.button(BUTTON_LEFT, true);
    scene.button(BUTTON_LEFT, false);
    settle(&mut scene.compositor);
    scene.key(KEY_A, false);
    scene.key(KEY_LEFT_CTRL, false);
    assert_eq!(scene.lines(&mut second), ["keyboard off window 0"]);
    assert_eq!(
        scene.lines(&mut first),
        [
            "press left",
            "frame",
            "release left",
            "frame",
            "keyboard on window 0 holding [29, 30]",
            "modifiers 4",
            "release key 30",
            "release key 29",
            "modifiers 0",
        ]
    );
}

/// A key held on the agent's keyboard and on a virtual one that reads its keys with the seat's
/// keymap is told pressed once, and released when the last lets it go.
#[test]
fn a_key_held_twice_is_released_by_the_last() {
    let mut scene = Scene::new();
    let (mut program, _) = scene.program();
    let mut driver = scene.driver();
    let keyboard = driver.add_keyboard_without_keymap(SEAT);
    driver.roundtrip(&mut scene.compositor);
    scene.key(KEY_A, true);
    driver.key(keyboard, KEY_A, true);
    driver.roundtrip(&mut scene.compositor);
    assert_eq!(scene.lines(&mut program), ["press key 30"]);
    scene.key(KEY_A, false);
    assert_eq!(scene.lines(&mut program), NOTHING);
    driver.key(keyboard, KEY_A, false);
    driver.roundtrip(&mut scene.compositor);
    assert_eq!(scene.lines(&mut program), ["release key 30"]);
}

/// The same, with a virtual keyboard that brings a keymap: its keys are its own, though the keymap is
/// the seat's too. The program is told what each keyboard holds as it comes in use, and the release of
/// a key of the one that is not is no news to it.
#[test]
fn a_key_of_a_keyboard_with_its_own_keymap_is_its_own() {
    let mut scene = Scene::new();
    let (mut program, _) = scene.program();
    let mut driver = scene.driver();
    let keyboard = driver.add_keyboard(SEAT, "us");
    driver.roundtrip(&mut scene.compositor);
    scene.key(KEY_A, true);
    driver.key(keyboard, KEY_A, true);
    driver.roundtrip(&mut scene.compositor);
    assert_eq!(
        scene.lines(&mut program),
        [
            "press key 30",
            "keyboard off window 0",
            "keyboard on window 0 holding []",
            "modifiers 0",
            "press key 30",
        ]
    );
    scene.key(KEY_A, false);
    assert_eq!(scene.lines(&mut program), NOTHING);
    driver.key(keyboard, KEY_A, false);
    driver.roundtrip(&mut scene.compositor);
    assert_eq!(scene.lines(&mut program), ["release key 30"]);
}

/// `type` sends what no key types through a keymap of its own, whose first key is Escape's: with
/// Escape held, the program is told that this keyboard holds nothing, then the character, and that
/// Escape is held as the agent's keyboard comes back. The fuzz target `input_whole` found that it
/// was once told of an Escape released.
#[test]
fn a_character_no_key_types_leaves_escape_held() {
    let mut scene = Scene::new();
    let (mut program, _) = scene.program();
    scene.key(KEY_ESC, true);
    assert_eq!(scene.lines(&mut program), ["press key 1"]);
    scene.compositor.type_text("É").expect("typed");
    assert_eq!(
        scene.lines(&mut program),
        [
            "keyboard off window 0",
            "keymap",
            "keyboard on window 0 holding []",
            "modifiers 0",
            "press key 1",
            "release key 1",
            "keyboard off window 0",
            "keymap",
            "keyboard on window 0 holding [1]",
            "modifiers 0",
        ]
    );
    scene.key(KEY_ESC, false);
    assert_eq!(scene.lines(&mut program), ["release key 1"]);
}

/// A French virtual keyboard and the agent's own, used in turn while the agent holds Ctrl: the
/// program is sent a keymap at each change of keyboard, and told what that keyboard holds. Ctrl is the
/// agent's keyboard's alone.
#[test]
fn two_keymaps_in_turn_are_each_sent_and_have_their_keys() {
    let mut scene = Scene::new();
    let (mut program, _) = scene.program();
    let mut driver = scene.driver();
    let keyboard = driver.add_keyboard(SEAT, "fr");
    driver.roundtrip(&mut scene.compositor);
    scene.key(KEY_LEFT_CTRL, true);
    assert_eq!(scene.lines(&mut program), ["press key 29", "modifiers 4"]);
    for _ in 0..2 {
        driver.key(keyboard, KEY_Q, true);
        driver.key(keyboard, KEY_Q, false);
        driver.roundtrip(&mut scene.compositor);
        assert_eq!(
            scene.lines(&mut program),
            [
                "keyboard off window 0",
                "keymap",
                "keyboard on window 0 holding []",
                "modifiers 0",
                "press key 16",
                "release key 16",
            ]
        );
        scene.key(KEY_A, true);
        scene.key(KEY_A, false);
        assert_eq!(
            scene.lines(&mut program),
            [
                "keyboard off window 0",
                "keymap",
                "keyboard on window 0 holding [29]",
                "modifiers 4",
                "press key 30",
                "release key 30",
            ]
        );
    }
    scene.key(KEY_LEFT_CTRL, false);
    assert_eq!(scene.lines(&mut program), ["release key 29", "modifiers 0"]);
}

/// A virtual keyboard's Caps Lock makes the agent's own keys capitals when it reads its keys with the
/// seat's keymap, and not when it brings its own, be it the same.
#[test]
fn a_virtual_keyboards_caps_lock_reaches_the_agents_keys_on_one_keymap() {
    for (layout, typed) in [(None, "A"), (Some("us"), "a"), (Some("fr"), "a")] {
        let mut scene = Scene::new();
        let (mut program, _) = scene.program();
        let mut driver = scene.driver();
        let keyboard = match layout {
            Some(layout) => driver.add_keyboard(SEAT, layout),
            None => driver.add_keyboard_without_keymap(SEAT),
        };
        driver.modifiers(keyboard, 0, 0, CAPS_LOCK);
        driver.roundtrip(&mut scene.compositor);
        scene.key(KEY_A, true);
        scene.key(KEY_A, false);
        program.roundtrip(&mut scene.compositor);
        assert_eq!(
            program.state.typed, typed,
            "beside a keyboard in {layout:?}"
        );
    }
}

// Virtual devices.

/// What a virtual pointer does reaches the program once its `frame` ends it.
#[test]
fn a_virtual_pointers_motion_waits_for_its_frame() {
    let mut scene = Scene::new();
    let (mut program, window) = scene.program();
    let mut driver = scene.driver();
    let pointer = driver.add_pointer(None);
    let (x, y) = scene.place(window, (0.0, 0.0));
    driver.move_to_without_frame(pointer, (x as u32, y as u32), EXTENT);
    driver.roundtrip(&mut scene.compositor);
    assert_eq!(scene.lines(&mut program), NOTHING);
    driver.frame(pointer);
    driver.roundtrip(&mut scene.compositor);
    assert_eq!(
        scene.lines(&mut program),
        ["enter window 0 at 10,10", "frame"]
    );
}

// Menus and drags.

/// A program with a menu that holds a grab, opened by a right press on its window, and another
/// program's window; what they were told is read.
pub(crate) fn grabbing_menu(
    scene: &mut Scene,
) -> (InputClient, WindowId, usize, InputClient, WindowId) {
    let (mut first, one) = scene.program();
    let (mut second, two) = scene.program();
    scene.move_to(scene.place(one, (0.0, 0.0)));
    scene.button(BUTTON_RIGHT, true);
    settle(&mut scene.compositor);
    first.roundtrip(&mut scene.compositor);
    let serial = press_serial(&mut first);
    let popup = menu(scene, &mut first, (20, 20), Some(serial));
    assert_eq!(
        scene.lines(&mut first),
        [
            "keyboard off window 0",
            "keyboard on popup 0 holding []",
            "modifiers 0",
        ]
    );
    scene.button(BUTTON_RIGHT, false);
    scene.forget(&mut [&mut first, &mut second]);
    (first, one, popup, second, two)
}

/// While a menu holds a grab, the keys go to it, the pointer enters its program's surfaces and no
/// other's, and a press on another program's window dismisses it: that window is entered, then told
/// the press, and the keyboard goes back to the menu's window.
#[test]
fn a_menus_grab_keeps_the_pointer_and_the_keys_to_its_program() {
    let mut scene = Scene::new();
    let (mut first, one, popup, mut second, two) = grabbing_menu(&mut scene);
    scene.key(KEY_A, true);
    scene.key(KEY_A, false);
    assert_eq!(scene.lines(&mut first), ["press key 30", "release key 30"]);
    scene.move_to(scene.place(one, (15.0, 15.0)));
    let outside = scene.move_to(scene.place(two, (0.0, 0.0)));
    assert_eq!(outside.window, None);
    assert_eq!(
        scene.lines(&mut first),
        [
            "leave window 0",
            "frame",
            "enter popup 0 at 5,5",
            "frame",
            "leave popup 0",
            "frame",
        ]
    );
    assert_eq!(scene.lines(&mut second), NOTHING);

    scene.button(BUTTON_LEFT, true);
    scene.button(BUTTON_LEFT, false);
    assert_eq!(
        scene.lines(&mut first),
        [
            "keyboard off popup 0",
            "keyboard on window 0 holding []",
            "modifiers 0",
        ]
    );
    assert!(first.client.popup(popup).done);
    assert_eq!(
        scene.lines(&mut second),
        [
            "enter window 0 at 10,10",
            "frame",
            "press left",
            "frame",
            "release left",
            "frame",
        ]
    );
}

/// A drag from an entry of a menu that holds a grab, as from a menu of bookmarks, goes to the other
/// program's window; the menu stays.
#[test]
fn a_drag_out_of_a_menu_with_a_grab_goes_to_another_window() {
    let mut scene = Scene::new();
    let (mut first, one, popup, mut second, two) = grabbing_menu(&mut scene);
    scene.move_to(scene.place(one, (15.0, 15.0)));
    scene.button(BUTTON_LEFT, true);
    first.roundtrip(&mut scene.compositor);
    let serial = press_serial(&mut first);
    let origin = first.client.popup(popup).surface.clone();
    let source = first.start_drag(&origin, serial);
    scene.lines(&mut first);
    scene.move_to(scene.place(two, (0.0, 0.0)));
    scene.button(BUTTON_LEFT, false);
    assert_eq!(scene.lines(&mut second), ["drag over window 0", "drag off"]);
    first.roundtrip(&mut scene.compositor);
    assert!(
        first.state.sources[source].cancelled,
        "the window accepts nothing"
    );
    assert!(!first.client.popup(popup).done, "the menu stays");
}

/// A drag may start from a menu that holds a grab: an agent's release there waits a little for one,
/// as anywhere else.
#[test]
fn an_agents_release_in_a_menu_with_a_grab_waits_for_a_drag() {
    let mut scene = Scene::new();
    let (_first, one, _popup, _second, _two) = grabbing_menu(&mut scene);
    let [from, to] = [15.0, 20.0].map(|at| {
        let (x, y) = scene.place(one, (at, 15.0));
        (scene.output, x, y)
    });
    let reader = SelectionClient::connect(&mut scene.compositor);
    let mut agent = AgentDrag::new(scene.compositor, scene.seat, reader);
    agent.send(1, "press", Some(from));
    agent.send(2, "release", Some(to));
    assert_eq!(agent.mcp.replies().len(), 1);
}

/// During a drag the pointer leaves its window and enters none; the data device tells where it
/// is, from the drag's start on. Keys still go to the window with the keyboard, Escape cancels
/// nothing, and another button is told to no one. A release over a window that accepted nothing
/// cancels the drag, and the pointer enters that window at once.
#[test]
fn a_drag_takes_the_pointer_and_leaves_the_keys() {
    let mut scene = Scene::new();
    let (mut first, one) = scene.program();
    let (mut second, two) = scene.program();
    scene.move_to(scene.place(one, (0.0, 0.0)));
    scene.button(BUTTON_LEFT, true);
    settle(&mut scene.compositor);
    first.roundtrip(&mut scene.compositor);
    let serial = press_serial(&mut first);
    scene.forget(&mut [&mut first, &mut second]);
    let origin = first.client.window(0).surface.clone();
    let source = first.start_drag(&origin, serial);
    assert_eq!(
        scene.lines(&mut first),
        ["leave window 0", "frame", "drag over window 0"],
        "with no motion"
    );
    scene.move_to(scene.place(one, (1.0, 0.0)));
    scene.move_to(scene.place(one, (2.0, 0.0)));
    scene.move_to(scene.place(two, (0.0, 0.0)));
    assert_eq!(
        scene.lines(&mut first),
        ["drag motion", "drag motion", "drag off"]
    );
    assert_eq!(scene.lines(&mut second), ["drag over window 0"]);

    scene.key(KEY_ESC, true);
    scene.key(KEY_ESC, false);
    scene.button(BUTTON_RIGHT, true);
    scene.button(BUTTON_RIGHT, false);
    assert_eq!(scene.lines(&mut first), ["press key 1", "release key 1"]);
    assert_eq!(scene.lines(&mut second), NOTHING);
    assert_eq!(first.state.sources[source], DragSource::default());

    scene.button(BUTTON_LEFT, false);
    assert_eq!(
        scene.lines(&mut second),
        ["drag off", "enter window 0 at 10,10", "frame"]
    );
    assert_eq!(scene.lines(&mut first), NOTHING);
    assert!(first.state.sources[source].cancelled);
}

/// A drag's icon is not in its output's image, neither under the pointer nor beside it: the captures
/// that ask it alone show it (`at_pointer.rs`).
#[test]
fn a_drags_icon_is_not_in_its_outputs_image() {
    let mut scene = Scene::new();
    let mut program = SelectionClient::connect(&mut scene.compositor);
    program.take_pointer(&mut scene.compositor);
    crate::drags::open(&mut scene.compositor, &mut program.client);
    let window = windows_of(&scene.compositor)[0];
    scene.move_to(scene.place(window, (0.0, 0.0)));
    scene.button(BUTTON_LEFT, true);
    program.roundtrip(&mut scene.compositor);
    let icon = program.client.bare_surface();
    let origin = program.client.window(0).surface.clone();
    let serial = program.press_serial();
    program.start_drag_with_icon(&origin, &icon, serial);
    program
        .client
        .attach_pixels_to(&icon, 32, 32, &[GREEN; 32 * 32]);
    icon.commit();
    program.roundtrip(&mut scene.compositor);
    let (x, y) = scene.place(window, (30.0, 30.0));
    scene.move_to((x, y));
    settle(&mut scene.compositor);
    program.roundtrip(&mut scene.compositor);
    let told = &program.state.drags;
    assert!(
        matches!(told[..], [DragEvent::Enter { .. }, DragEvent::Motion]),
        "the drag is over its window: {told:?}"
    );
    for (dx, dy) in [(0, 0), (8, 8), (24, 24)] {
        let place = PixelRect::pixel(x as u32 + dx, y as u32 + dy);
        let pixel = scene
            .compositor
            .read_pixels(scene.output, place)
            .expect("the pixel reads");
        assert_eq!(pixel, [255, 0, 0, 255], "the window's red at +{dx},+{dy}");
    }
}

// A program that reads nothing.

/// As many motions as a mouse of 8,000 Hz makes in the 10 s that a game loads or hangs.
const FROZEN_MOTIONS: u32 = 80_000;

/// Moves the pointer in `window`, whose program reads nothing, as a mouse of 8,000 Hz does for 10 s,
/// each motion in a round of its own; then says where the pointer is in the window.
fn moves_while_frozen(scene: &mut Scene, window: WindowId) -> (f64, f64) {
    scene.compositor.watch_events();
    let place = |motion: u32| (f64::from(motion % 50), f64::from(motion % 30));
    let corner = scene.place(window, (0.0, 0.0));
    for motion in 1..=FROZEN_MOTIONS {
        let (dx, dy) = place(motion);
        scene.move_to((corner.0 + dx, corner.1 + dy));
        scene
            .compositor
            .dispatch(Some(Duration::ZERO))
            .expect("the compositor dispatches");
    }
    let left = scene.compositor.take_events();
    let mut left = left.iter();
    assert!(
        !left.any(|event| matches!(event, Event::ClientLeft { .. })),
        "the frozen program keeps its connection"
    );
    let (dx, dy) = place(FROZEN_MOTIONS);
    (10.0 + dx, 10.0 + dy)
}

/// No program's connection ended since the events were first watched.
#[track_caller]
fn assert_no_one_left(scene: &mut Scene) {
    let events = scene.compositor.take_events();
    let mut left = events.iter();
    assert!(
        !left.any(|event| matches!(event, Event::ClientLeft { .. })),
        "every program keeps its connection"
    );
}

/// A game frozen for 10 s under a mouse of 8,000 Hz keeps its connection. Once it reads again, it has
/// far fewer motions to read than the mouse made, the last where the pointer is, then what comes next.
#[test]
fn a_frozen_game_keeps_its_connection_under_a_fast_mouse() {
    let mut scene = Scene::new();
    let (mut frozen, window) = scene.program();
    let (x, y) = moves_while_frozen(&mut scene, window);
    let told = scene.lines(&mut frozen);
    let motions = told.iter().filter(|line| line.starts_with("motion"));
    let motions: Vec<&String> = motions.collect();
    assert_eq!(motions.last(), Some(&&format!("motion {x},{y}")));
    // What a socket holds, 28 bytes a motion with its frame.
    assert!(motions.len() < 20_000, "{} motions", motions.len());

    scene.button(BUTTON_LEFT, true);
    scene.button(BUTTON_LEFT, false);
    assert_eq!(
        scene.lines(&mut frozen),
        ["press left", "frame", "release left", "frame"]
    );
}

/// A program that reads keeps its connection when more motions than Yuna keeps for it come before Yuna
/// reads or writes anything else.
#[test]
fn a_burst_of_motions_is_written_as_it_comes() {
    let mut scene = Scene::new();
    let (mut program, window) = scene.program();
    let corner = scene.place(window, (0.0, 0.0));
    scene.compositor.watch_events();
    for motion in 1..=FROZEN_MOTIONS {
        scene.move_to((corner.0 + f64::from(motion % 50), corner.1));
    }
    settle(&mut scene.compositor);
    let left = scene.compositor.take_events();
    assert!(
        !left.iter().any(|it| matches!(it, Event::ClientLeft { .. })),
        "the program keeps its connection"
    );
    let at = format!("motion {},10", 10 + FROZEN_MOTIONS % 50);
    let told = scene.lines(&mut program);
    let last = told.iter().rfind(|line| line.starts_with("motion"));
    assert_eq!(last, Some(&at));
}

/// A program that reads keeps its connection too when a virtual keyboard types to it more than Yuna
/// keeps for it before Yuna does anything else.
#[test]
fn a_burst_of_keys_is_written_as_it_comes() {
    let mut scene = Scene::new();
    let (mut program, _) = scene.program();
    scene.compositor.watch_events();
    let typing = AtomicBool::new(true);
    let connection = program.client.connection().clone();
    thread::scope(|threads| {
        threads.spawn(|| {
            while typing.load(Ordering::Relaxed) {
                match connection.prepare_read().map(ReadEventsGuard::read) {
                    Some(Err(WaylandError::Io(error))) if error.kind() == WouldBlock => {
                        thread::sleep(Duration::from_micros(100));
                    }
                    read => drop(read),
                }
            }
        });
        for _ in 0..FROZEN_MOTIONS / 2 {
            scene.key(KEY_A, true);
            scene.key(KEY_A, false);
        }
        typing.store(false, Ordering::Relaxed);
    });
    settle(&mut scene.compositor);
    assert_no_one_left(&mut scene);
    let told = scene.lines(&mut program);
    assert_eq!(told.len(), FROZEN_MOTIONS as usize);
}

/// A game frozen under a drag keeps its connection too. It answered nothing, so that the drop there is refused.
#[test]
fn a_frozen_game_keeps_its_connection_under_a_drag() {
    let mut scene = Scene::new();
    let (mut first, one) = scene.program();
    let (mut frozen, two) = scene.program();
    scene.move_to(scene.place(one, (0.0, 0.0)));
    scene.button(BUTTON_LEFT, true);
    settle(&mut scene.compositor);
    first.roundtrip(&mut scene.compositor);
    let serial = press_serial(&mut first);
    let origin = first.client.window(0).surface.clone();
    first.start_drag(&origin, serial);
    first.roundtrip(&mut scene.compositor);
    let (x, y) = moves_while_frozen(&mut scene, two);
    let told = scene.lines(&mut frozen);
    assert_eq!(told.last().map(String::as_str), Some("drag motion"));
    assert!(told.len() < 60_000, "{} events", told.len());

    scene.button(BUTTON_LEFT, false);
    assert_eq!(
        scene.lines(&mut frozen),
        [
            "drag off".to_owned(),
            format!("enter window 0 at {x},{y}"),
            "frame".to_owned()
        ]
    );
}

/// Three programs, each with a window, the last two frozen or not, and a drag out of the first's.
struct ThreeWindows {
    first: InputClient,
    frozen: InputClient,
    other: InputClient,
    /// The windows of `frozen` and `other`.
    two: WindowId,
    three: WindowId,
}

/// Starts a drag that enters the second window, whose program accepts it, then reads nothing more as
/// the drag moves there.
fn drag_over_a_frozen_window(scene: &mut Scene) -> ThreeWindows {
    let (mut first, one) = scene.program();
    let (mut frozen, two) = scene.program();
    let (other, three) = scene.program();
    scene.move_to(scene.place(one, (0.0, 0.0)));
    scene.button(BUTTON_LEFT, true);
    first.roundtrip(&mut scene.compositor);
    let serial = press_serial(&mut first);
    let origin = first.client.window(0).surface.clone();
    first.start_drag(&origin, serial);
    first.roundtrip(&mut scene.compositor);
    scene.move_to(scene.place(two, (0.0, 0.0)));
    accept_drag(scene, &mut frozen);
    moves_while_frozen(scene, two);
    ThreeWindows {
        first,
        frozen,
        other,
        two,
        three,
    }
}

/// `program` accepts the drag that just entered its window.
fn accept_drag(scene: &mut Scene, program: &mut InputClient) {
    program.roundtrip(&mut scene.compositor);
    let events = program.take_events();
    let entered = events.iter().rev().find_map(|event| match event {
        InputEvent::DragEnter { serial, .. } => Some(*serial),
        _ => None,
    });
    program.accept_drag(entered.expect("the drag enters"));
    program.roundtrip(&mut scene.compositor);
}

/// What the drag's source was told since the last call, but for its own window.
fn source_told(scene: &mut Scene, first: &mut InputClient) -> Vec<String> {
    first.roundtrip(&mut scene.compositor);
    std::mem::take(&mut first.state.source_events)
}

/// A drag that left a frozen window for another stays there when the frozen program reads again: that
/// one is told that it left, what it still answers reaches no one, and the drop is the other's.
#[test]
fn a_drag_beyond_a_frozen_window_stays_where_it_is() {
    let mut scene = Scene::new();
    let mut of = drag_over_a_frozen_window(&mut scene);
    scene.move_to(scene.place(of.three, (0.0, 0.0)));
    accept_drag(&mut scene, &mut of.other);
    source_told(&mut scene, &mut of.first);

    of.frozen.refuse_drag();
    let told = scene.lines(&mut of.frozen);
    assert_eq!(told.last().map(String::as_str), Some("drag off"));
    assert_eq!(source_told(&mut scene, &mut of.first), NOTHING);
    assert_eq!(scene.lines(&mut of.other), NOTHING);
    scene.move_to(scene.place(of.three, (5.0, 0.0)));
    assert_eq!(scene.lines(&mut of.other), ["drag motion"]);
    scene.button(BUTTON_LEFT, false);
    assert_eq!(scene.lines(&mut of.other)[..2], ["drop", "drag off"]);
    assert_eq!(source_told(&mut scene, &mut of.first), ["dropped"]);
}

/// Dropped on that other window first, it is still told to the frozen one that the drag left.
#[test]
fn a_frozen_window_is_told_that_a_drag_dropped_elsewhere_left() {
    let mut scene = Scene::new();
    let mut of = drag_over_a_frozen_window(&mut scene);
    scene.move_to(scene.place(of.three, (0.0, 0.0)));
    accept_drag(&mut scene, &mut of.other);
    source_told(&mut scene, &mut of.first);
    scene.button(BUTTON_LEFT, false);
    assert_eq!(scene.lines(&mut of.other)[..2], ["drop", "drag off"]);
    assert_eq!(source_told(&mut scene, &mut of.first), ["dropped"]);
    let told = scene.lines(&mut of.frozen);
    let left = told.iter().filter(|line| *line == "drag off").count();
    assert_eq!((left, told.contains(&"drop".to_owned())), (1, false));
}

/// Back over the frozen window, the drag is its program's again, by what it had answered, and the
/// source is told so: the drop is its own, whether it reads by then or not.
#[test]
fn a_drag_back_over_a_frozen_window_is_dropped_there() {
    for reads in [true, false] {
        let mut scene = Scene::new();
        let mut of = drag_over_a_frozen_window(&mut scene);
        scene.move_to(scene.place(of.three, (0.0, 0.0)));
        assert_eq!(scene.lines(&mut of.other), ["drag over window 0"]);
        source_told(&mut scene, &mut of.first);
        scene.move_to(scene.place(of.two, (3.0, 0.0)));
        assert_eq!(scene.lines(&mut of.other), ["drag off"]);
        let answers = source_told(&mut scene, &mut of.first);
        assert_eq!(answers, ["actions 0x1"], "a copy, of the type last told");
        if reads {
            let told = scene.lines(&mut of.frozen);
            assert_eq!(told.last().map(String::as_str), Some("drag motion"));
        }
        scene.button(BUTTON_LEFT, false);
        let told = scene.lines(&mut of.frozen);
        let dropped = ["drop", "drag off"].map(str::to_owned);
        assert!(told.windows(2).any(|two| two == dropped), "reads: {reads}");
        assert_eq!(source_told(&mut scene, &mut of.first), ["dropped"]);
    }
}

/// A frozen program that Yuna ends for its error, under a drag that it accepted, is forgotten by the drag,
/// and takes no drop.
#[test]
fn a_frozen_program_ended_under_a_drag_takes_no_drop() {
    let mut scene = Scene::new();
    let mut of = drag_over_a_frozen_window(&mut scene);
    source_told(&mut scene, &mut of.first);
    of.frozen.prefer_two_actions();
    of.frozen.client.send();
    settle(&mut scene.compositor);
    assert_eq!(source_told(&mut scene, &mut of.first), ["actions 0x0"]);
    scene.button(BUTTON_LEFT, false);
    assert_eq!(source_told(&mut scene, &mut of.first), ["cancelled"]);
}

/// It keeps it too when more motions than Yuna keeps for it come before Yuna does anything else.
#[test]
fn a_burst_of_motions_in_a_drag_is_written_as_it_comes() {
    let mut scene = Scene::new();
    let (mut first, one) = scene.program();
    let (mut target, two) = scene.program();
    scene.move_to(scene.place(one, (0.0, 0.0)));
    scene.button(BUTTON_LEFT, true);
    first.roundtrip(&mut scene.compositor);
    let serial = press_serial(&mut first);
    let origin = first.client.window(0).surface.clone();
    first.start_drag(&origin, serial);
    first.roundtrip(&mut scene.compositor);
    let corner = scene.place(two, (0.0, 0.0));
    scene.compositor.watch_events();
    for motion in 1..=FROZEN_MOTIONS {
        scene.move_to((corner.0 + f64::from(motion % 50), corner.1));
    }
    settle(&mut scene.compositor);
    assert_no_one_left(&mut scene);
    let told = scene.lines(&mut target);
    assert_eq!(told.last().map(String::as_str), Some("drag motion"));
}

/// Two programs keep theirs when the pointer goes from one to the other and back, over and over,
/// before Yuna does anything else.
#[test]
fn a_burst_of_crossings_is_written_as_it_comes() {
    let mut scene = Scene::new();
    let (mut first, one) = scene.program();
    let (mut second, two) = scene.program();
    let places = [one, two].map(|window| scene.place(window, (0.0, 0.0)));
    scene.compositor.watch_events();
    for crossing in 0..FROZEN_MOTIONS {
        scene.move_to(places[crossing as usize % 2]);
    }
    settle(&mut scene.compositor);
    assert_no_one_left(&mut scene);
    let left = scene.lines(&mut first);
    assert_eq!(
        left.last_chunk(),
        Some(&["leave window 0", "frame"].map(str::to_owned))
    );
    let entered = scene.lines(&mut second);
    let last = ["enter window 0 at 10,10", "frame"].map(str::to_owned);
    assert_eq!(entered.last_chunk(), Some(&last));
}

/// A program that takes another data device while a drag is over it is told of that drag on the first
/// alone, which was given the offer: `enter` comes before the rest.
#[test]
fn a_data_device_taken_during_a_drag_waits_for_the_next() {
    let mut scene = Scene::new();
    let (mut first, one) = scene.program();
    let (mut target, two) = scene.program();
    scene.move_to(scene.place(one, (0.0, 0.0)));
    scene.button(BUTTON_LEFT, true);
    first.roundtrip(&mut scene.compositor);
    let serial = press_serial(&mut first);
    let origin = first.client.window(0).surface.clone();
    first.start_drag(&origin, serial);
    first.roundtrip(&mut scene.compositor);
    scene.move_to(scene.place(two, (0.0, 0.0)));
    assert_eq!(scene.lines(&mut target), ["drag over window 0"]);
    target.take_data_device_again();
    target.roundtrip(&mut scene.compositor);
    scene.move_to(scene.place(two, (1.0, 0.0)));
    assert_eq!(scene.lines(&mut target), ["drag motion"]);
    scene.move_to(scene.place(one, (0.0, 0.0)));
    assert_eq!(scene.lines(&mut target), ["drag off"]);
    scene.move_to(scene.place(two, (0.0, 0.0)));
    assert_eq!(scene.lines(&mut target), ["drag over window 0"; 2]);
}

/// So does the program that a drag is from, frozen while the one under the drag answers each motion,
/// the same or by turns: it is told what the answer is, not each answer.
#[test]
fn a_frozen_program_keeps_its_connection_while_its_drag_is_answered() {
    for by_turns in [false, true] {
        let mut scene = Scene::new();
        let (mut frozen, one) = scene.program();
        let (mut target, two) = scene.program();
        scene.move_to(scene.place(one, (0.0, 0.0)));
        scene.button(BUTTON_LEFT, true);
        settle(&mut scene.compositor);
        frozen.roundtrip(&mut scene.compositor);
        let serial = press_serial(&mut frozen);
        let origin = frozen.client.window(0).surface.clone();
        frozen.start_drag(&origin, serial);
        frozen.roundtrip(&mut scene.compositor);
        scene.move_to(scene.place(two, (0.0, 0.0)));
        target.roundtrip(&mut scene.compositor);
        let entered = target.take_events().iter().find_map(|event| match event {
            InputEvent::DragEnter { serial, .. } => Some(*serial),
            _ => None,
        });
        let entered = entered.expect("the drag enters");
        scene.compositor.watch_events();
        // Some 24 bytes each, for the 1 MiB that Yuna keeps and what the socket holds.
        for answer in 0..80_000 {
            if by_turns && answer % 2 == 0 {
                target.refuse_drag();
                target.roundtrip(&mut scene.compositor);
            }
            target.accept_drag(entered);
            if by_turns || answer % 100 == 0 {
                target.roundtrip(&mut scene.compositor);
            }
        }
        target.roundtrip(&mut scene.compositor);
        assert_no_one_left(&mut scene);
        scene.lines(&mut frozen);
        let told = std::mem::take(&mut frozen.state.source_events);
        let last = ["type text/plain", "actions 0x1"].map(str::to_owned);
        assert!(told.ends_with(&last), "by turns: {by_turns}");
    }
}

/// So does the program that a drag is from, frozen as the drag goes from one window to another and
/// back for 10 s, both programs frozen too. It is told at last what the one under the drag answered.
#[test]
fn a_frozen_program_keeps_its_connection_while_its_drag_crosses_windows() {
    let mut scene = Scene::new();
    let mut of = drag_over_a_frozen_window(&mut scene);
    source_told(&mut scene, &mut of.first);
    let places = [of.three, of.two].map(|window| scene.place(window, (0.0, 0.0)));
    scene.compositor.watch_events();
    for crossing in 0..FROZEN_MOTIONS {
        scene.move_to(places[crossing as usize % 2]);
        let round = scene.compositor.dispatch(Some(Duration::ZERO));
        round.expect("the compositor dispatches");
    }
    assert_no_one_left(&mut scene);
    let told = source_told(&mut scene, &mut of.first);
    assert_eq!(told.last().map(String::as_str), Some("actions 0x1"));
    scene.button(BUTTON_LEFT, false);
    assert_eq!(source_told(&mut scene, &mut of.first), ["dropped"]);
}

/// A program of a version whose keyboards read a file of their own is given the seat's new keymap when
/// the layout changes, not again the file of the one before.
#[test]
fn an_older_program_is_given_the_new_keymap_when_the_layout_changes() {
    // Its keyboards map the keymap for themselves alone from version 7.
    for version in [6, 7] {
        let mut scene = Scene::new();
        let mut program = InputClient::connect_at(&mut scene.compositor, SEAT, version);
        scene.window(&mut program);
        assert_ne!(program.keymap_layouts(), ["German"]);
        let mut layout = KeyboardLayout::agents_default();
        layout.layout = "de".to_owned();
        let set = scene.compositor.set_keyboard_layout(layout);
        set.expect("a layout");
        scene.lines(&mut program);
        assert_eq!(program.keymap_layouts(), ["German"], "version {version}");
    }
}

/// Closing its seat closes the connection of a frozen game too, though it reads nothing of what waits
/// for it.
#[test]
fn a_frozen_game_is_let_go_with_its_seat() {
    let mut scene = Scene::new();
    let (mut frozen, window) = scene.program();
    moves_while_frozen(&mut scene, window);
    assert!(frozen.client.sync_without_reading());
    scene.compositor.close_seat().expect("it closes");
    settle(&mut scene.compositor);
    assert!(!frozen.client.sync_without_reading());
}

/// A program that reads nothing and makes keyboards over and over is ended, long before the keymaps
/// that it is given fill what Yuna may hold.
#[test]
fn a_program_that_makes_keyboards_and_reads_nothing_is_ended() {
    let mut scene = Scene::new();
    let (mut program, _) = scene.program();
    let files = || {
        std::fs::read_dir("/proc/self/fd")
            .expect("the files")
            .count()
    };
    scene.compositor.watch_events();
    let before = files();
    for _ in 0..2_000 {
        for _ in 0..100 {
            program.make_keyboard_and_release_it();
        }
        program.client.send();
        scene
            .compositor
            .dispatch(Some(Duration::ZERO))
            .expect("the compositor dispatches");
        // The other tests open files too.
        assert!(files() < before + 2_000, "{} files", files() - before);
        let left = scene.compositor.take_events();
        if left.iter().any(|it| matches!(it, Event::ClientLeft { .. })) {
            return;
        }
    }
    panic!("it is never ended");
}

/// A program that reads is given every keymap at once, however many there were, though the keyboard is
/// on another program.
#[test]
fn a_program_that_reads_is_given_every_keymap() {
    let mut scene = Scene::new();
    let (mut program, _) = scene.program();
    let (_other, _) = scene.program();
    scene.forget(&mut [&mut program]);
    for name in ["fr", "us"].into_iter().cycle().take(100) {
        let mut layout = KeyboardLayout::agents_default();
        layout.layout = name.to_owned();
        scene
            .compositor
            .set_keyboard_layout(layout)
            .expect("a layout");
        assert_eq!(scene.lines(&mut program), ["keymap"]);
    }
}

/// A game frozen under the pointer, the keyboard on another program, while the agent changes the
/// seat's layout over and over: once it reads again, it is given the last keymap alone, before any
/// key.
#[test]
fn a_frozen_game_is_given_the_last_keymap_alone() {
    let mut scene = Scene::new();
    let (mut frozen, window) = scene.program();
    let (_other, _) = scene.program();
    scene.forget(&mut [&mut frozen]);
    moves_while_frozen(&mut scene, window);
    for name in ["fr", "us"].into_iter().cycle().take(20).chain(["de"]) {
        let mut layout = KeyboardLayout::agents_default();
        layout.layout = name.to_owned();
        scene
            .compositor
            .set_keyboard_layout(layout)
            .expect("a layout");
        scene
            .compositor
            .dispatch(Some(Duration::ZERO))
            .expect("the compositor dispatches");
    }
    let told = scene.lines(&mut frozen);
    let keymaps = told.iter().filter(|line| *line == "keymap").count();
    assert_eq!(keymaps, 1);
    assert_eq!(frozen.keymap_layouts(), ["German"]);
}
