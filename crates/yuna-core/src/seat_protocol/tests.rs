//! What each version of the seat's objects is told, on a list in place of the wire.

use std::os::fd::BorrowedFd;

use rustix::fs::{SealFlags, fcntl_get_seals};
use yuna_types::SurfaceId;
use yuna_wayland::seat::TouchEvent;

use super::*;

const CLIENT: ClientId = ClientId(1);
const SURFACE: SurfaceId = SurfaceId(1);

/// What is sent, a line for each event: the object's number, then the event.
#[derive(Default)]
struct Told(Vec<String>);

impl Told {
    fn add(&mut self, object: &ObjectId, line: String) {
        let of = (0..100).find(|&number| *object == self::object(number));
        self.0
            .push(format!("{} {line}", of.expect("an object of the test")));
    }

    fn take(&mut self) -> Vec<String> {
        std::mem::take(&mut self.0)
    }
}

/// Whether every client reads this file, which none may then change.
fn is_shared(file: BorrowedFd<'_>) -> bool {
    fcntl_get_seals(file).is_ok_and(|seals| seals.contains(SealFlags::WRITE))
}

impl SeatOutbox for Told {
    fn seat_event(&mut self, object: &ObjectId, event: SeatEvent<'_>) {
        self.add(object, format!("{event:?}"));
    }

    fn pointer_event(&mut self, object: &ObjectId, event: PointerEvent<'_>) {
        let line = match event {
            PointerEvent::Enter { at, .. } => format!("enter {at:?}"),
            PointerEvent::Leave { .. } => "leave".to_owned(),
            PointerEvent::Motion { at, .. } => format!("motion {at:?}"),
            PointerEvent::Frame => "frame".to_owned(),
            PointerEvent::Axis { axis, value, .. } => format!("{axis:?} {value}"),
            PointerEvent::AxisSource(source) => format!("source {source:?}"),
            PointerEvent::AxisStop { axis, .. } => format!("{axis:?} stops"),
            PointerEvent::AxisDiscrete { axis, steps } => format!("{axis:?} steps {steps}"),
            PointerEvent::AxisValue120 { axis, value } => format!("{axis:?} of 120 {value}"),
            PointerEvent::AxisRelativeDirection { axis, inverted } => {
                format!("{axis:?} inverted {inverted}")
            }
            PointerEvent::Button { button, .. } => format!("button {button}"),
        };
        self.add(object, line);
    }

    fn keyboard_event(&mut self, object: &ObjectId, event: KeyboardEvent<'_>) {
        let line = match event {
            KeyboardEvent::Keymap { file, size } => {
                let whose = if is_shared(file) { "shared" } else { "its own" };
                format!("keymap {whose} {size}")
            }
            KeyboardEvent::Enter { keys, .. } => format!("enter {keys:?}"),
            KeyboardEvent::Leave { .. } => "leave".to_owned(),
            KeyboardEvent::Key { key, .. } => format!("key {key}"),
            KeyboardEvent::Modifiers { depressed, .. } => format!("modifiers {depressed}"),
            KeyboardEvent::RepeatInfo { .. } => "repeat".to_owned(),
        };
        self.add(object, line);
    }

    fn touch_event(&mut self, object: &ObjectId, event: TouchEvent<'_>) {
        let line = match event {
            TouchEvent::Down { id, at, .. } => format!("finger {id} down {at:?}"),
            TouchEvent::Up { id, .. } => format!("finger {id} up"),
            TouchEvent::Motion { id, at, .. } => format!("finger {id} at {at:?}"),
            TouchEvent::Frame => "frame".to_owned(),
            TouchEvent::Cancel => "cancel".to_owned(),
        };
        self.add(object, line);
    }
}

fn object(number: u32) -> ObjectId {
    ObjectId::synthetic(CLIENT.0, number)
}

fn handle(number: u32, version: u32) -> ObjectHandle {
    ObjectHandle::synthetic(CLIENT.0, number, version)
}

fn keymap(text: &str) -> KeymapFile {
    KeymapFile::new(text).expect("a file")
}

