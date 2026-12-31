//! Stories of a seat, one rule each, on windows side by side: `A` and `B` are of the client `ONE`,
//! `C` of `TWO`.

use std::time::Duration;

use yuna_seat::{
    ActionKind, AxisScroll, Device, DragId, DragRefusal, DragRequest, Event, KeyInput, KeyboardId,
    KeyboardTarget, KeymapId, MAX_ACTIONS, MAX_FINGERS, MAX_HELD_BUTTONS, MAX_HELD_KEYS, Modifiers,
    On, Origin, PopupRefusal, PopupRequest, Refusal, Scroll, ScrollSource, Seat, Space, Stamp,
    Target,
};
use yuna_types::{ClientId, Point, SurfaceId};

const ONE: ClientId = ClientId(1);
const TWO: ClientId = ClientId(2);
/// Windows of 100 by 100, whose corners are at (0, 0), (100, 0) and (200, 0).
const A: SurfaceId = SurfaceId(1);
const B: SurfaceId = SurfaceId(2);
const C: SurfaceId = SurfaceId(3);
/// Popups of `A`, below it, at (0, 100) and (100, 100).
const MENU: SurfaceId = SurfaceId(4);
const SUBMENU: SurfaceId = SurfaceId(5);

const PERSON: Device = Device {
    origin: Origin::Person,
    number: 0,
};
const AGENT: Device = Device {
    origin: Origin::Agent,
    number: 0,
};
const OWN: KeyboardId = KeyboardId(0);
const VIRTUAL: KeyboardId = KeyboardId(1);
const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;
const NONE: Modifiers = Modifiers {
    depressed: 0,
    latched: 0,
    locked: 0,
    group: 0,
};
const SHIFT: Modifiers = Modifiers {
    depressed: 1,
    ..NONE
};

/// The surfaces shown: each with its client and its corner.
#[derive(Debug, Clone)]
struct Desktop(Vec<(SurfaceId, ClientId, Point)>);

impl Space for Desktop {
    fn under(&mut self, place: Point) -> Option<Target> {
        let inside = |from: f64, at: f64| (from..from + 100.0).contains(&at);
        let found = self
            .0
            .iter()
            .find(|(.., corner)| inside(corner.x, place.x) && inside(corner.y, place.y));
        found.map(|&(surface, client, origin)| Target {
            surface,
            client,
            origin,
        })
    }

    fn origin(&mut self, surface: SurfaceId) -> Option<Point> {
        let found = self.0.iter().find(|(id, ..)| *id == surface)?;
        Some(found.2)
    }

    fn window(&mut self, surface: SurfaceId) -> Option<SurfaceId> {
        Some(if [MENU, SUBMENU].contains(&surface) {
            A
        } else {
            surface
        })
    }
}

fn point(x: f64, y: f64) -> Point {
    Point { x, y }
}

/// A seat over the windows. Each call has the next serial, from 1.
#[derive(Clone)]
struct Stage {
    seat: Seat,
    desktop: Desktop,
    serial: u32,
}

impl Stage {
    fn new() -> Stage {
        Stage {
            seat: Seat::new(OWN, KeymapId(0)),
            desktop: Desktop(vec![
                (A, ONE, point(0.0, 0.0)),
                (B, ONE, point(100.0, 0.0)),
                (C, TWO, point(200.0, 0.0)),
            ]),
            serial: 0,
        }
    }

    /// One call to the seat: what it sends.
    fn call<R>(
        &mut self,
        call: impl FnOnce(&mut Seat, Stamp, &mut Desktop, &mut Vec<Event>) -> R,
    ) -> (R, Vec<Event>) {
        self.serial += 1;
        let stamp = Stamp {
            serial: self.serial,
            time: Duration::from_millis(u64::from(self.serial)),
        };
        let mut out = Vec::new();
        let answer = call(&mut self.seat, stamp, &mut self.desktop, &mut out);
        (answer, out)
    }

    fn go(&mut self, x: f64, y: f64) -> Vec<Event> {
        self.call(|seat, stamp, space, out| seat.move_pointer(point(x, y), stamp, space, out))
            .1
    }

    fn button_of(&mut self, device: Device, button: u32, pressed: bool) -> Vec<Event> {
        let (done, out) = self.call(|seat, stamp, space, out| {
            seat.button(device, button, pressed, stamp, space, out)
        });
        assert_eq!(done, Ok(()));
        out
    }

    fn press(&mut self) -> Vec<Event> {
        self.button_of(PERSON, LEFT, true)
    }

    fn release(&mut self) -> Vec<Event> {
        self.button_of(PERSON, LEFT, false)
    }

    fn focus(&mut self, surface: SurfaceId, client: ClientId) -> Vec<Event> {
        let wanted = Some(KeyboardTarget { surface, client });
        self.call(|seat, stamp, space, out| seat.set_keyboard(wanted, stamp, space, out))
            .1
    }

    fn key(&mut self, device: Device, keyboard: KeyboardId, key: u32, pressed: bool) -> Vec<Event> {
        self.key_with(device, keyboard, key, pressed, NONE)
    }

    fn key_with(
        &mut self,
        device: Device,
        keyboard: KeyboardId,
        key: u32,
        pressed: bool,
        modifiers: Modifiers,
    ) -> Vec<Event> {
        let input = KeyInput {
            device,
            keyboard,
            key,
            pressed,
        };
        let (done, out) =
            self.call(|seat, stamp, _, out| seat.key(input, || modifiers, stamp, out));
        assert_eq!(done, Ok(()));
        out
    }

    fn drag(&mut self, client: ClientId, serial: u32) -> (Result<(), DragRefusal>, Vec<Event>) {
        let request = DragRequest {
            drag: DragId(u64::from(serial)),
            client,
            serial,
        };
        self.call(|seat, stamp, space, out| seat.start_drag(request, stamp, space, out))
    }

    /// Shows `popup` of `A` on `parent`, and asks its grab.
    fn popup(
        &mut self,
        popup: SurfaceId,
        parent: SurfaceId,
        serial: u32,
    ) -> (Result<(), PopupRefusal>, Vec<Event>) {
        self.popup_that(false, popup, parent, serial)
    }

    /// [`Stage::popup`], where `A` is a bar, which takes no keyboard.
    fn popup_of_bar(
        &mut self,
        popup: SurfaceId,
        parent: SurfaceId,
        serial: u32,
    ) -> (Result<(), PopupRefusal>, Vec<Event>) {
        self.popup_that(true, popup, parent, serial)
    }

    fn popup_that(
        &mut self,
        borrows_keyboard: bool,
        popup: SurfaceId,
        parent: SurfaceId,
        serial: u32,
    ) -> (Result<(), PopupRefusal>, Vec<Event>) {
        let x = if popup == MENU { 0.0 } else { 100.0 };
        self.desktop.0.push((popup, ONE, point(x, 100.0)));
        let request = PopupRequest {
            popup,
            parent,
            root: A,
            borrows_keyboard,
            client: ONE,
            serial,
        };
        self.call(|seat, stamp, space, out| seat.grab_for_popup(request, stamp, space, out))
    }

    /// Puts finger `number` of the person's down, moves it or lifts it, in a frame of its own.
    fn put(&mut self, number: u32, x: f64, y: f64) -> Vec<Event> {
        let (done, out) = self.call(|seat, stamp, space, out| {
            let put = seat.finger_down(PERSON, number, point(x, y), stamp, space, out);
            seat.end_touch_frame(out);
            put
        });
        assert_eq!(done, Ok(()));
        out
    }

