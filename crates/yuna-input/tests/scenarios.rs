//! Stories of a seat with its keyboards, one rule each. `A` is a window of the client `ONE`, and has
//! the keyboard.

use std::fs::File;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::time::Duration;

use xkbcommon::xkb;
use yuna_input::{
    Act, GivenKeymap, Input, InputRefusal, KeyboardLayout, KeymapRefusal, Keysym, MAX_GIVEN_KEYMAP,
    SeatKeymap, read_keymap,
};
use yuna_seat::{Device, Event, KeyboardTarget, Modifiers, Origin, Refusal, Space, Stamp, Target};
use yuna_types::{ClientId, Point, SurfaceId};

const ONE: ClientId = ClientId(1);
const A: SurfaceId = SurfaceId(1);
const AGENT: Device = Device {
    origin: Origin::Agent,
    number: 0,
};
const LETTER: u32 = 30;
const LEFT_SHIFT: u32 = 42;
const RIGHT_SHIFT: u32 = 54;
const RIGHT_ALT: u32 = 100;
const CAPS_LOCK: u32 = 58;
const BUTTON: u32 = 0x110;
const NONE: Modifiers = Modifiers {
    depressed: 0,
    latched: 0,
    locked: 0,
    group: 0,
};
/// The bits that XKB gives Shift, Caps Lock and Ctrl in every keymap.
const SHIFT: u32 = 1;
const CAPS: u32 = 2;
const CTRL: u32 = 4;
const LEVEL_THREE: u32 = 128;

/// A client's virtual device.
fn virtual_device(number: u64) -> Device {
    Device {
        origin: Origin::Client(ONE),
        number,
    }
}

/// `A` everywhere.
struct Everywhere;

impl Space for Everywhere {
    fn under(&mut self, _place: Point) -> Option<Target> {
        Some(Target {
            surface: A,
            client: ONE,
            origin: Point { x: 0.0, y: 0.0 },
        })
    }

    fn origin(&mut self, _surface: SurfaceId) -> Option<Point> {
        Some(Point { x: 0.0, y: 0.0 })
    }

    fn window(&mut self, surface: SurfaceId) -> Option<SurfaceId> {
        Some(surface)
    }
}

fn keymap(layout: &str) -> SeatKeymap {
    keymap_with(layout, "")
}

fn keymap_with(layout: &str, options: &str) -> SeatKeymap {
    let names = KeyboardLayout {
        layout: layout.to_owned(),
        variant: String::new(),
        options: options.to_owned(),
    };
    SeatKeymap::compile(names).expect("the layout compiles")
}

/// `text` as a client gives it, ended by a NUL.
fn file_of(text: &[u8]) -> File {
    let mut file = tempfile();
    file.write_all(text).expect("written");
    file
}