fn seat_with(pointer: bool, keyboard: bool) -> SeatProtocol {
    let capabilities = Capabilities {
        pointer,
        keyboard,
        touch: false,
    };
    SeatProtocol::new("seat".to_owned(), capabilities, keymap("a"))
}

/// Object 9 is the seat's, 50 the surface.
fn make_pointer(seat: &mut SeatProtocol, number: u32, version: u32, told: &mut Told) {
    seat.pointer_made(CLIENT, 1.0, &handle(9, 9), &handle(number, version), told)
        .expect("the seat has a pointer");
}

fn make_keyboard(seat: &mut SeatProtocol, number: u32, version: u32, told: &mut Told) {
    let held = (&[30][..], Modifiers::default());
    let made = handle(number, version);
    seat.keyboard_made(CLIENT, 1.0, &handle(9, 9), &made, held, told)
        .expect("the seat has a keyboard");
}

fn tell(seat: &mut SeatProtocol, event: &Event, told: &mut Told) -> Result<(), TooManyKeymaps> {
    seat.tell(event, Some(object(50)), told)
}

fn entered(serial: u32) -> Event {
    Event::PointerEnter {
        client: CLIENT,
        surface: SURFACE,
        serial,
        at: Point { x: 3.0, y: 4.0 },
    }
}

fn keyboard_entered() -> Event {
    Event::KeyboardEnter {
        client: CLIENT,
        surface: SURFACE,
        serial: 1,
        keys: Vec::new(),
    }
}

fn key(key: u32) -> Event {
    Event::Key {
        client: CLIENT,
        serial: 2,
        time: Duration::ZERO,
        key,
        pressed: true,
    }
}

fn scrolled(source: ScrollSource, vertical: AxisScroll) -> Event {
    Event::PointerScroll {
        client: CLIENT,
        time: Duration::ZERO,
        scroll: Scroll {
            source: Some(source),
            horizontal: AxisScroll::default(),
            vertical,
        },
    }
}

#[test]
fn a_seats_name_is_told_from_version_2() {
    let seat = seat_with(true, false);
    let mut told = Told::default();
    seat.bound(&handle(1, 1), &mut told);
    let capabilities =
        "Capabilities(Capabilities { pointer: true, keyboard: false, touch: false })";
    assert_eq!(told.take(), [format!("1 {capabilities}")]);
    seat.bound(&handle(2, 2), &mut told);
    let named = ["2 Name(\"seat\")".to_owned(), format!("2 {capabilities}")];
    assert_eq!(told.take(), named);
}

#[test]
fn a_device_that_the_seat_never_had_is_an_error_on_the_seat() {
    let mut seat = seat_with(false, false);
    let mut told = Told::default();
    let (on, made) = (handle(9, 9), handle(1, 9));
    let held = (&[][..], Modifiers::default());
    let errors = [
        seat.pointer_made(CLIENT, 1.0, &on, &made, &mut told)
            .unwrap_err(),
        seat.keyboard_made(CLIENT, 1.0, &on, &made, held, &mut told)
            .unwrap_err(),
        seat.touch_made(CLIENT, 1.0, &on, &made).unwrap_err(),
    ];
    for error in errors {
        assert_eq!(error.object, *on.id());
        assert_eq!(error.code, SeatError::MissingCapability as u32);
    }
    assert!(told.take().is_empty());
}