    fn slide(&mut self, number: u32, x: f64, y: f64) -> Vec<Event> {
        let (done, out) = self.call(|seat, stamp, space, out| {
            let moved = seat.finger_moves(PERSON, number, point(x, y), stamp, space, out);
            seat.end_touch_frame(out);
            moved
        });
        assert_eq!(done, Ok(()));
        out
    }

    fn lift(&mut self, number: u32) -> Vec<Event> {
        let (done, out) = self.call(|seat, stamp, _, out| {
            let lifted = seat.finger_up(PERSON, number, stamp, out);
            seat.end_touch_frame(out);
            lifted
        });
        assert_eq!(done, Ok(()));
        out
    }

    fn freeze(&mut self, client: ClientId) {
        self.seat.congested(client);
    }

    fn wake(&mut self, client: ClientId) -> Vec<Event> {
        self.call(|seat, stamp, _, out| seat.drained(client, stamp, out))
            .1
    }
}

/// Events in short: `"enter 1 50 50"`, so that a story reads as one.
fn told(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .map(|event| match event {
            Event::PointerEnter { surface, at, .. } => {
                format!("enter {} {} {}", surface.0, at.x, at.y)
            }
            Event::PointerLeave { surface, .. } => format!("leave {}", surface.0),
            Event::PointerMotion { at, .. } => format!("motion {} {}", at.x, at.y),
            Event::PointerButton {
                client, pressed, ..
            } => format!(
                "{} to {}",
                if *pressed { "press" } else { "release" },
                client.0
            ),
            Event::PointerScroll { scroll, .. } => format!("scroll {}", scroll.vertical.value),
            Event::PointerFrame { .. } => "frame".to_owned(),
            Event::TouchDown {
                surface, id, at, ..
            } => format!("finger {id} on {} {} {}", surface.0, at.x, at.y),
            Event::TouchMotion { id, at, .. } => format!("finger {id} at {} {}", at.x, at.y),
            Event::TouchUp { id, .. } => format!("finger {id} lifted"),
            Event::TouchFrame { client } => format!("touch frame of {}", client.0),
            Event::TouchCancel { client } => format!("touch cancelled for {}", client.0),
            Event::KeyboardEnter { surface, keys, .. } => {
                format!("keyboard enter {} {keys:?}", surface.0)
            }
            Event::KeyboardLeave { surface, .. } => format!("keyboard leave {}", surface.0),
            Event::Keymap(keymap) => format!("keymap {}", keymap.0),
            Event::Key { key, pressed, .. } => {
                format!("key {key} {}", if *pressed { "down" } else { "up" })
            }
            Event::Modifiers { modifiers, .. } => format!("modifiers {}", modifiers.depressed),
            Event::DismissPopups(popups) => {
                let popups: Vec<u64> = popups.iter().map(|popup| popup.0).collect();
                format!("dismiss {popups:?}")
            }
            Event::DragEnter { surface, at, .. } => {
                format!("drag enter {} {} {}", surface.0, at.x, at.y)
            }
            Event::DragMotion { at, .. } => format!("drag motion {} {}", at.x, at.y),
            Event::DragLeave { surface, .. } => format!("drag leave {}", surface.0),
            Event::DragDrop { surface, .. } => format!("drop {}", surface.0),
            Event::DragEnded { released, .. } => format!("drag ended {released}"),
        })
        .collect()
}

#[test]
fn the_pointer_enters_moves_and_leaves() {
    let mut stage = Stage::new();
    assert_eq!(told(&stage.go(10.0, 20.0)), ["enter 1 10 20", "frame"]);
    assert_eq!(told(&stage.go(11.0, 20.0)), ["motion 11 20", "frame"]);
    // A device that moves by less than a client sees is told all the same: a game counts on it.
    assert_eq!(told(&stage.go(11.0, 20.0)), ["motion 11 20", "frame"]);
    let crossed = stage.go(250.0, 20.0);
    assert_eq!(
        told(&crossed),
        ["leave 1", "frame", "enter 3 50 20", "frame"]
    );
    assert_eq!(told(&stage.go(500.0, 20.0)), ["leave 3", "frame"]);
    assert_eq!(told(&stage.go(501.0, 20.0)), [""; 0]);
}

#[test]
fn a_window_that_moves_under_a_pointer_at_rest_is_told_once() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    let look = |stage: &mut Stage| {
        stage
            .call(|seat, stamp, space, out| seat.look_again(stamp, space, out))
            .1
    };
    assert_eq!(told(&look(&mut stage)), [""; 0]);
    stage.desktop.0[0].2 = point(-10.0, 0.0);
    assert_eq!(told(&look(&mut stage)), ["motion 60 50", "frame"]);
    assert_eq!(told(&look(&mut stage)), [""; 0]);
}

#[test]
fn a_held_button_keeps_the_pointer_and_its_release_looks_again() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    assert_eq!(told(&stage.press()), ["press to 1", "frame"]);
    assert_eq!(told(&stage.go(250.0, 50.0)), ["motion 250 50", "frame"]);
    // A second button does not end the hold.
    stage.button_of(PERSON, RIGHT, true);
    assert_eq!(told(&stage.release()), ["release to 1", "frame"]);
    assert_eq!(
        told(&stage.button_of(PERSON, RIGHT, false)),
        [
            "release to 1",
            "frame",
            "leave 1",
            "frame",
            "enter 3 50 50",
            "frame"
        ]
    );
}

#[test]
fn a_window_moved_under_a_held_button_gives_the_place_in_it() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.press();
    stage.desktop.0[0].2 = point(400.0, 0.0);
    assert_eq!(told(&stage.go(51.0, 50.0)), ["motion -349 50", "frame"]);
}

#[test]
fn a_press_on_nothing_keeps_the_pointer_on_nothing() {
    let mut stage = Stage::new();
    stage.go(500.0, 50.0);
    assert_eq!(told(&stage.press()), [""; 0]);
    assert_eq!(told(&stage.go(50.0, 50.0)), [""; 0]);
    assert_eq!(told(&stage.release()), ["enter 1 50 50", "frame"]);
}

#[test]
fn a_button_of_two_devices_is_released_by_the_last() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.press();
    assert_eq!(told(&stage.button_of(AGENT, LEFT, true)), [""; 0]);
    assert_eq!(told(&stage.release()), [""; 0]);
    assert_eq!(stage.seat.buttons_of(AGENT), [LEFT]);
    assert_eq!(
        told(&stage.button_of(AGENT, LEFT, false)),
        ["release to 1", "frame"]
    );
}

#[test]
fn what_is_held_is_bounded_and_a_refusal_changes_nothing() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.focus(A, ONE);
    for number in 0..MAX_HELD_BUTTONS as u32 {
        stage.button_of(PERSON, number, true);
    }
    for number in 0..MAX_HELD_KEYS as u32 {
        stage.key(PERSON, OWN, number, true);
    }
    let before = stage.seat.clone();
    let button = |stage: &mut Stage, button, pressed| {
        stage
            .call(|seat, stamp, space, out| seat.button(PERSON, button, pressed, stamp, space, out))
    };
    assert_eq!(
        button(&mut stage, 99, true),
        (Err(Refusal::TooMany), vec![])
    );
    assert_eq!(
        button(&mut stage, 0, true),
        (Err(Refusal::HeldAlready), vec![])
    );
    assert_eq!(
        button(&mut stage, 99, false),
        (Err(Refusal::NotHeld), vec![])
    );
    let key = |stage: &mut Stage, keyboard, key, pressed| {
        let input = KeyInput {
            device: PERSON,
            keyboard,
            key,
            pressed,
        };
        let unread = || panic!("a refused key is not read");
        stage.call(|seat, stamp, _, out| seat.key(input, unread, stamp, out))
    };
    assert_eq!(
        key(&mut stage, OWN, 99, true),
        (Err(Refusal::TooMany), vec![])
    );
    assert_eq!(
        key(&mut stage, OWN, 0, true),
        (Err(Refusal::HeldAlready), vec![])
    );
    assert_eq!(
        key(&mut stage, OWN, 99, false),
        (Err(Refusal::NotHeld), vec![])
    );
    assert_eq!(
        key(&mut stage, VIRTUAL, 0, true),
        (Err(Refusal::NoKeyboard), vec![])
    );
    assert_eq!(stage.seat, before);
}