fn tempfile() -> File {
    let path = std::env::temp_dir().join(format!(
        "yuna-input-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .expect("a file");
    std::fs::remove_file(path).expect("removed");
    file
}

fn given(layout: &str) -> GivenKeymap {
    let mut text = keymap(layout).text().as_bytes().to_vec();
    text.push(0);
    let written = read_keymap(&file_of(&text), text.len()).expect("a keymap");
    GivenKeymap::written(written).expect("the same")
}

/// The clock and the serials of the core.
#[derive(Default)]
struct Stamps(u32);

impl Stamps {
    fn next(&mut self) -> Stamp {
        self.0 += 1;
        Stamp {
            serial: self.0,
            time: Duration::from_millis(u64::from(self.0)),
        }
    }
}

struct Stage {
    input: Input,
    stamps: Stamps,
}

impl Stage {
    fn new(layout: &str) -> Stage {
        Stage::with(&keymap(layout))
    }

    fn with(own: &SeatKeymap) -> Stage {
        let mut stage = Stage {
            input: Input::new(own),
            stamps: Stamps::default(),
        };
        let target = KeyboardTarget {
            surface: A,
            client: ONE,
        };
        let stamp = stage.stamps.next();
        let seat = stage.input.seat_mut();
        seat.set_keyboard(Some(target), stamp, &mut Everywhere, &mut Vec::new());
        stage
    }

    fn try_to(&mut self, device: Device, act: Act) -> Result<Vec<Event>, InputRefusal> {
        let mut out = Vec::new();
        let stamp = self.stamps.next();
        self.input
            .handle(device, act, stamp, &mut Everywhere, &mut out)
            .map(|()| out)
    }

    fn key(&mut self, device: Device, key: u32, pressed: bool) -> Vec<Event> {
        self.try_to(device, Act::Key { key, pressed })
            .expect("taken")
    }

    fn tap(&mut self, device: Device, key: u32) {
        self.key(device, key, true);
        self.key(device, key, false);
    }

    fn ask(&mut self, device: Device, modifiers: Modifiers) {
        self.try_to(device, Act::Modifiers(modifiers))
            .expect("taken");
    }

    fn give(&mut self, device: Device, keymap: Option<&GivenKeymap>) -> Vec<Event> {
        let mut out = Vec::new();
        self.input
            .give_keymap(device, keymap, || self.stamps.next(), &mut out);
        out
    }

    fn gone(&mut self, device: Device) -> Vec<Event> {
        let mut out = Vec::new();
        self.input
            .device_gone(device, || self.stamps.next(), &mut Everywhere, &mut out);
        out
    }

    /// The keys held on the keyboard in use.
    fn held(&self) -> Vec<u32> {
        self.input.seat().keys().collect()
    }

    fn now(&self) -> Modifiers {
        self.input.seat().modifiers()
    }
}

/// Whether a keymap is told among `events`.
fn tells_a_keymap(events: &[Event]) -> bool {
    events.iter().any(|event| matches!(event, Event::Keymap(_)))
}

fn depressed(depressed: u32) -> Modifiers {
    Modifiers { depressed, ..NONE }
}

fn locked(locked: u32) -> Modifiers {
    Modifiers { locked, ..NONE }
}

#[test]
fn caps_lock_on_a_keyboard_with_its_keymap_leaves_the_others_alone() {
    let mut stage = Stage::new("us");
    let own = virtual_device(1);
    stage.give(own, Some(&given("fr")));
    stage.tap(own, CAPS_LOCK);
    assert_eq!(stage.now(), locked(CAPS));
    stage.key(AGENT, LETTER, true);
    assert_eq!(stage.now(), NONE);
    stage.key(AGENT, LETTER, false);
    // Its own state waited for it.
    stage.key(own, LETTER, true);
    assert_eq!(stage.now(), locked(CAPS));
}

#[test]
fn shift_on_one_device_makes_the_letter_of_another_a_capital() {
    let mut stage = Stage::new("us");
    stage.key(AGENT, LEFT_SHIFT, true);
    let shares = virtual_device(1);
    stage.give(shares, None);
    let told = stage.key(shares, LETTER, true);
    assert!(!tells_a_keymap(&told), "{told:?}");
    assert_eq!(stage.now(), depressed(SHIFT));
}

#[test]
fn a_keymap_of_the_same_text_is_not_told_again() {
    let mut stage = Stage::new("us");
    let own = virtual_device(1);
    stage.give(own, Some(&given("us")));
    assert!(!tells_a_keymap(&stage.key(own, LETTER, true)));
    stage.give(own, Some(&given("fr")));
    let told = stage.key(AGENT, LETTER, true);
    let Some(Event::Keymap(name)) = told.iter().find(|it| matches!(it, Event::Keymap(_))) else {
        panic!("{told:?}");
    };
    let text = stage.input.keymap_text(*name).expect("its text");
    assert_eq!(text, keymap("us").text());
}

#[test]
fn a_key_that_the_keymap_does_not_name_is_refused() {
    let mut stage = Stage::new("us");
    for key in [5_000, u32::MAX] {
        let refused = stage.try_to(AGENT, Act::Key { key, pressed: true });
        assert_eq!(refused, Err(InputRefusal::NoSuchKey(key)));
        let refused = stage.try_to(
            AGENT,
            Act::Key {
                key,
                pressed: false,
            },
        );
        assert_eq!(refused, Err(InputRefusal::Seat(Refusal::NotHeld)));
    }
}

#[test]
fn a_device_that_goes_releases_what_it_held() {
    let mut stage = Stage::new("us");
    let device = virtual_device(1);
    stage.key(device, LEFT_SHIFT, true);
    stage.key(device, LETTER, true);
    stage
        .try_to(
            device,
            Act::Button {
                button: BUTTON,
                pressed: true,
            },
        )
        .expect("taken");
    stage.ask(device, depressed(SHIFT | CTRL));
    stage.gone(device);
    let seat = stage.input.seat();
    assert_eq!(seat.keys().count() + seat.buttons().count(), 0);
    assert_eq!(stage.now(), NONE);
}

#[test]
fn a_device_that_goes_with_its_keymap_gives_the_seats_own_back() {
    let mut stage = Stage::new("us");
    let own = virtual_device(1);
    stage.give(own, Some(&given("fr")));
    stage.key(own, LETTER, true);
    let told = stage.gone(own);
    assert!(tells_a_keymap(&told), "{told:?}");
    assert!(told.contains(&Event::Key {
        client: ONE,
        serial: told_serial(&told),
        time: Duration::from_millis(u64::from(told_serial(&told))),
        key: LETTER,
        pressed: false,
    }));
    assert_eq!(stage.input.seat().keys().count(), 0);
}

fn told_serial(told: &[Event]) -> u32 {
    let serial = told.iter().find_map(|event| match event {
        Event::Key { serial, .. } => Some(*serial),
        _ => None,
    });
    serial.expect("a key")
}

#[test]
fn modifiers_go_with_the_device_that_asked_them_and_the_others_stay() {
    let (one, other) = (virtual_device(1), virtual_device(2));

    // What another's key holds, or locked.
    let mut stage = Stage::new("us");
    stage.tap(AGENT, CAPS_LOCK);
    stage.ask(
        one,
        Modifiers {
            depressed: SHIFT | CTRL,
            locked: CAPS,
            ..NONE
        },
    );
    stage.key(AGENT, RIGHT_SHIFT, true);
    stage.gone(one);
    assert_eq!(
        stage.now(),
        Modifiers {
            depressed: SHIFT,
            locked: CAPS,
            ..NONE
        }
    );

    // What another asks too, until it goes as well.
    let latched = Modifiers {
        latched: SHIFT,
        ..NONE
    };
    for asked in [depressed(SHIFT), latched, locked(CAPS)] {
        let mut stage = Stage::new("us");
        stage.ask(one, asked);
        stage.ask(other, asked);
        stage.gone(one);
        assert_eq!(stage.now(), asked);
        stage.gone(other);
        assert_eq!(stage.now(), NONE);
    }

    // What it asked last.
    let mut stage = Stage::new("us");
    stage.ask(one, depressed(CTRL));
    stage.ask(one, locked(CAPS));
    stage.ask(one, locked(CAPS));
    stage.gone(one);
    assert_eq!(stage.now(), NONE);
}

#[test]
fn a_device_that_goes_does_not_take_the_seat_from_the_keyboard_in_use() {
    let mut stage = Stage::new("us");
    let (own, shares) = (virtual_device(1), virtual_device(2));
    stage.give(own, Some(&given("fr")));
    stage.tap(AGENT, CAPS_LOCK);
    stage.ask(
        shares,
        Modifiers {
            depressed: SHIFT,
            ..locked(CAPS)
        },
    );
    stage.key(own, LETTER, true);
    assert_eq!(stage.gone(shares), []);
    assert_eq!(stage.held(), [LETTER]);
    stage.key(own, LETTER, false);
    stage.tap(AGENT, LETTER);
    assert_eq!(stage.now(), locked(CAPS));
}

#[test]
fn a_group_that_a_device_locked_goes_with_it() {
    let mut stage = Stage::new("us,fr,de");
    let group = |group| Modifiers { group, ..NONE };
    stage.ask(AGENT, group(1));
    stage.ask(virtual_device(1), group(2));
    assert_eq!(stage.now(), group(2));
    stage.gone(virtual_device(1));
    assert_eq!(stage.now(), group(1));
    // Not one that another chose since.
    stage.ask(virtual_device(1), group(2));
    stage.ask(AGENT, group(0));
    stage.gone(virtual_device(1));
    assert_eq!(stage.now(), group(0));
}

#[test]
fn a_group_that_another_device_asks_too_stays() {
    let mut stage = Stage::new("us,fr,de");
    let (one, other) = (virtual_device(1), virtual_device(2));
    let group = |group| Modifiers { group, ..NONE };
    stage.ask(one, group(1));
    stage.ask(other, group(1));
    stage.gone(one);
    assert_eq!(stage.now(), group(1));
    stage.gone(other);
    assert_eq!(stage.now(), NONE);
    // Nor does one that is asked by nobody any more come back.
    stage.ask(one, group(1));
    stage.ask(other, group(2));
    stage.gone(one);
    assert_eq!(stage.now(), group(2));
    stage.gone(other);
    assert_eq!(stage.now(), NONE);
}

#[test]
fn a_group_that_a_key_chose_after_a_device_stays_when_it_goes() {
    let mut stage = Stage::with(&keymap_with("us,ru", "grp:caps_toggle"));
    let one = virtual_device(1);
    let second = Modifiers { group: 1, ..NONE };
    stage.ask(one, second);
    stage.tap(AGENT, CAPS_LOCK);
    assert_eq!(stage.now(), NONE);
    stage.tap(AGENT, CAPS_LOCK);
    assert_eq!(stage.now(), second);
    stage.gone(one);
    assert_eq!(stage.now(), second);
}

#[test]
fn a_group_held_by_a_key_ends_with_the_key_whoever_goes_before() {
    for asked in [depressed(CTRL), Modifiers { group: 1, ..NONE }] {
        for asks_first in [true, false] {
            let mut stage = Stage::with(&keymap_with("us,ru", "grp:switch"));
            let one = virtual_device(1);
            if asks_first {
                stage.ask(one, asked);
            }
            stage.key(AGENT, RIGHT_ALT, true);
            if !asks_first {
                stage.ask(one, asked);
            }
            stage.gone(one);
            stage.key(AGENT, RIGHT_ALT, false);
            assert_eq!(stage.now(), NONE, "{asked:?}, asked first: {asks_first}");
        }
    }
}

#[test]
fn what_a_key_held_does_comes_back_once_the_device_that_undid_it_goes() {
    for (options, key) in [("", LEFT_SHIFT), ("grp:switch", RIGHT_ALT)] {
        let mut stage = Stage::with(&keymap_with("us,ru", options));
        let (one, two) = (virtual_device(1), virtual_device(2));
        stage.key(AGENT, key, true);
        let held = stage.now();
        assert_ne!(held, NONE);
        stage.ask(one, NONE);
        stage.ask(two, NONE);
        assert_eq!(stage.now(), NONE);
        // The last to have asked is there still.
        stage.gone(one);
        assert_eq!(stage.now(), NONE);
        stage.gone(two);
        assert_eq!(stage.now(), held);
        stage.key(AGENT, key, false);
        assert_eq!(stage.now(), NONE);
    }
}

#[test]
fn a_key_holds_what_it_does_in_the_group_where_it_was_pressed() {
    // The right Alt chooses the third level in `fr`, the second, and is Alt in `us`.
    let mut stage = Stage::new("us,fr");
    let one = virtual_device(1);
    let in_fr = |depressed| Modifiers {
        depressed,
        group: 1,
        ..NONE
    };
    stage.ask(AGENT, in_fr(0));
    stage.ask(one, in_fr(LEVEL_THREE));
    stage.key(AGENT, RIGHT_ALT, true);
    stage.gone(one);
    assert_eq!(stage.now(), in_fr(LEVEL_THREE));
}

#[test]
fn a_lock_put_back_by_a_key_stays() {
    let mut stage = Stage::new("us");
    let one = virtual_device(1);
    stage.ask(one, locked(CAPS));
    stage.tap(AGENT, CAPS_LOCK);
    assert_eq!(stage.now(), NONE);
    stage.tap(AGENT, CAPS_LOCK);
    stage.gone(one);
    assert_eq!(stage.now(), locked(CAPS));
}

#[test]
fn a_caps_lock_held_locks_on_the_next_keymap() {
    let mut stage = Stage::new("us");
    let own = virtual_device(1);
    stage.give(own, Some(&given("fr")));
    stage.tap(own, CAPS_LOCK);
    // What was locked is not kept, but the key is held there.
    stage.give(own, Some(&given("de")));
    assert_eq!(stage.now(), NONE);
    stage.key(own, CAPS_LOCK, true);
    stage.give(own, Some(&given("fr")));
    stage.key(own, CAPS_LOCK, false);
    assert_eq!(stage.now(), locked(CAPS));
}

#[test]
fn a_group_held_by_a_key_is_told_as_one_locked_is() {
    let mut stage = Stage::with(&keymap_with("us,ru", "grp:switch"));
    stage.key(AGENT, RIGHT_ALT, true);
    assert_eq!(stage.now().group, 1);
    stage.key(AGENT, RIGHT_ALT, false);
    assert_eq!(stage.now().group, 0);
}

#[test]
fn a_keyboard_that_changes_its_keymap_keeps_its_keys_held() {
    let mut stage = Stage::new("us");
    let own = virtual_device(1);
    stage.give(own, Some(&given("fr")));
    stage.key(own, LEFT_SHIFT, true);
    let told = stage.give(own, Some(&given("de")));
    assert!(tells_a_keymap(&told), "{told:?}");
    assert_eq!(stage.now(), depressed(SHIFT));
    assert_eq!(stage.held(), [LEFT_SHIFT]);
    // Back to the seat's own, which it never pressed a key on.
    let told = stage.give(own, None);
    assert!(tells_a_keymap(&told), "{told:?}");
    assert_eq!(stage.now(), NONE);
    assert_eq!(stage.held(), []);
}

#[test]
fn the_seats_keymap_changes_once_no_key_is_held_on_it() {
    let mut stage = Stage::new("us");
    stage.tap(AGENT, CAPS_LOCK);
    stage.key(AGENT, LETTER, true);
    let mut out = Vec::new();
    let stamp = stage.stamps.next();
    let fr = keymap("fr");
    let refused = stage.input.set_own_keymap(&fr, stamp, &mut out);
    assert_eq!(refused, Err(InputRefusal::KeysHeld));
    stage.key(AGENT, LETTER, false);
    let own = virtual_device(1);
    stage.give(own, Some(&given("de")));
    stage.key(own, LETTER, true);
    // One held on another keymap is not in the way.
    let stamp = stage.stamps.next();
    let changed = stage.input.set_own_keymap(&fr, stamp, &mut out);
    assert_eq!((changed, &out[..]), (Ok(()), &[][..]));
    let told = stage.key(AGENT, LETTER, true);
    assert!(tells_a_keymap(&told), "{told:?}");
    assert_eq!(stage.now(), NONE);
}

#[test]
fn a_clients_keymap_is_refused_when_it_cannot_be_trusted() {
    let us = keymap("us");
    let text = us.text();
    let read = |bytes: &[u8], size| read_keymap(&file_of(bytes), size);
    assert!(read(text.as_bytes(), text.len()).is_ok());
    // What follows its first NUL is no part of it.
    let longer = format!("{text}\0nothing");
    assert!(read(longer.as_bytes(), longer.len()).is_ok());
    assert!(matches!(
        read(text.as_bytes(), text.len() + 1),
        Err(KeymapRefusal::Unread)
    ));
    for size in [0, MAX_GIVEN_KEYMAP + 1, usize::MAX] {
        assert!(matches!(
            read(text.as_bytes(), size),
            Err(KeymapRefusal::Size)
        ));
    }
    for bytes in [&b"xkb_keymap {\0"[..], b"\0", b"\xff\xfe", b"nothing"] {
        assert!(matches!(
            read(bytes, bytes.len()),
            Err(KeymapRefusal::Malformed)
        ));
    }
    // A pipe has no place to read from, and is not waited for.
    let (reader, _writer) = std::io::pipe().expect("a pipe");
    let reader = File::from(OwnedFd::from(reader));
    assert!(matches!(
        read_keymap(&reader, 10),
        Err(KeymapRefusal::Unread)
    ));
}

#[test]
fn the_keymaps_that_programs_send_are_taken() {
    // Whole, as most do; and short, as wtype.
    for layout in ["us", "fr,us,ru,de", "jp", "in", "ch", "cn"] {
        given(layout);
    }
    let short = "xkb_keymap {\n\
        xkb_keycodes \"(unnamed)\" {\nminimum = 8;\nmaximum = 10;\n<K1> = 9;\n};\n\
        xkb_types \"(unnamed)\" { include \"complete\" };\n\
        xkb_compatibility \"(unnamed)\" { include \"complete\" };\n\
        xkb_symbols \"(unnamed)\" {\nkey <K1> {[eacute]};\n};\n};\n";
    let by_names = "xkb_keymap {\n\
        xkb_keycodes { include \"evdev+aliases(qwerty)\" };\n\
        xkb_types { include \"complete\" };\n\
        xkb_compat { include \"complete\" };\n\
        xkb_symbols { include \"pc+us+fr(oss):2+inet(evdev)\" };\n};\n";
    for text in [short, by_names] {
        let read = read_keymap(&file_of(text.as_bytes()), text.len());
        assert!(read.is_ok(), "{read:?}");
    }
}

#[test]
fn characters_that_no_key_types_have_a_keymap_made_for_them() {
    let keysyms: Vec<Keysym> = "日本é".chars().map(Keysym::of_char).collect();
    let (made, keys) = GivenKeymap::typing(&keysyms).expect("made");
    let mut stage = Stage::new("us");
    stage.key(AGENT, LEFT_SHIFT, true);
    let typist = virtual_device(1);
    stage.give(typist, Some(&made));
    let mut told = Vec::new();
    for key in keys {
        told.extend(stage.key(typist, key, true));
        told.extend(stage.key(typist, key, false));
    }
    // As the client reads them.
    let mut typed = Vec::new();
    let mut state = None;
    for event in &told {
        match event {
            Event::Keymap(name) => {
                let text = stage.input.keymap_text(*name).expect("its text");
                let context = xkb::Context::new(xkb::CONTEXT_NO_ENVIRONMENT_NAMES);
                let keymap = xkb::Keymap::new_from_string(
                    &context,
                    text.to_owned(),
                    xkb::KEYMAP_FORMAT_TEXT_V1,
                    xkb::KEYMAP_COMPILE_NO_FLAGS,
                );
                state = Some(xkb::State::new(&keymap.expect("it compiles")));
            }
            Event::Modifiers { modifiers, .. } => assert_eq!(*modifiers, NONE),
            Event::Key {
                key, pressed: true, ..
            } => {
                let state = state.as_ref().expect("the keymap first");
                typed.push(state.key_get_one_sym(xkb::Keycode::new(key + 8)).raw());
            }
            _ => {}
        }
    }
    let wanted: Vec<u32> = keysyms.iter().map(|keysym| keysym.raw()).collect();
    assert_eq!(typed, wanted);
    // The Shift that the agent holds is still there.
    assert!(tells_a_keymap(&stage.gone(typist)));
    assert_eq!(stage.now(), depressed(SHIFT));

    assert!(GivenKeymap::typing(&[Keysym::of_char('a'); 247]).is_some());
    assert!(GivenKeymap::typing(&[Keysym::of_char('a'); 248]).is_none());
    assert!(GivenKeymap::typing(&[Keysym::NO_SYMBOL]).is_none());
}