/// Half a wheel's step, twice, then the end of the scroll, as each version of `wl_pointer` that
/// changed it is told: whole steps from 5 to 7, their parts from 8, the direction from 9.
#[test]
fn each_version_is_told_a_scroll_as_it_knows_it() {
    let half = AxisScroll {
        value: 7.5,
        steps_120: 60,
        ..AxisScroll::default()
    };
    let told_by = |version: u32| {
        let mut seat = seat_with(true, true);
        let mut told = Told::default();
        make_pointer(&mut seat, 1, version, &mut told);
        tell(&mut seat, &entered(1), &mut told).expect("told");
        told.take();
        for _ in 0..2 {
            let event = scrolled(ScrollSource::Wheel, half);
            tell(&mut seat, &event, &mut told).expect("told");
        }
        let end = AxisScroll {
            stop: true,
            ..AxisScroll::default()
        };
        let event = scrolled(ScrollSource::Finger, end);
        tell(&mut seat, &event, &mut told).expect("told");
        tell(
            &mut seat,
            &Event::PointerFrame { client: CLIENT },
            &mut told,
        )
        .expect("told");
        told.take()
    };
    assert_eq!(told_by(4), ["1 Vertical 7.5", "1 Vertical 7.5"]);
    let until_7 = [
        "1 source Wheel",
        "1 Vertical 7.5",
        "1 source Wheel",
        "1 Vertical steps 1",
        "1 Vertical 7.5",
        "1 source Finger",
        "1 Vertical stops",
        "1 frame",
    ];
    assert_eq!(told_by(5), until_7);
    assert_eq!(told_by(7), until_7);
    let half_of_8 = [
        "1 source Wheel",
        "1 Vertical of 120 60",
        "1 Vertical 7.5",
        "1 source Wheel",
        "1 Vertical of 120 60",
        "1 Vertical 7.5",
        "1 source Finger",
        "1 Vertical stops",
        "1 frame",
    ];
    assert_eq!(told_by(8), half_of_8);
    let of_9 = told_by(9);
    assert_eq!(of_9[2], "1 Vertical inverted false");
    assert_eq!(of_9.len(), half_of_8.len() + 2);
}

/// Two pointers of one client count the parts of a step apart: one made half-way through a step is
/// not told the end of it. A pointer that leaves forgets the parts.
#[test]
fn each_pointer_counts_its_own_parts_of_a_step() {
    let mut seat = seat_with(true, true);
    let mut told = Told::default();
    let half = AxisScroll {
        value: 7.5,
        steps_120: 60,
        ..AxisScroll::default()
    };
    let half = scrolled(ScrollSource::Wheel, half);
    make_pointer(&mut seat, 1, 5, &mut told);
    tell(&mut seat, &entered(1), &mut told).expect("told");
    tell(&mut seat, &half, &mut told).expect("told");
    told.take();
    make_pointer(&mut seat, 2, 7, &mut told);
    assert_eq!(told.take(), ["2 enter (3.0, 4.0)", "2 frame"]);
    tell(&mut seat, &half, &mut told).expect("told");
    let steps = |told: &mut Told| {
        let mut lines = told.take();
        lines.retain(|line| line.contains("steps"));
        lines
    };
    assert_eq!(steps(&mut told), ["1 Vertical steps 1"]);

    let left = Event::PointerLeave {
        client: CLIENT,
        surface: SURFACE,
        serial: 2,
    };
    tell(&mut seat, &left, &mut told).expect("told");
    tell(&mut seat, &entered(3), &mut told).expect("told");
    tell(&mut seat, &half, &mut told).expect("told");
    assert_eq!(steps(&mut told), Vec::<String>::new());
}

#[test]
fn a_tilted_wheel_is_a_wheel_before_version_6() {
    let mut seat = seat_with(true, true);
    let mut told = Told::default();
    make_pointer(&mut seat, 1, 5, &mut told);
    make_pointer(&mut seat, 2, 6, &mut told);
    tell(&mut seat, &entered(1), &mut told).expect("told");
    told.take();
    let step = AxisScroll {
        value: 15.0,
        ..AxisScroll::default()
    };
    let event = scrolled(ScrollSource::WheelTilt, step);
    tell(&mut seat, &event, &mut told).expect("told");
    let sources = told.take();
    assert_eq!(sources[0], "1 source Wheel");
    assert_eq!(sources[2], "2 source WheelTilt");
}