#[test]
fn each_press_remembers_who_made_it() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    let program = Device {
        origin: Origin::Client(TWO),
        number: 7,
    };
    for (device, button) in [(PERSON, 1), (AGENT, 2), (program, 3)] {
        stage.button_of(device, button, true);
        let (number, action) = stage.seat.action(stage.serial, ONE).expect("remembered");
        assert_eq!((action.origin, action.surface), (device.origin, A));
        assert_eq!((action.kind, action.pressed), (ActionKind::Button, true));
        assert_eq!(number, stage.seat.last_action());
        // It was sent to that client alone.
        assert_eq!(stage.seat.action(stage.serial, TWO), None);
    }
    stage.focus(A, ONE);
    for (device, key) in [(PERSON, 30), (AGENT, 31), (program, 32)] {
        for pressed in [true, false] {
            stage.key(device, OWN, key, pressed);
            let (_, action) = stage.seat.action(stage.serial, ONE).expect("remembered");
            assert_eq!((action.origin, action.surface), (device.origin, A));
            assert_eq!((action.kind, action.pressed), (ActionKind::Key, pressed));
        }
    }
}

#[test]
fn old_actions_are_forgotten() {
    let mut stage = Stage::new();
    stage.focus(A, ONE);
    stage.key(PERSON, OWN, 30, true);
    let first = stage.serial;
    for round in 1..MAX_ACTIONS {
        assert_eq!(
            stage.seat.action(first, ONE).map(|(number, _)| number),
            Some(1)
        );
        stage.key(PERSON, OWN, 30, round % 2 == 0);
    }
    stage.key(PERSON, OWN, 31, true);
    assert_eq!(stage.seat.action(first, ONE), None);
    assert_eq!(stage.seat.last_action(), MAX_ACTIONS as u64 + 1);
}

#[test]
fn two_seats_share_nothing() {
    let (mut person, mut agent) = (Stage::new(), Stage::new());
    person.go(50.0, 50.0);
    person.press();
    let before = person.seat.clone();
    agent.go(250.0, 50.0);
    agent.button_of(AGENT, LEFT, true);
    agent.focus(C, TWO);
    agent.key(AGENT, OWN, 30, true);
    assert_eq!(person.seat, before);
    assert_eq!(agent.seat.pointer_on().map(|on| on.surface), Some(C));
    assert_eq!(told(&person.release()), ["release to 1", "frame"]);
    assert_eq!(agent.seat.buttons().collect::<Vec<_>>(), [LEFT]);
}

#[test]
fn a_menu_takes_the_seat_and_a_press_elsewhere_gives_it_back() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.focus(A, ONE);
    // Opened at the press: the pointer goes on to the menu with the button held.
    stage.press();
    let (granted, events) = stage.popup(MENU, A, stage.serial);
    assert_eq!(granted, Ok(()));
    assert_eq!(
        told(&events),
        ["keyboard leave 1", "keyboard enter 4 []", "modifiers 0"]
    );
    assert_eq!(
        told(&stage.go(50.0, 150.0)),
        ["leave 1", "frame", "enter 4 50 50", "frame"]
    );
    assert_eq!(told(&stage.release()), ["release to 1", "frame"]);
    // Another client's window is as nothing under it.
    assert_eq!(told(&stage.go(250.0, 50.0)), ["leave 4", "frame"]);
    assert_eq!(
        told(&stage.press()),
        [
            "dismiss [4]",
            "keyboard leave 4",
            "keyboard enter 1 []",
            "modifiers 0",
            "enter 3 50 50",
            "frame",
            "press to 2",
            "frame"
        ]
    );
    // That press holds the pointer as any other.
    assert_eq!(told(&stage.go(50.0, 50.0)), ["motion -150 50", "frame"]);
}

#[test]
fn a_submenu_joins_its_menu_and_gives_the_keyboard_back() {
    let mut stage = Stage::new();
    stage.focus(A, ONE);
    let entered = stage.serial;
    // The `enter` of the window opens the menu, as a menu key does.
    assert_eq!(stage.popup(MENU, A, entered).0, Ok(()));
    assert_eq!(stage.popup(SUBMENU, MENU, stage.serial).0, Ok(()));
    assert_eq!(stage.seat.popups(), [MENU, SUBMENU]);
    let (_, events) =
        stage.call(|seat, stamp, space, out| seat.popup_closed(SUBMENU, stamp, space, out));
    assert_eq!(
        told(&events),
        ["keyboard leave 5", "keyboard enter 4 []", "modifiers 0"]
    );
    assert_eq!(
        told(&stage.focus(B, ONE)),
        [
            "dismiss [4]",
            "keyboard leave 4",
            "keyboard enter 2 []",
            "modifiers 0"
        ]
    );
}

#[test]
fn a_new_menu_on_the_window_ends_the_older() {
    let mut stage = Stage::new();
    stage.focus(A, ONE);
    stage.popup(MENU, A, stage.serial).0.expect("granted");
    let (granted, events) = stage.popup(SUBMENU, A, stage.serial);
    assert_eq!(granted, Ok(()));
    assert_eq!(
        told(&events),
        [
            "dismiss [4]",
            "keyboard leave 4",
            "keyboard enter 5 []",
            "modifiers 0"
        ]
    );
}

/// As programs do: the menu's window was entered, and all that it opens names that `enter`.
#[test]
fn a_menu_may_name_what_the_one_before_it_named() {
    for parent in [A, MENU] {
        let mut stage = Stage::new();
        stage.focus(A, ONE);
        let entered = stage.serial;
        assert_eq!(stage.popup(MENU, A, entered).0, Ok(()));
        let another = stage.popup(SUBMENU, parent, 1000).0;
        assert_eq!(another, Err(PopupRefusal::Serial));
        assert_eq!(stage.popup(SUBMENU, parent, entered).0, Ok(()));
        // Once they are closed, the window is entered anew.
        for popup in [SUBMENU, MENU] {
            stage.call(|seat, stamp, space, out| seat.popup_closed(popup, stamp, space, out));
        }
        assert_eq!(stage.popup(MENU, A, entered).0, Err(PopupRefusal::Serial));
    }
}

#[test]
fn a_popup_without_a_right_to_the_seat_is_refused() {
    let mut stage = Stage::new();
    stage.focus(A, ONE);
    let entered = stage.serial;
    assert_eq!(stage.popup(MENU, A, 1000).0, Err(PopupRefusal::Serial));
    let orphan = stage.popup(SUBMENU, MENU, entered).0;
    assert_eq!(orphan, Err(PopupRefusal::ParentWithoutGrab));

    // A release opens nothing: the press did, or not.
    stage.key(PERSON, OWN, 30, true);
    let pressed = stage.serial;
    stage.key(PERSON, OWN, 30, false);
    assert_eq!(
        stage.popup(MENU, A, stage.serial).0,
        Err(PopupRefusal::Serial)
    );
    // Nor does an old press once the keyboard is elsewhere.
    stage.focus(C, TWO);
    assert_eq!(stage.popup(MENU, A, pressed).0, Err(PopupRefusal::Serial));
    stage.focus(A, ONE);
    assert_eq!(stage.popup(MENU, A, pressed).0, Ok(()));

    // Under another popup, both go.
    assert_eq!(stage.popup(SUBMENU, MENU, stage.serial).0, Ok(()));
    let third = PopupRequest {
        popup: SurfaceId(9),
        parent: MENU,
        root: A,
        borrows_keyboard: false,
        client: ONE,
        serial: stage.serial,
    };
    let (refused, events) =
        stage.call(|seat, stamp, space, out| seat.grab_for_popup(third, stamp, space, out));
    assert_eq!(refused, Err(PopupRefusal::NotTopmost));
    assert_eq!(told(&events)[0], "dismiss [4, 5]");
}

#[test]
fn a_popup_that_asks_for_its_grab_again_loses_it() {
    let mut stage = Stage::new();
    stage.focus(A, ONE);
    assert_eq!(stage.popup(MENU, A, stage.serial).0, Ok(()));
    let (refused, events) = stage.popup(MENU, A, stage.serial);
    assert_eq!(refused, Err(PopupRefusal::NotTopmost));
    assert_eq!(told(&events)[0], "dismiss [4]");
    assert!(stage.seat.popups().is_empty());
}

#[test]
fn elsewhere_than_under_the_keyboard_the_last_button_pressed_alone_opens_a_menu() {
    let mut stage = Stage::new();
    stage.focus(C, TWO);
    stage.go(50.0, 50.0);
    stage.press();
    let first = stage.serial;
    stage.release();
    stage.press();
    let last = stage.serial;
    assert_eq!(stage.popup(MENU, A, first).0, Err(PopupRefusal::Serial));
    assert_eq!(stage.popup(MENU, A, last).0, Ok(()));
}

#[test]
fn a_press_that_another_followed_opens_no_menu_nor_does_one_on_another_window() {
    let mut stage = Stage::new();
    stage.focus(A, ONE);
    stage.key(PERSON, OWN, 30, true);
    let key = stage.serial;
    stage.key(PERSON, OWN, 31, true);
    assert_eq!(stage.popup(MENU, A, key).0, Err(PopupRefusal::Serial));

    // The keyboard is on a window of the client, and the press was on another of its windows.
    let other = SurfaceId(20);
    stage.desktop.0.push((other, ONE, point(500.0, 500.0)));
    stage.go(550.0, 550.0);
    stage.press();
    let elsewhere = stage.serial;
    assert_eq!(stage.popup(MENU, A, elsewhere).0, Err(PopupRefusal::Serial));
    stage.release();

    // A press on nothing comes after the one on the window.
    stage.go(50.0, 50.0);
    stage.press();
    let on_the_window = stage.serial;
    stage.release();
    stage.go(900.0, 900.0);
    stage.press();
    let old = stage.popup(MENU, A, on_the_window).0;
    assert_eq!(old, Err(PopupRefusal::Serial));
}

#[test]
fn a_press_on_a_menu_that_it_closes_opens_another() {
    let mut stage = Stage::new();
    stage.focus(A, ONE);
    stage.popup(MENU, A, stage.serial).0.expect("granted");
    stage.go(50.0, 150.0);
    assert_eq!(stage.seat.pointer_on().map(|on| on.surface), Some(MENU));
    stage.press();
    let pressed = stage.serial;
    stage.desktop.0.retain(|(surface, ..)| *surface != MENU);
    stage.call(|seat, stamp, space, out| seat.surface_gone(MENU, stamp, space, out));
    assert_eq!(stage.popup(SUBMENU, A, pressed).0, Ok(()));
}

/// A bar takes no keyboard, but its menu needs one: the menu borrows it, and gives it back.
#[test]
fn a_menu_of_a_bar_borrows_the_keyboard() {
    let mut stage = Stage::new();
    stage.focus(C, TWO);
    stage.go(50.0, 50.0);
    stage.press();
    let pressed = stage.serial;
    let (opened, events) = stage.popup_of_bar(MENU, A, pressed);
    assert_eq!(opened, Ok(()));
    let entered = ["keyboard leave 3", "keyboard enter 4 []", "modifiers 0"];
    assert_eq!(told(&events), entered);
    stage.release();

    // A key pressed in it opens another under it, which gives the keyboard back to it.
    stage.key(PERSON, OWN, 30, true);
    let key = stage.serial;
    assert_eq!(stage.popup_of_bar(SUBMENU, MENU, key).0, Ok(()));
    stage.key(PERSON, OWN, 30, false);
    let on = |stage: &Stage| stage.seat.keyboard_on().map(|on| on.surface);
    assert_eq!(on(&stage), Some(SUBMENU));
    for (closed, then) in [(SUBMENU, MENU), (MENU, C)] {
        stage.call(|seat, stamp, space, out| seat.popup_closed(closed, stamp, space, out));
        assert_eq!(on(&stage), Some(then));
    }

    // The keyboard asked elsewhere, it closes.
    stage.press();
    let pressed = stage.serial;
    assert_eq!(stage.popup_of_bar(MENU, A, pressed).0, Ok(()));
    stage.focus(C, TWO);
    assert_eq!(on(&stage), Some(MENU));
    let moved = [
        "dismiss [4]",
        "keyboard leave 4",
        "keyboard enter 2 []",
        "modifiers 0",
    ];
    assert_eq!(told(&stage.focus(B, ONE)), moved);
    stage.release();

    // Nor does an old press take it from who typed since.
    stage.press();
    let pressed = stage.serial;
    stage.release();
    stage.key(PERSON, OWN, 30, true);
    stage.key(PERSON, OWN, 30, false);
    let refused = stage.popup_of_bar(MENU, A, pressed).0;
    assert_eq!(refused, Err(PopupRefusal::Serial));
    assert_eq!(on(&stage), Some(B));

    // The window that lent it goes: the menu keeps it, and gives it back to none.
    stage.focus(C, TWO);
    stage.press();
    let pressed = stage.serial;
    assert_eq!(stage.popup_of_bar(MENU, A, pressed).0, Ok(()));
    stage.call(|seat, stamp, space, out| seat.surface_gone(C, stamp, space, out));
    assert_eq!(on(&stage), Some(MENU));
    stage.call(|seat, stamp, space, out| seat.popup_closed(MENU, stamp, space, out));
    assert_eq!(on(&stage), None);
}

#[test]
fn a_window_that_goes_dismisses_its_menus() {
    let mut stage = Stage::new();
    stage.focus(A, ONE);
    stage.popup(MENU, A, stage.serial).0.expect("granted");
    stage.desktop.0.remove(0);
    let (_, events) = stage.call(|seat, stamp, space, out| seat.surface_gone(A, stamp, space, out));
    assert_eq!(told(&events), ["dismiss [4]", "keyboard leave 4"]);
    assert_eq!(stage.seat.popups(), []);
}

/// Pressed on the window, a button opens a menu that lets the pointer go, the button still held.
#[test]
fn a_menu_opened_by_a_button_still_held_frees_the_pointer() {
    let mut stage = Stage::new();
    stage.focus(A, ONE);
    stage.go(50.0, 50.0);
    stage.press();
    stage.popup(MENU, A, stage.serial).0.expect("granted");
    assert_eq!(
        told(&stage.go(50.0, 150.0)),
        ["leave 1", "frame", "enter 4 50 50", "frame"]
    );
    // On its client's surfaces alone, until it closes.
    assert_eq!(told(&stage.go(250.0, 50.0)), ["leave 4", "frame"]);
    let (_, events) =
        stage.call(|seat, stamp, space, out| seat.popup_closed(MENU, stamp, space, out));
    assert_eq!(
        told(&events)[..2],
        ["keyboard leave 4", "keyboard enter 1 []"]
    );
    assert_eq!(stage.seat.pointer_on().map(|on| on.surface), Some(C));
}