/// A client whose units are half a logical one, as Xwayland's are on an output of scale 2.
#[test]
fn places_and_distances_are_in_the_clients_units() {
    let mut seat = seat_with(true, true);
    let mut told = Told::default();
    seat.pointer_made(CLIENT, 2.0, &handle(9, 9), &handle(1, 4), &mut told)
        .expect("the seat has a pointer");
    tell(&mut seat, &entered(1), &mut told).expect("told");
    let moved = Event::PointerMotion {
        client: CLIENT,
        time: Duration::ZERO,
        at: Point { x: 5.0, y: 6.0 },
    };
    tell(&mut seat, &moved, &mut told).expect("told");
    let far = AxisScroll {
        value: 1.5,
        ..AxisScroll::default()
    };
    let event = scrolled(ScrollSource::Finger, far);
    tell(&mut seat, &event, &mut told).expect("told");
    // One made there is told the place moved to.
    seat.pointer_made(CLIENT, 2.0, &handle(9, 9), &handle(2, 4), &mut told)
        .expect("the seat has a pointer");
    let expected = [
        "1 enter (6.0, 8.0)",
        "1 motion (10.0, 12.0)",
        "1 Vertical 3",
        "2 enter (10.0, 12.0)",
    ];
    assert_eq!(told.take(), expected);
}

/// Below version 7, a client may map the keymap shared, which a sealed file refuses: it has a file of
/// its own. The repeat's rate came with version 4.
#[test]
fn a_keyboard_is_given_the_keymap_as_its_version_maps_it() {
    let mut seat = seat_with(true, true);
    let mut told = Told::default();
    make_keyboard(&mut seat, 1, 3, &mut told);
    make_keyboard(&mut seat, 2, 6, &mut told);
    make_keyboard(&mut seat, 3, 7, &mut told);
    let given = [
        "1 keymap its own 2",
        "2 keymap its own 2",
        "2 repeat",
        "3 keymap shared 2",
        "3 repeat",
    ];
    assert_eq!(told.take(), given);
    tell(&mut seat, &keyboard_entered(), &mut told).expect("told");
    told.take();
    make_keyboard(&mut seat, 4, 7, &mut told);
    let late = [
        "4 keymap shared 2",
        "4 repeat",
        "4 enter [30]",
        "4 modifiers 0",
    ];
    assert_eq!(told.take(), late);
}

/// A client that reads nothing is given a keymap only before a key that is read with it, and the
/// newest alone; reading again, it is given the one it is owed.
#[test]
fn a_client_that_does_not_read_is_owed_the_newest_keymap() {
    let mut seat = seat_with(true, true);
    let mut told = Told::default();
    make_keyboard(&mut seat, 1, 9, &mut told);
    tell(&mut seat, &keyboard_entered(), &mut told).expect("told");
    told.take();
    seat.keymap_changed(keymap("bb"), &mut told);
    assert_eq!(told.take(), ["1 keymap shared 3"]);

    seat.congested(CLIENT);
    seat.keymap_changed(keymap("ccc"), &mut told);
    seat.keymap_changed(keymap("dddd"), &mut told);
    assert!(told.take().is_empty());
    tell(&mut seat, &key(30), &mut told).expect("told");
    assert_eq!(told.take(), ["1 keymap shared 5", "1 key 30"]);
    tell(&mut seat, &key(31), &mut told).expect("told");
    assert_eq!(told.take(), ["1 key 31"]);

    seat.keymap_changed(keymap("eeeee"), &mut told);
    seat.drained(CLIENT, &mut told);
    assert_eq!(told.take(), ["1 keymap shared 6"]);
    seat.drained(CLIENT, &mut told);
    assert!(told.take().is_empty());
}

/// One that stopped reading before it made anything of the seat's too.
#[test]
fn a_client_stuck_before_its_first_keyboard_is_owed_the_keymap() {
    let mut seat = seat_with(true, true);
    let mut told = Told::default();
    seat.congested(CLIENT);
    make_keyboard(&mut seat, 1, 9, &mut told);
    told.take();
    seat.keymap_changed(keymap("bb"), &mut told);
    assert!(told.take().is_empty());
}