#[test]
fn a_drag_takes_the_pointer_until_its_drop() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.press();
    let (started, events) = stage.drag(ONE, stage.serial);
    assert_eq!(started, Ok(()));
    assert_eq!(told(&events), ["leave 1", "frame", "drag enter 1 50 50"]);
    assert_eq!(told(&stage.go(60.0, 50.0)), ["drag motion 60 50"]);
    assert_eq!(
        told(&stage.go(250.0, 50.0)),
        ["drag leave 1", "drag enter 3 50 50"]
    );
    assert_eq!(
        told(&stage.release()),
        [
            "drop 3",
            "drag leave 3",
            "drag ended true",
            "enter 3 50 50",
            "frame"
        ]
    );
}

#[test]
fn a_drag_needs_a_button_held_whose_press_its_client_was_sent() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.press();
    let press = stage.serial;
    assert_eq!(stage.drag(TWO, press).0, Err(DragRefusal));
    assert_eq!(stage.drag(ONE, press + 1).0, Err(DragRefusal));
    stage.release();
    assert_eq!(stage.drag(ONE, press).0, Err(DragRefusal));
}

#[test]
fn a_drag_starts_from_the_first_button_held_alone() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.press();
    let first = stage.serial;
    stage.button_of(PERSON, RIGHT, true);
    let second = stage.serial;
    assert_eq!(stage.drag(ONE, second).0, Err(DragRefusal));
    let mut released = stage.clone();
    assert_eq!(stage.drag(ONE, first).0, Ok(()));

    // Once it is released, the other takes nothing over.
    released.release();
    for serial in [first, second] {
        assert_eq!(released.drag(ONE, serial).0, Err(DragRefusal));
    }
}

#[test]
fn a_drag_from_a_second_button_pressed_on_the_menu_of_the_first_never_starts() {
    let mut stage = Stage::new();
    stage.focus(A, ONE);
    stage.go(50.0, 50.0);
    stage.button_of(PERSON, RIGHT, true);
    stage.popup(MENU, A, stage.serial).0.expect("granted");
    stage.go(50.0, 150.0);
    stage.press();
    assert_eq!(stage.drag(ONE, stage.serial).0, Err(DragRefusal));
    assert_eq!(stage.seat.popups(), [MENU]);
}

#[test]
fn a_press_that_takes_the_pointer_over_is_the_one_that_a_drag_names() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.press();
    let first = stage.serial;
    assert_eq!(stage.drag(ONE, first).0, Ok(()));
    let drag = stage.seat.drag().expect("the drag");
    stage.call(|seat, stamp, space, out| seat.cancel_drag(drag, stamp, space, out));
    // The first is held still.
    stage.button_of(PERSON, RIGHT, true);
    let second = stage.serial;
    assert_eq!(stage.drag(ONE, first).0, Err(DragRefusal));
    assert_eq!(stage.drag(ONE, second).0, Ok(()));
}

#[test]
fn a_drag_cancelled_gives_the_pointer_back_and_the_next_waits_for_a_motion() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.press();
    let press = stage.serial;
    stage.drag(ONE, press).0.expect("started");
    let (_, events) = stage.call(|seat, stamp, space, out| {
        seat.cancel_drag(DragId(u64::from(press)), stamp, space, out);
    });
    assert_eq!(
        told(&events),
        ["drag leave 1", "drag ended false", "enter 1 50 50", "frame"]
    );
    let (started, events) = stage.drag(ONE, press);
    assert_eq!(started, Ok(()));
    assert_eq!(told(&events), ["leave 1", "frame"]);
    assert_eq!(told(&stage.go(50.0, 50.0)), ["drag enter 1 50 50"]);
}

#[test]
fn a_button_held_when_all_grabs_end_is_released_to_nobody() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.press();
    let press = stage.serial;
    // The session is locked: only another client's surface is found from now on.
    stage.desktop.0 = vec![(C, TWO, point(0.0, 0.0))];
    let (_, events) = stage.call(|seat, stamp, space, out| seat.end_grabs(stamp, space, out));
    assert_eq!(
        told(&events),
        ["leave 1", "frame", "enter 3 50 50", "frame"]
    );
    assert_eq!(stage.drag(ONE, press).0, Err(DragRefusal));
    assert_eq!(told(&stage.release()), [""; 0]);
    // The next press is the other client's.
    assert_eq!(stage.press().len(), 2);
}

#[test]
fn a_drag_ends_without_a_drop_when_all_grabs_end() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.press();
    stage.drag(ONE, stage.serial).0.expect("started");
    stage.go(250.0, 50.0);
    stage.desktop.0.clear();
    let (_, events) = stage.call(|seat, stamp, space, out| seat.end_grabs(stamp, space, out));
    assert_eq!(told(&events), ["drag leave 3", "drag ended false"]);
    assert_eq!(told(&stage.release()), [""; 0]);
}

#[test]
fn menus_are_dismissed_when_all_grabs_end_and_give_the_keyboard_back() {
    let mut stage = Stage::new();
    stage.focus(A, ONE);
    stage.go(50.0, 50.0);
    stage.press();
    let press = stage.serial;
    stage.popup(MENU, A, press).0.expect("granted");
    stage.release();
    let (_, events) = stage.call(|seat, stamp, space, out| seat.end_grabs(stamp, space, out));
    assert!(events.contains(&Event::DismissPopups(vec![MENU])));
    assert_eq!(stage.seat.popups(), []);
    assert_eq!(stage.seat.keyboard_on().map(|on| on.surface), Some(A));
    // The press that opened it opens no other.
    assert_eq!(stage.popup(SUBMENU, A, press).0, Err(PopupRefusal::Serial));
}

#[test]
fn a_drag_out_of_a_menu_leaves_the_menu_open() {
    let mut stage = Stage::new();
    stage.focus(A, ONE);
    stage.popup(MENU, A, stage.serial).0.expect("granted");
    stage.go(50.0, 150.0);
    stage.press();
    stage.drag(ONE, stage.serial).0.expect("started");
    // It goes over any client's window, where the pointer alone could not.
    assert_eq!(
        told(&stage.go(250.0, 50.0)),
        ["drag leave 4", "drag enter 3 50 50"]
    );
    assert_eq!(
        told(&stage.release()),
        ["drop 3", "drag leave 3", "drag ended true"]
    );
    assert_eq!(stage.seat.popups(), [MENU]);
}

#[test]
fn the_keyboard_lists_the_keys_held_at_its_enter() {
    let mut stage = Stage::new();
    stage.key_with(PERSON, OWN, 42, true, SHIFT);
    stage.key_with(PERSON, OWN, 30, true, SHIFT);
    assert_eq!(
        told(&stage.focus(A, ONE)),
        ["keyboard enter 1 [42, 30]", "modifiers 1"]
    );
    // Two devices hold it: one key for the client.
    assert_eq!(told(&stage.key_with(AGENT, OWN, 30, true, SHIFT)), [""; 0]);
    assert_eq!(
        told(&stage.key_with(PERSON, OWN, 30, false, SHIFT)),
        [""; 0]
    );
    assert_eq!(stage.seat.keys_of(AGENT), [(OWN, 30)]);
    assert_eq!(
        told(&stage.key(PERSON, OWN, 42, false)),
        ["key 42 up", "modifiers 0"]
    );
}

#[test]
fn a_keyboard_of_another_keymap_takes_over_at_its_press() {
    let mut stage = Stage::new();
    stage.focus(A, ONE);
    stage.seat.add_keyboard(VIRTUAL, KeymapId(1));
    // With nothing held, the clients take the keymap in place.
    assert_eq!(
        told(&stage.key(AGENT, VIRTUAL, 30, true)),
        ["keymap 1", "modifiers 0", "key 30 down"]
    );
    // With a key held, the window is entered again: that key's release would never come.
    assert_eq!(
        told(&stage.key(PERSON, OWN, 16, true)),
        [
            "keyboard leave 1",
            "keymap 0",
            "keyboard enter 1 []",
            "modifiers 0",
            "key 16 down"
        ]
    );
    // Its release says nothing to a client that holds it no more.
    assert_eq!(told(&stage.key(AGENT, VIRTUAL, 30, false)), [""; 0]);
    let (_, events) = stage.call(|seat, stamp, _, out| seat.remove_keyboard(VIRTUAL, stamp, out));
    assert_eq!(told(&events), [""; 0]);
}

#[test]
fn modifiers_set_put_a_keyboard_in_use_and_none_do_not() {
    let mut stage = Stage::new();
    stage.focus(A, ONE);
    stage.seat.add_keyboard(VIRTUAL, KeymapId(1));
    let set = |stage: &mut Stage, modifiers| {
        let (set, events) =
            stage.call(|seat, stamp, _, out| seat.set_modifiers(VIRTUAL, modifiers, stamp, out));
        assert_eq!(set, Ok(()));
        told(&events)
    };
    assert_eq!(set(&mut stage, SHIFT), ["keymap 1", "modifiers 1"]);
    assert_eq!(set(&mut stage, SHIFT), [""; 0]);
    // Set again once another took over, they put it in use again.
    stage.key(PERSON, OWN, 30, true);
    stage.key(PERSON, OWN, 30, false);
    assert_eq!(set(&mut stage, SHIFT), ["keymap 1", "modifiers 1"]);
    stage.key(PERSON, OWN, 30, true);
    assert_eq!(set(&mut stage, NONE), [""; 0]);
    assert_eq!(stage.seat.keyboard(), OWN);
    // Latched or locked, they do as well.
    for modifiers in [
        Modifiers { latched: 1, ..NONE },
        Modifiers { locked: 1, ..NONE },
    ] {
        stage.key(PERSON, OWN, 48, true);
        stage.key(PERSON, OWN, 48, false);
        set(&mut stage, modifiers);
        assert_eq!(stage.seat.keyboard(), VIRTUAL);
    }
}

#[test]
fn a_key_that_another_device_holds_on_a_keyboard_left_puts_it_in_use() {
    let mut stage = Stage::new();
    stage.focus(A, ONE);
    stage.seat.add_keyboard(VIRTUAL, KeymapId(1));
    stage.key(PERSON, VIRTUAL, 30, true);
    // The client is told that it is up.
    stage.key(PERSON, OWN, 48, true);
    stage.key(PERSON, OWN, 48, false);
    let events = stage.key(AGENT, VIRTUAL, 30, true);
    assert_eq!(
        told(&events),
        [
            "keyboard leave 1",
            "keymap 1",
            "keyboard enter 1 [30]",
            "modifiers 0"
        ]
    );
}

#[test]
fn a_surface_that_goes_is_left_by_the_keyboard_alone() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.focus(A, ONE);
    stage.press();
    stage.desktop.0.remove(0);
    let (_, events) = stage.call(|seat, stamp, space, out| seat.surface_gone(A, stamp, space, out));
    assert_eq!(told(&events), ["keyboard leave 1"]);
    // The press was on it: it keeps the pointer from nothing more, and nobody hears its release.
    assert_eq!(told(&stage.go(250.0, 50.0)), ["enter 3 50 50", "frame"]);
    assert_eq!(told(&stage.release()), [""; 0]);
}

#[test]
fn a_drag_ends_with_the_window_it_started_from() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.press();
    stage.drag(ONE, stage.serial).0.expect("started");
    stage.go(250.0, 50.0);
    stage.desktop.0.remove(0);
    let (_, events) = stage.call(|seat, stamp, space, out| seat.surface_gone(A, stamp, space, out));
    assert_eq!(
        told(&events),
        ["drag leave 3", "drag ended false", "enter 3 50 50", "frame"]
    );
}

#[test]
fn a_client_that_goes_is_told_nothing_more() {
    let mut stage = Stage::new();
    stage.go(150.0, 50.0);
    stage.focus(A, ONE);
    stage.popup(MENU, A, stage.serial).0.expect("granted");
    stage.press();
    stage.freeze(ONE);
    stage.desktop.0.retain(|(_, client, _)| *client != ONE);
    let (_, events) =
        stage.call(|seat, stamp, space, out| seat.client_gone(ONE, stamp, space, out));
    assert_eq!(told(&events), [""; 0]);
    assert_eq!(told(&stage.go(250.0, 50.0)), ["enter 3 50 50", "frame"]);
    // The release of a press that nobody has is nobody's.
    assert_eq!(told(&stage.release()), [""; 0]);
}

/// A scroll down of `value`.
fn scroll(source: ScrollSource, value: f64) -> Scroll {
    Scroll {
        source: Some(source),
        vertical: AxisScroll {
            value,
            ..AxisScroll::default()
        },
        ..Scroll::default()
    }
}

#[test]
fn a_frozen_client_is_owed_where_things_are_not_how_they_got_there() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.freeze(ONE);
    for step in 0..80_000 {
        let across = f64::from(step % 200);
        assert_eq!(stage.go(across, 50.0), []);
    }
    assert_eq!(stage.go(20.0, 30.0), []);
    for _ in 0..100 {
        for source in [ScrollSource::Wheel, ScrollSource::Finger] {
            let (_, events) =
                stage.call(|seat, stamp, _, out| seat.scroll(scroll(source, 1.5), stamp, out));
            assert_eq!(events, []);
        }
    }
    assert_eq!(
        told(&stage.wake(ONE)),
        [
            "motion 20 30",
            "frame",
            "scroll 150",
            "frame",
            "scroll 150",
            "frame"
        ]
    );
    assert_eq!(told(&stage.go(21.0, 30.0)), ["motion 21 30", "frame"]);
}

#[test]
fn a_frozen_client_is_told_where_before_each_button() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.freeze(ONE);
    stage.go(150.0, 10.0);
    assert_eq!(
        told(&stage.press()),
        [
            "leave 1",
            "frame",
            "enter 2 50 10",
            "frame",
            "press to 1",
            "frame"
        ]
    );
    stage.go(160.0, 10.0);
    assert_eq!(
        told(&stage.release()),
        ["motion 60 10", "frame", "release to 1", "frame"]
    );
    // Another client, which reads, does not wait for it.
    assert_eq!(told(&stage.go(250.0, 10.0)), ["enter 3 50 10", "frame"]);
    assert_eq!(told(&stage.wake(ONE)), ["leave 2", "frame"]);
}

#[test]
fn a_drag_over_a_frozen_client_is_told_at_its_drop() {
    let mut stage = Stage::new();
    stage.freeze(TWO);
    stage.go(50.0, 50.0);
    stage.press();
    stage.drag(ONE, stage.serial).0.expect("started");
    assert_eq!(told(&stage.go(210.0, 50.0)), ["drag leave 1"]);
    assert_eq!(stage.go(220.0, 50.0), []);
    assert_eq!(
        told(&stage.release()),
        [
            "drag enter 3 20 50",
            "drop 3",
            "drag leave 3",
            "drag ended true"
        ]
    );
    assert_eq!(told(&stage.wake(TWO)), ["enter 3 20 50", "frame"]);
}