/// The keymaps that wait to be written are bounded, whoever reads: each is a descriptor. Those of the
/// keyboards that a client makes count, even of one that it destroys at once.
#[test]
fn the_keymaps_that_wait_to_be_written_are_bounded() {
    let mut seat = seat_with(true, true);
    let mut told = Told::default();
    for number in 1..=u32::try_from(MAX_UNREAD_KEYMAPS).expect("few") {
        assert!(seat.may_give_keymap(CLIENT), "{number}");
        make_keyboard(&mut seat, number, 9, &mut told);
        seat.keyboard_destroyed(&object(number));
    }
    assert!(!seat.may_give_keymap(CLIENT));
    seat.congested(CLIENT);
    seat.all_written();
    assert!(!seat.may_give_keymap(CLIENT), "it reads nothing");
    seat.drained(CLIENT, &mut told);
    assert!(seat.may_give_keymap(CLIENT));

    make_keyboard(&mut seat, 1, 9, &mut told);
    tell(&mut seat, &keyboard_entered(), &mut told).expect("told");
    told.take();
    for _ in 0..MAX_UNREAD_KEYMAPS {
        seat.keymap_changed(keymap("bb"), &mut told);
    }
    assert_eq!(told.take().len(), MAX_UNREAD_KEYMAPS - 1);
    let refused = Err(TooManyKeymaps(CLIENT));
    assert_eq!(tell(&mut seat, &key(30), &mut told), refused);
    assert!(told.take().is_empty());
    seat.written(CLIENT);
    assert_eq!(tell(&mut seat, &key(30), &mut told), Ok(()));
    assert_eq!(told.take(), ["1 keymap shared 3", "1 key 30"]);
}

#[test]
fn a_client_that_does_not_read_is_sent_a_bounded_number_of_keymaps() {
    let mut seat = seat_with(true, true);
    let mut told = Told::default();
    make_keyboard(&mut seat, 1, 9, &mut told);
    make_keyboard(&mut seat, 2, 9, &mut told);
    tell(&mut seat, &keyboard_entered(), &mut told).expect("told");
    seat.written(CLIENT);
    seat.congested(CLIENT);
    let mut change = |seat: &mut SeatProtocol| {
        seat.keymap_changed(keymap("b"), &mut told);
        tell(seat, &key(30), &mut told)
    };
    for _ in 0..MAX_UNREAD_KEYMAPS / 2 {
        assert_eq!(change(&mut seat), Ok(()));
    }
    assert_eq!(change(&mut seat), Err(TooManyKeymaps(CLIENT)));
}

/// A surface destroyed since is named to nobody: its client is told neither that it is entered, nor
/// what is done on it.
#[test]
fn nothing_is_told_on_a_surface_that_is_gone() {
    let mut seat = seat_with(true, true);
    let mut told = Told::default();
    make_pointer(&mut seat, 1, 4, &mut told);
    make_keyboard(&mut seat, 2, 9, &mut told);
    told.take();
    seat.tell(&entered(1), None, &mut told).expect("told");
    seat.tell(&keyboard_entered(), None, &mut told)
        .expect("told");
    let pressed = Event::PointerButton {
        client: CLIENT,
        serial: 2,
        time: Duration::ZERO,
        button: 272,
        pressed: true,
    };
    tell(&mut seat, &pressed, &mut told).expect("told");
    tell(&mut seat, &key(30), &mut told).expect("told");
    assert_eq!(told.take(), Vec::<String>::new());
}

#[test]
fn a_client_sets_the_cursor_with_its_last_enter_or_a_press_it_holds() {
    let mut seat = seat_with(true, true);
    let mut told = Told::default();
    tell(&mut seat, &entered(7), &mut told).expect("told");
    let may = |serial, right| seat.may_set_cursor(CLIENT, Serial(serial), right);
    assert!(may(7, PointerRight::IsOn));
    assert!(!may(6, PointerRight::IsOn));
    assert!(may(6, PointerRight::Holds));
    assert!(!may(7, PointerRight::None));
    assert!(!seat.may_set_cursor(ClientId(2), Serial(7), PointerRight::IsOn));

    let device = handle(3, 1);
    let named = SeatProtocol::cursor_of_shape(&device, 4).expect("a shape");
    assert_eq!(named, Cursor::Named("pointer"));
    let error = SeatProtocol::cursor_of_shape(&device, 36).expect_err("of version 2");
    assert_eq!(error.code, CursorShapeError::InvalidShape as u32);
}