#[test]
fn a_frozen_client_whose_button_a_drag_took_is_told_that_the_pointer_left() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.press();
    let press = stage.serial;
    stage.freeze(ONE);
    stage.drag(ONE, press).0.expect("started");
    stage.call(|seat, stamp, space, out| {
        seat.cancel_drag(DragId(u64::from(press)), stamp, space, out);
    });
    assert_eq!(stage.release(), []);
    // What it scrolled since is of the visit it is about to be told of.
    let (_, events) = stage
        .call(|seat, stamp, _, out| seat.scroll(scroll(ScrollSource::Wheel, 15.0), stamp, out));
    assert_eq!(events, []);
    // The pointer is where the client knows it, but no release would ever come.
    assert_eq!(
        told(&stage.wake(ONE)),
        [
            "leave 1",
            "frame",
            "enter 1 50 50",
            "frame",
            "scroll 15",
            "frame"
        ]
    );
}

#[test]
fn a_client_already_told_of_a_leave_is_owed_none_for_the_same_press() {
    // A press opens a menu, whose grab lets the pointer go elsewhere, the button still held.
    let left_and_back = || {
        let mut stage = Stage::new();
        stage.focus(A, ONE);
        stage.go(50.0, 50.0);
        stage.press();
        let press = stage.serial;
        stage.popup(MENU, A, press).0.expect("granted");
        assert_eq!(told(&stage.go(250.0, 50.0)), ["leave 1", "frame"]);
        stage.go(50.0, 50.0);
        stage.freeze(ONE);
        (stage, press)
    };

    let (mut stage, _) = left_and_back();
    stage.go(250.0, 50.0);
    stage.release();
    stage.go(50.0, 50.0);
    assert_eq!(told(&stage.wake(ONE)), Vec::<String>::new());

    let (mut stage, press) = left_and_back();
    stage.drag(ONE, press).0.expect("started");
    stage.call(|seat, stamp, space, out| {
        seat.cancel_drag(DragId(u64::from(press)), stamp, space, out);
    });
    stage.release();
    stage.go(50.0, 50.0);
    assert_eq!(told(&stage.wake(ONE)), Vec::<String>::new());
}

#[test]
fn a_scroll_of_an_earlier_visit_is_not_told_with_the_next() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.freeze(ONE);
    stage.go(150.0, 50.0);
    stage.call(|seat, stamp, _, out| seat.scroll(scroll(ScrollSource::Wheel, 15.0), stamp, out));
    stage.go(250.0, 50.0);
    stage.go(150.0, 50.0);
    assert_eq!(
        told(&stage.wake(ONE)),
        ["leave 1", "frame", "enter 2 50 50", "frame"]
    );
}

/// A frozen client that scrolled by `scrolls`: what it is told of them as it reads again.
fn owed(scrolls: &[Scroll]) -> Vec<Scroll> {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.freeze(ONE);
    for scroll in scrolls {
        stage.call(|seat, stamp, _, out| seat.scroll(*scroll, stamp, out));
    }
    let events = stage.wake(ONE);
    let frames = events
        .iter()
        .filter(|event| matches!(event, Event::PointerFrame { .. }));
    let frames = frames.count();
    let told: Vec<Scroll> = events
        .iter()
        .filter_map(|event| match event {
            Event::PointerScroll { scroll, .. } => Some(*scroll),
            _ => None,
        })
        .collect();
    assert_eq!(frames, told.len(), "a frame for each: {events:?}");
    told
}

/// A frame that moves an axis and stops it would read as one axis stopping while the other goes on.
#[test]
fn the_end_of_a_scroll_reaches_a_client_that_was_frozen() {
    let stop = AxisScroll {
        stop: true,
        ..AxisScroll::default()
    };
    let lifted = Scroll {
        vertical: stop,
        ..scroll(ScrollSource::Finger, 0.0)
    };
    let moved = |value| scroll(ScrollSource::Finger, value);
    assert_eq!(owed(&[moved(10.0), lifted]), [moved(10.0), lifted]);
    // Fingers back on the touchpad: the scroll goes on.
    assert_eq!(owed(&[moved(10.0), lifted, moved(10.0)]), [moved(20.0)]);
    // One axis ends as the other goes on.
    let both = Scroll {
        horizontal: stop,
        ..moved(10.0)
    };
    assert_eq!(owed(&[both]), [both]);
}

#[test]
fn what_a_frozen_client_scrolled_adds_up_on_each_axis() {
    let wheel = |value: f64, steps_120, inverted| {
        let along = AxisScroll {
            value,
            steps_120,
            stop: false,
            inverted,
        };
        Scroll {
            source: Some(ScrollSource::Wheel),
            horizontal: along,
            vertical: along,
        }
    };
    let scrolls = [wheel(15.0, 120, false), wheel(30.0, 240, true)];
    assert_eq!(owed(&scrolls), [wheel(45.0, 360, true)]);
    // The end of one turned over is turned over too.
    let mut ends = wheel(15.0, 120, true);
    (ends.horizontal.stop, ends.vertical.stop) = (true, true);
    let told = owed(&[ends]);
    assert_eq!(told.len(), 2);
    assert!(told.iter().all(|scroll| scroll.vertical.inverted));
    // There and back is nothing to tell.
    assert_eq!(
        owed(&[wheel(15.0, 120, false), wheel(-15.0, -120, false)]),
        []
    );
}

#[test]
fn a_new_pointer_is_told_what_its_client_was() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.freeze(ONE);
    stage.go(150.0, 50.0);
    let known = On {
        surface: A,
        client: ONE,
        at: point(50.0, 50.0),
    };
    assert_eq!(stage.seat.told_pointer(ONE), Some(known));
    assert_eq!(stage.seat.told_pointer(TWO), None);
}

#[test]
fn a_new_keyboard_is_told_the_serial_of_the_enter() {
    let mut stage = Stage::new();
    assert_eq!(stage.seat.entered_with(), None);
    stage.focus(A, ONE);
    assert_eq!(stage.seat.entered_with(), Some(stage.serial));
    stage.call(|seat, stamp, space, out| seat.client_gone(ONE, stamp, space, out));
    assert_eq!(stage.seat.entered_with(), None);
}

#[test]
fn a_finger_stays_with_the_surface_it_was_put_on() {
    let mut stage = Stage::new();
    stage.go(250.0, 50.0);
    let frame = "touch frame of 1";
    assert_eq!(
        told(&stage.put(3, 50.0, 60.0)),
        ["finger 0 on 1 50 60", frame]
    );
    assert_eq!(
        told(&stage.slide(3, 250.0, 60.0)),
        ["finger 0 at 250 60", frame]
    );
    assert!(stage.slide(3, 250.0, 60.0).is_empty(), "it did not move");
    // Its window moves under it: the next motion tells the place in it.
    stage.desktop.0[0].2 = point(10.0, 0.0);
    assert_eq!(
        told(&stage.slide(3, 251.0, 60.0)),
        ["finger 0 at 241 60", frame]
    );
    assert_eq!(told(&stage.lift(3)), ["finger 0 lifted", frame]);
    assert_eq!(stage.seat.fingers().count(), 0);
    // The pointer never moved.
    assert_eq!(stage.seat.pointer_on().map(|on| on.surface), Some(C));
}

#[test]
fn a_finger_on_nothing_tells_nobody() {
    let mut stage = Stage::new();
    assert!(stage.put(0, 900.0, 900.0).is_empty());
    assert!(
        stage.slide(0, 50.0, 50.0).is_empty(),
        "nor once over a window"
    );
    assert!(stage.lift(0).is_empty());
}

#[test]
fn fingers_that_move_at_once_are_told_in_one_frame_for_each_client() {
    let mut stage = Stage::new();
    stage.put(0, 10.0, 10.0);
    assert_eq!(told(&stage.put(1, 20.0, 20.0))[0], "finger 1 on 1 20 20");
    assert_eq!(told(&stage.put(2, 210.0, 10.0))[0], "finger 2 on 3 10 10");
    let (_, events) = stage.call(|seat, stamp, space, out| {
        for (number, x) in [(0, 15.0), (1, 25.0), (2, 215.0)] {
            seat.finger_moves(PERSON, number, point(x, 10.0), stamp, space, out)
                .expect("it is down");
        }
        seat.end_touch_frame(out);
    });
    assert_eq!(
        told(&events),
        [
            "finger 0 at 15 10",
            "finger 1 at 25 10",
            "finger 2 at 15 10",
            "touch frame of 1",
            "touch frame of 2"
        ]
    );
    // A name is free once its finger is lifted.
    stage.lift(0);
    assert_eq!(told(&stage.put(7, 30.0, 30.0))[0], "finger 0 on 1 30 30");
}

#[test]
fn a_finger_is_put_once_and_fingers_are_bounded() {
    let mut stage = Stage::new();
    stage.put(0, 10.0, 10.0);
    let mut put = |number| {
        let place = point(10.0, 10.0);
        stage
            .call(|seat, stamp, space, out| {
                seat.finger_down(PERSON, number, place, stamp, space, out)
            })
            .0
    };
    assert_eq!(put(0), Err(Refusal::HeldAlready));
    for number in 1..MAX_FINGERS as u32 {
        assert_eq!(put(number), Ok(()));
    }
    assert_eq!(put(100), Err(Refusal::TooMany));
    let (moved, events) = stage.call(|seat, stamp, space, out| {
        seat.finger_moves(PERSON, 100, point(0.0, 0.0), stamp, space, out)
    });
    assert_eq!((moved, events), (Err(Refusal::NotHeld), Vec::new()));
    // Another device's finger of the same number is another finger.
    let (lifted, _) = stage.call(|seat, stamp, _, out| seat.finger_up(AGENT, 0, stamp, out));
    assert_eq!(lifted, Err(Refusal::NotHeld));
}

#[test]
fn a_finger_put_down_opens_a_menu_and_one_elsewhere_dismisses_it() {
    let mut stage = Stage::new();
    stage.put(0, 50.0, 50.0);
    let pressed = stage.serial;
    let (number, action) = stage.seat.action(pressed, ONE).expect("remembered");
    assert_eq!((action.kind, action.pressed), (ActionKind::Touch, true));
    assert_eq!(number, stage.seat.last_action());
    stage.lift(0);
    let lifted = stage.serial;
    assert_eq!(stage.popup(MENU, A, lifted).0, Err(PopupRefusal::Serial));
    stage.desktop.0.pop();
    assert_eq!(stage.popup(MENU, A, pressed).0, Ok(()));

    // On its client's surfaces, it stays.
    assert_eq!(told(&stage.put(0, 50.0, 150.0))[0], "finger 0 on 4 50 50");
    stage.lift(0);
    stage.put(0, 150.0, 50.0);
    stage.lift(0);
    assert_eq!(stage.seat.popups(), [MENU]);
    let events = told(&stage.put(0, 250.0, 50.0));
    assert_eq!(events[0], "dismiss [4]");
    assert_eq!(
        events[events.len() - 2..],
        ["finger 0 on 3 50 50", "touch frame of 2"]
    );
}

#[test]
fn a_finger_starts_no_drag() {
    let mut stage = Stage::new();
    stage.put(0, 50.0, 50.0);
    assert_eq!(stage.drag(ONE, stage.serial).0, Err(DragRefusal));
}

#[test]
fn a_surface_that_goes_lifts_the_fingers_on_it() {
    let mut stage = Stage::new();
    stage.put(0, 50.0, 50.0);
    stage.put(1, 150.0, 50.0);
    stage.desktop.0.remove(0);
    let (_, events) = stage.call(|seat, stamp, space, out| seat.surface_gone(A, stamp, space, out));
    assert_eq!(told(&events), ["finger 0 lifted", "touch frame of 1"]);
    // It is down still, on nothing, and the other goes on.
    assert!(stage.slide(0, 60.0, 50.0).is_empty());
    assert!(stage.lift(0).is_empty());
    assert_eq!(told(&stage.slide(1, 151.0, 50.0))[0], "finger 1 at 51 50");
}

#[test]
fn a_touch_cancelled_takes_every_finger_from_its_client_alone() {
    let mut stage = Stage::new();
    stage.put(0, 50.0, 50.0);
    stage.put(1, 250.0, 50.0);
    let another = |seat: &mut Seat, stamp, space: &mut Desktop, out: &mut Vec<Event>| {
        seat.finger_down(AGENT, 0, point(150.0, 50.0), stamp, space, out)
    };
    assert_eq!(stage.call(another).0, Ok(()));
    stage.lift(1);
    let (_, events) = stage.call(|seat, _, _, out| {
        seat.cancel_touch(PERSON, out);
        seat.end_touch_frame(out);
    });
    assert_eq!(told(&events), ["touch cancelled for 1"]);
    // The other device's is down until it is lifted, and touches nothing.
    let down: Vec<_> = stage.seat.fingers().map(|it| (it.device, it.on)).collect();
    assert_eq!(down, [(AGENT, None)]);
}

#[test]
fn fingers_down_when_all_grabs_end_touch_nothing_until_they_are_lifted() {
    let mut stage = Stage::new();
    stage.go(50.0, 50.0);
    stage.put(0, 50.0, 50.0);
    let pressed = stage.serial;
    let (_, events) = stage.call(|seat, stamp, space, out| seat.end_grabs(stamp, space, out));
    assert_eq!(told(&events), ["touch cancelled for 1"]);
    assert!(stage.slide(0, 60.0, 50.0).is_empty());
    assert!(stage.lift(0).is_empty());
    assert_eq!(stage.popup(MENU, A, pressed).0, Err(PopupRefusal::Serial));
    assert_eq!(told(&stage.put(0, 50.0, 50.0))[0], "finger 0 on 1 50 50");
}

#[test]
fn a_frozen_client_is_owed_where_its_fingers_are() {
    let mut stage = Stage::new();
    stage.put(0, 10.0, 10.0);
    stage.put(1, 20.0, 20.0);
    stage.freeze(ONE);
    for x in 11..50 {
        assert!(stage.slide(0, f64::from(x), 10.0).is_empty());
    }
    // What it is told, a finger lifted, comes after where they are.
    assert_eq!(
        told(&stage.lift(1)),
        ["finger 0 at 49 10", "finger 1 lifted", "touch frame of 1"]
    );
    stage.slide(0, 60.0, 10.0);
    stage.slide(0, 70.0, 10.0);
    assert_eq!(
        told(&stage.wake(ONE)),
        ["finger 0 at 70 10", "touch frame of 1"]
    );
}

#[test]
fn a_client_that_goes_is_told_nothing_of_the_fingers_on_it() {
    let mut stage = Stage::new();
    stage.put(0, 50.0, 50.0);
    stage.desktop.0.retain(|(_, client, _)| *client != ONE);
    let (_, events) =
        stage.call(|seat, stamp, space, out| seat.client_gone(ONE, stamp, space, out));
    assert!(events.is_empty());
    assert!(stage.lift(0).is_empty());
}