/// Its objects past the bound stay silent; one destroyed is told nothing, and leaves its place.
#[test]
fn a_clients_devices_are_bounded() {
    let mut seat = seat_with(true, true);
    let mut told = Told::default();
    for number in 10..10 + MAX_DEVICES_OF_A_CLIENT as u32 {
        make_pointer(&mut seat, number, 4, &mut told);
    }
    make_pointer(&mut seat, 1, 4, &mut told);
    tell(&mut seat, &entered(1), &mut told).expect("told");
    assert_eq!(told.take().len(), MAX_DEVICES_OF_A_CLIENT);
    seat.pointer_destroyed(&object(10));
    make_pointer(&mut seat, 2, 4, &mut told);
    assert_eq!(told.take(), ["2 enter (3.0, 4.0)"]);
}

fn make_touch(seat: &mut SeatProtocol, number: u32, scale: f64) {
    seat.touch_made(CLIENT, scale, &handle(9, 9), &handle(number, 9))
        .expect("the seat has a touchscreen");
}

fn finger_down(id: u32) -> Event {
    Event::TouchDown {
        client: CLIENT,
        surface: SURFACE,
        serial: 5,
        time: Duration::ZERO,
        id,
        at: Point { x: 3.0, y: 4.0 },
    }
}

fn finger_moved(id: u32) -> Event {
    Event::TouchMotion {
        client: CLIENT,
        time: Duration::ZERO,
        id,
        at: Point { x: 5.0, y: 6.0 },
    }
}

fn finger_up(id: u32) -> Event {
    Event::TouchUp {
        client: CLIENT,
        serial: 6,
        time: Duration::ZERO,
        id,
    }
}

const TOUCH_FRAME: Event = Event::TouchFrame { client: CLIENT };
const TOUCH_CANCEL: Event = Event::TouchCancel { client: CLIENT };

/// One made while a finger is down hears of the next, whatever that one does.
#[test]
fn a_wl_touch_is_told_of_the_fingers_whose_touch_it_heard_begin() {
    let mut seat = seat_with(true, true);
    seat.set_touch(true);
    let mut told = Told::default();
    assert!(!seat.hears_touch(CLIENT));
    make_touch(&mut seat, 1, 2.0);
    assert!(seat.hears_touch(CLIENT));
    for event in [finger_down(0), TOUCH_FRAME] {
        tell(&mut seat, &event, &mut told).expect("told");
    }
    assert_eq!(told.take(), ["1 finger 0 down (6.0, 8.0)", "1 frame"]);
    make_touch(&mut seat, 2, 2.0);
    for event in [finger_moved(0), TOUCH_FRAME] {
        tell(&mut seat, &event, &mut told).expect("told");
    }
    assert_eq!(told.take(), ["1 finger 0 at (10.0, 12.0)", "1 frame"]);
    for event in [finger_down(1), finger_up(0), TOUCH_FRAME] {
        tell(&mut seat, &event, &mut told).expect("told");
    }
    let last = [
        "1 finger 1 down (6.0, 8.0)",
        "2 finger 1 down (6.0, 8.0)",
        "1 finger 0 up",
        "1 frame",
        "2 frame",
    ];
    assert_eq!(told.take(), last);
    seat.touch_destroyed(&object(1));
    tell(&mut seat, &TOUCH_CANCEL, &mut told).expect("told");
    assert_eq!(told.take(), ["2 cancel"]);
    for event in [finger_up(1), TOUCH_FRAME, TOUCH_CANCEL] {
        tell(&mut seat, &event, &mut told).expect("told");
    }
    assert!(told.take().is_empty(), "it was told to forget them");
}

#[test]
fn a_finger_put_on_a_surface_destroyed_since_is_told_to_none() {
    let mut seat = seat_with(true, true);
    seat.set_touch(true);
    let mut told = Told::default();
    make_touch(&mut seat, 1, 1.0);
    seat.tell(&finger_down(0), None, &mut told).expect("told");
    for event in [finger_up(0), TOUCH_FRAME] {
        tell(&mut seat, &event, &mut told).expect("told");
    }
    assert!(told.take().is_empty());
}
