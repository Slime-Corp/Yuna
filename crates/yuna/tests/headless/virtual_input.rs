//! The virtual keyboard and pointer of agents' seats
//! ([ADR-0089](../../../../docs/adr/0089-yuna-for-the-owners-other-projects.md),
//! [ADR-0078](../../../../docs/adr/0078-agents-seats-in-one-yuna-frozen-until-stage-2s-core.md)):
//! a driver drives its own seat's windows as Yuna's own input does, and the owner's seat has
//! neither.
//!
//! The compositor is `seats.rs`'s: an agent's seat, `agent-2`, with an output of 1920 × 1080 at
//! scale 1.

use std::path::Path;
use std::time::{Duration, Instant};

use yuna_core::{BUTTON_LEFT, Compositor, MAX_VIRTUAL_DEVICES_PER_CLIENT};
use yuna_ipc::{Departure, Event};
use yuna_types::WindowId;

use crate::input_client::{InputClient, InputEvent};
use crate::manual_compositor;
use crate::seats::{agent_seat, open, settle, windows_of};
use crate::virtual_input_client::{VirtualDriver, wait_for_keymaps};

const KEYBOARD_MANAGER: &str = "zwp_virtual_keyboard_manager_v1";
const POINTER_MANAGER: &str = "zwlr_virtual_pointer_manager_v1";
/// evdev's keys: X, and Q, which types `a` in a French layout.
const KEY_X: u32 = 45;
const KEY_Q: u32 = 16;

/// Where a point 10 units inside `window`'s top-left corner is, as a fraction of its seat's
/// outputs together, which are one output of 1920 × 1080 logical units here: what a driver's
/// absolute motion sends.
fn inside(compositor: &Compositor, window: WindowId) -> (u32, u32) {
    let rect = compositor
        .windows()
        .into_iter()
        .find(|description| description.id == window)
        .and_then(|description| description.rect)
        .expect("a placed window");
    let output = compositor
        .output_descriptions()
        .into_iter()
        .next()
        .expect("the seat's output")
        .rect;
    (
        (rect.x - output.x + 10.0) as u32,
        (rect.y - output.y + 10.0) as u32,
    )
}

const EXTENT: (u32, u32) = (1920, 1080);

fn presses(events: &[InputEvent]) -> usize {
    events
        .iter()
        .filter(|event| matches!(event, InputEvent::Button { pressed: true, .. }))
        .count()
}

fn no_input(events: &[InputEvent]) -> bool {
    events
        .iter()
        .all(|event| matches!(event, InputEvent::Keymap | InputEvent::Modifiers { .. }))
}

/// ADR-0058: the owner's seat is never offered the virtual keyboard or pointer; an agent's
/// seat's clients are offered both.
#[test]
fn the_owners_seat_is_offered_no_virtual_input() {
    let owner = VirtualDriver::connect(&mut manual_compositor());
    let (mut compositor, _) = agent_seat();
    let agent = VirtualDriver::connect(&mut compositor);
    for global in [KEYBOARD_MANAGER, POINTER_MANAGER] {
        assert!(
            !owner.state.globals.iter().any(|seen| seen == global),
            "the owner's client is offered {global}"
        );
        assert!(
            agent.state.globals.iter().any(|seen| seen == global),
            "{global}"
        );
    }
}

/// A driver clicks, scrolls and types in a window, which gets each event once; the client of the
/// window that had the keyboard gets nothing of it. A virtual keyboard's keys are read with its own
/// keymap, French here, and Yuna's own keys with the seat's `us` again, in turn.
#[test]
fn a_virtual_keyboard_and_pointer_drive_the_window_they_reach_alone() {
    let (mut compositor, _) = agent_seat();
    let mut on_a = InputClient::connect(&mut compositor, "agent-2");
    let mut other = InputClient::connect(&mut compositor, "agent-2");
    open(&mut on_a, &mut compositor);
    open(&mut other, &mut compositor);
    settle(&mut compositor);
    let [window_a, other_window] = windows_of(&compositor)[..] else {
        panic!("two windows");
    };
    assert_eq!(compositor.keyboard_window(), Some(other_window));
    let mut driver = VirtualDriver::connect(&mut compositor);
    let pointer = driver.add_pointer(None);
    let keyboard = driver.add_keyboard("agent-2", "fr");
    for client in [&mut on_a, &mut other] {
        client.roundtrip(&mut compositor);
        client.take_events();
    }

    driver.move_to(pointer, inside(&compositor, window_a), EXTENT);
    driver.button(pointer, BUTTON_LEFT, true);
    driver.button(pointer, BUTTON_LEFT, false);
    driver.wheel(pointer, 1);
    driver.roundtrip(&mut compositor);
    settle(&mut compositor);
    driver.key(keyboard, KEY_Q, true);
    driver.key(keyboard, KEY_Q, false);
    driver.roundtrip(&mut compositor);
    compositor.tap_keys("x").expect("Yuna's own key");
    driver.key(keyboard, KEY_Q, true);
    driver.key(keyboard, KEY_Q, false);
    driver.roundtrip(&mut compositor);

    for client in [&mut on_a, &mut other] {
        client.roundtrip(&mut compositor);
    }
    let events_a = on_a.take_events();
    assert_eq!(presses(&events_a), 1, "{events_a:?}");
    assert!(
        events_a
            .iter()
            .any(|event| matches!(event, InputEvent::Value120 { steps: 120, .. })),
        "{events_a:?}"
    );
    assert_eq!(on_a.state.typed, "axa");
    assert_eq!(compositor.keyboard_window(), Some(window_a));
    // The keyboard left it at the click: no key, no button, no motion.
    let events: Vec<InputEvent> = other
        .take_events()
        .into_iter()
        .filter(|event| !matches!(event, InputEvent::KeyboardLeave { .. }))
        .collect();
    assert!(no_input(&events), "{events:?}");
    assert_eq!(other.state.typed, "");
    compositor
        .check_popups_and_keyboard()
        .expect("the keyboards are sound");
}

/// Relative motion moves from where the pointer is, and stops at the edge of the seat's outputs,
/// as wlroots' cursor does; a pointer that never moved starts at its seat's first output's top-left
/// corner.
#[test]
fn relative_motion_starts_at_the_first_output_and_stops_at_the_edge() {
    let (mut compositor, _) = agent_seat();
    let output = compositor.outputs()[0];
    let mut driver = VirtualDriver::connect(&mut compositor);
    let pointer = driver.add_pointer(Some("agent-2"));
    driver.move_by(pointer, 30.0, 40.0);
    driver.roundtrip(&mut compositor);
    let at = compositor.pointer();
    assert_eq!((at.output, at.x, at.y), (Some(output), 30.0, 40.0));

    driver.move_to(pointer, (26, 26), EXTENT);
    driver.move_by(pointer, 5.0, 7.0);
    driver.move_by(pointer, -10_000.0, 0.0);
    driver.roundtrip(&mut compositor);
    let at = compositor.pointer();
    assert_eq!((at.output, at.x, at.y), (Some(output), 0.0, 33.0));
}

/// A driver that leaves with a button and a key held lets them go: its window gets their
/// releases, and the seat holds nothing after.
#[test]
fn a_driver_that_leaves_releases_what_it_held() {
    let (mut compositor, _) = agent_seat();
    let mut on_a = InputClient::connect(&mut compositor, "agent-2");
    open(&mut on_a, &mut compositor);
    settle(&mut compositor);
    let window_a = windows_of(&compositor)[0];
    let mut driver = VirtualDriver::connect(&mut compositor);
    let pointer = driver.add_pointer(None);
    let keyboard = driver.add_keyboard("agent-2", "us");
    driver.move_to(pointer, inside(&compositor, window_a), EXTENT);
    driver.button(pointer, BUTTON_LEFT, true);
    driver.key(keyboard, KEY_X, true);
    driver.roundtrip(&mut compositor);
    on_a.roundtrip(&mut compositor);
    on_a.take_events();

    drop(driver);
    compositor
        .dispatch(None)
        .expect("Yuna reads the driver leave");
    on_a.roundtrip(&mut compositor);
    let events = on_a.take_events();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, InputEvent::Button { pressed: false, .. })),
        "{events:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, InputEvent::Key { pressed: false, .. })),
        "{events:?}"
    );
    // Yuna's own press of the same button is no "held already": the seat holds nothing.
    compositor
        .pointer_button(BUTTON_LEFT, true)
        .expect("the button was released");
}

/// So does one that leaves while a keymap that it gave is read: that keymap, which no key of its
/// was to be read with, is given to no one.
#[test]
fn a_driver_that_leaves_while_its_keymap_is_read_releases_what_it_held() {
    let (mut compositor, _) = agent_seat();
    let mut on_a = InputClient::connect(&mut compositor, "agent-2");
    open(&mut on_a, &mut compositor);
    settle(&mut compositor);
    let mut driver = VirtualDriver::connect(&mut compositor);
    let keyboard = driver.add_keyboard("agent-2", "us");
    driver.key(keyboard, KEY_X, true);
    driver.roundtrip(&mut compositor);
    on_a.roundtrip(&mut compositor);
    on_a.take_events();

    driver.change_keymap(keyboard, "de");
    driver.client.send();
    drop(driver);
    compositor
        .dispatch(None)
        .expect("Yuna reads the driver leave");
    let readers = keymap_readers();
    wait_for_keymaps(&mut compositor);
    on_a.roundtrip(&mut compositor);
    let events = on_a.take_events();
    let released = |event: &InputEvent| matches!(event, InputEvent::Key { pressed: false, .. });
    assert!(events.iter().any(released), "{events:?}");
    let given = |event: &&InputEvent| matches!(event, InputEvent::Keymap);
    assert!(events.iter().filter(given).count() <= 1, "{events:?}");
    let deadline = Instant::now() + Duration::from_secs(20);
    while keymap_readers().iter().any(|it| readers.contains(it)) {
        assert!(Instant::now() < deadline, "its reader is reaped");
        compositor
            .dispatch(Some(Duration::from_millis(10)))
            .expect("the compositor dispatches");
    }
}

/// A driver that types with a keymap and leaves at once, as `wtype` does, has typed all the same.
#[test]
fn what_a_driver_typed_before_it_left_is_typed_with_its_keymap() {
    let (mut compositor, _) = agent_seat();
    let mut on_a = InputClient::connect(&mut compositor, "agent-2");
    open(&mut on_a, &mut compositor);
    settle(&mut compositor);
    let mut driver = VirtualDriver::connect(&mut compositor);
    let keyboard = driver.add_keyboard("agent-2", "fr");
    driver.key(keyboard, KEY_Q, true);
    driver.key(keyboard, KEY_Q, false);
    driver.client.send();
    drop(driver);
    compositor
        .dispatch(None)
        .expect("Yuna reads the driver leave");
    wait_for_keymaps(&mut compositor);
    on_a.roundtrip(&mut compositor);
    assert_eq!(on_a.state.typed, "a");
}

/// A process that never ends the reading of a keymap is ended: that keymap is refused, and the keys
/// behind it are read with the one before.
#[test]
fn keys_behind_a_keymap_that_is_never_read_are_typed_with_the_one_before() {
    use rustix::process::{Pid, Signal, kill_process};
    let (mut compositor, _) = agent_seat();
    let mut on_a = InputClient::connect(&mut compositor, "agent-2");
    open(&mut on_a, &mut compositor);
    settle(&mut compositor);
    let mut driver = VirtualDriver::connect(&mut compositor);
    let keyboard = driver.add_keyboard("agent-2", "us");
    driver.roundtrip(&mut compositor);

    // One that ended before it could be stopped is tried again.
    let is_in = |pid: &str, state: &str| {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status"));
        status.is_ok_and(|status| status.contains(&format!("State:\t{state}")))
    };
    let has_ended = |pid: &str| is_in(pid, "Z") || !Path::new(&format!("/proc/{pid}")).exists();
    let layouts = [("us", "q"), ("fr", "a")];
    let stopped = (0..100).find_map(|attempt| {
        wait_for_keymaps(&mut compositor);
        let before = keymap_readers();
        let (_, typed_before) = layouts[attempt % 2];
        driver.change_keymap(keyboard, layouts[(attempt + 1) % 2].0);
        driver.client.send();
        compositor.dispatch(None).expect("Yuna reads the keymap");
        let reader = keymap_readers()
            .into_iter()
            .find(|it| !before.contains(it))?;
        let pid = Pid::from_raw(reader.parse().ok()?)?;
        kill_process(pid, Signal::STOP).ok()?;
        // Given up while it still runs, it would be stopped later, and its keymap refused.
        let deadline = Instant::now() + Duration::from_secs(20);
        while !is_in(&reader, "T") && !has_ended(&reader) {
            assert!(Instant::now() < deadline, "its reader is stopped, or ends");
            std::thread::yield_now();
        }
        is_in(&reader, "T").then_some((reader, typed_before))
    });
    let (stopped, typed_before) = stopped.expect("a reader stopped before its end");
    on_a.state.typed.clear();
    driver.key(keyboard, KEY_Q, true);
    driver.key(keyboard, KEY_Q, false);
    driver.client.send();
    wait_for_keymaps(&mut compositor);
    on_a.roundtrip(&mut compositor);
    assert_eq!(on_a.state.typed, typed_before);
    let deadline = Instant::now() + Duration::from_secs(20);
    while keymap_readers().contains(&stopped) {
        assert!(Instant::now() < deadline, "its reader is reaped");
        compositor
            .dispatch(Some(Duration::from_millis(10)))
            .expect("the compositor dispatches");
    }
}

/// The processes that read a keymap for this thread's Yuna, those ended and not reaped too: another
/// test's Yuna may end before it reaps its own.
fn keymap_readers() -> Vec<String> {
    let children = std::fs::read_to_string("/proc/thread-self/children").expect("its children");
    let is_reader = |pid: &&str| {
        let name = std::fs::read_to_string(format!("/proc/{pid}/comm"));
        name.is_ok_and(|name| name.trim_end() == "yuna-keymap")
    };
    let children = children.split_whitespace();
    children.filter(is_reader).map(str::to_owned).collect()
}

/// A client that makes and destroys devices without end while a keymap that it gave is read is
/// ended, as one that types without end is.
#[test]
fn a_client_that_makes_devices_without_end_behind_a_keymap_is_ended() {
    let (mut compositor, _) = agent_seat();
    let mut driver = VirtualDriver::connect(&mut compositor);
    compositor.watch_events();
    driver.add_keyboard("agent-2", "us");
    for _ in 0..5_000 {
        let pointer = driver.add_pointer(None);
        driver.destroy_pointer(pointer);
    }
    driver.client.send();
    compositor.dispatch(None).expect("Yuna reads them");
    settle(&mut compositor);
    assert_eq!(departures(&mut compositor), [Departure::TooMuchWaiting]);
}

/// Why each client that left since the events were last taken did.
fn departures(compositor: &mut Compositor) -> Vec<Departure> {
    let events = compositor.take_events().into_iter();
    let left = events.filter_map(|event| match event {
        Event::ClientLeft { why, .. } => Some(why),
        _ => None,
    });
    left.collect()
}

/// A client that breaks the protocol is told as such, though its devices, going with it, pass what
/// may wait behind the keymap that it gave.
#[test]
fn a_client_ended_for_its_error_is_told_so_whatever_waits_behind_its_keymap() {
    let (mut compositor, _) = agent_seat();
    let mut driver = VirtualDriver::connect(&mut compositor);
    compositor.watch_events();
    let pointers: Vec<usize> = (0..20).map(|_| driver.add_pointer(None)).collect();
    driver.roundtrip(&mut compositor);
    driver.add_keyboard("agent-2", "us");
    // The most that waits is 4,096: these fit, and the ends of the devices do not.
    for step in 0..4_085 {
        driver.move_to(pointers[0], (step % 100, 5), EXTENT);
    }
    driver.axis_source_numbered(pointers[0], 99);
    driver.client.send();
    compositor.dispatch(None).expect("Yuna reads them");
    settle(&mut compositor);
    let left = departures(&mut compositor);
    assert!(
        matches!(left[..], [Departure::ProtocolError(_)]),
        "{left:?}"
    );
}

/// A program that reads nothing, under two keyboards that type in turn, each of which changes the
/// keymap, leaves once, for that reason.
#[test]
fn a_program_ended_for_the_keymaps_it_does_not_read_leaves_once() {
    let (mut compositor, _) = agent_seat();
    let mut frozen = InputClient::connect(&mut compositor, "agent-2");
    open(&mut frozen, &mut compositor);
    settle(&mut compositor);
    let mut driver = VirtualDriver::connect(&mut compositor);
    let keyboards = ["fr", "de"].map(|layout| driver.add_keyboard("agent-2", layout));
    driver.roundtrip(&mut compositor);
    wait_for_keymaps(&mut compositor);
    frozen.roundtrip(&mut compositor);
    compositor.watch_events();
    let many_keys = "a".repeat(1_000);
    while compositor.clients_not_reading() == 0 {
        compositor.type_text(&many_keys).expect("typed");
        compositor.dispatch(Some(Duration::ZERO)).expect("a round");
    }
    for _ in 0..100 {
        for keyboard in keyboards {
            driver.key(keyboard, KEY_Q, true);
            driver.key(keyboard, KEY_Q, false);
        }
    }
    driver.client.send();
    for _ in 0..3 {
        compositor.dispatch(Some(Duration::ZERO)).expect("a round");
    }
    assert_eq!(departures(&mut compositor), [Departure::NotReading]);
}

/// A client's devices past [`MAX_VIRTUAL_DEVICES_PER_CLIENT`] do nothing; those before act.
#[test]
fn devices_past_a_clients_cap_do_nothing() {
    let (mut compositor, _) = agent_seat();
    let mut on_a = InputClient::connect(&mut compositor, "agent-2");
    open(&mut on_a, &mut compositor);
    settle(&mut compositor);
    let window_a = windows_of(&compositor)[0];
    let mut driver = VirtualDriver::connect(&mut compositor);
    let pointers: Vec<usize> = (0..=MAX_VIRTUAL_DEVICES_PER_CLIENT)
        .map(|_| driver.add_pointer(None))
        .collect();
    driver.move_to(pointers[0], inside(&compositor, window_a), EXTENT);
    driver.roundtrip(&mut compositor);
    on_a.roundtrip(&mut compositor);
    on_a.take_events();

    let past = *pointers.last().expect("a pointer past the cap");
    driver.button(past, BUTTON_LEFT, true);
    driver.button(past, BUTTON_LEFT, false);
    driver.roundtrip(&mut compositor);
    on_a.roundtrip(&mut compositor);
    assert_eq!(presses(&on_a.take_events()), 0);

    let last_acting = pointers[MAX_VIRTUAL_DEVICES_PER_CLIENT - 1];
    driver.button(last_acting, BUTTON_LEFT, true);
    driver.button(last_acting, BUTTON_LEFT, false);
    driver.destroy_pointer(past);
    driver.roundtrip(&mut compositor);
    on_a.roundtrip(&mut compositor);
    assert_eq!(presses(&on_a.take_events()), 1);
}

/// A keymap whose size is told larger than its file, or larger than any keymap, is refused, and
/// Yuna serves on: it never reads past the client's file, which would end Yuna with SIGBUS, and
/// another keyboard of the same driver types.
#[test]
fn a_keymap_told_larger_than_its_file_is_refused() {
    let (mut compositor, _) = agent_seat();
    let mut on_a = InputClient::connect(&mut compositor, "agent-2");
    open(&mut on_a, &mut compositor);
    settle(&mut compositor);
    let mut driver = VirtualDriver::connect(&mut compositor);
    let lying = driver.add_keyboard_claiming("agent-2", "us", Some(1 << 20));
    let huge = driver.add_keyboard_claiming("agent-2", "us", Some(u32::MAX));
    driver.roundtrip(&mut compositor);
    for keyboard in [lying, huge] {
        driver.key(keyboard, KEY_X, true);
        driver.key(keyboard, KEY_X, false);
    }
    // The protocol ends a client whose keyboard has no keymap and sends a key: the driver's
    // own error, not Yuna's.
    let _ = driver.client.try_roundtrip(&mut compositor);
    let mut driver = VirtualDriver::connect(&mut compositor);
    let keyboard = driver.add_keyboard("agent-2", "us");
    driver.key(keyboard, KEY_X, true);
    driver.key(keyboard, KEY_X, false);
    driver.roundtrip(&mut compositor);
    on_a.roundtrip(&mut compositor);
    assert_eq!(on_a.state.typed, "x");
}

/// XKB's modifier masks in a `us` keymap: Shift and Caps Lock.
const SHIFT: u32 = 1;
const CAPS_LOCK: u32 = 2;

/// A virtual keyboard's `modifiers` request sets its seat's modifiers, as `pluto-input` sends
/// Shift around a key; a keyboard that leaves with Caps Lock on takes it with it, and Yuna's own
/// keys type small letters again. A keyboard with `no_keymap` reads its keys with the seat's own
/// keymap, whatever keymap another keyboard left.
#[test]
fn modifiers_go_with_their_keyboard_and_no_keymap_is_the_seats() {
    let (mut compositor, _) = agent_seat();
    let mut on_a = InputClient::connect(&mut compositor, "agent-2");
    open(&mut on_a, &mut compositor);
    settle(&mut compositor);
    let mut driver = VirtualDriver::connect(&mut compositor);
    let keyboard = driver.add_keyboard("agent-2", "us");
    driver.modifiers(keyboard, SHIFT, 0, 0);
    driver.key(keyboard, KEY_X, true);
    driver.key(keyboard, KEY_X, false);
    driver.modifiers(keyboard, 0, 0, 0);
    driver.key(keyboard, KEY_X, true);
    driver.key(keyboard, KEY_X, false);
    driver.modifiers(keyboard, 0, 0, CAPS_LOCK);
    driver.roundtrip(&mut compositor);
    driver.destroy_keyboard(keyboard);
    driver.roundtrip(&mut compositor);
    compositor.tap_keys("x").expect("Yuna's own key");
    on_a.roundtrip(&mut compositor);
    assert_eq!(on_a.state.typed, "Xxx");

    let french = driver.add_keyboard("agent-2", "fr");
    driver.key(french, KEY_Q, true);
    driver.key(french, KEY_Q, false);
    let plain = driver.add_keyboard_without_keymap("agent-2");
    driver.key(plain, KEY_Q, true);
    driver.key(plain, KEY_Q, false);
    driver.roundtrip(&mut compositor);
    on_a.roundtrip(&mut compositor);
    assert_eq!(on_a.state.typed, "Xxxaq");
}

/// A keyboard that sends a second keymap has its keys read with it from then on.
#[test]
fn a_keyboards_new_keymap_reads_its_next_keys() {
    let (mut compositor, _) = agent_seat();
    let mut on_a = InputClient::connect(&mut compositor, "agent-2");
    open(&mut on_a, &mut compositor);
    settle(&mut compositor);
    let mut driver = VirtualDriver::connect(&mut compositor);
    let keyboard = driver.add_keyboard("agent-2", "us");
    driver.key(keyboard, KEY_Q, true);
    driver.key(keyboard, KEY_Q, false);
    driver.change_keymap(keyboard, "fr");
    driver.key(keyboard, KEY_Q, true);
    driver.key(keyboard, KEY_Q, false);
    driver.roundtrip(&mut compositor);
    on_a.roundtrip(&mut compositor);
    assert_eq!(on_a.state.typed, "qa");
}

/// An absolute motion at the very end of its extent lands on the seat's output's last unit, not
/// past it, where no output is.
#[test]
fn an_absolute_motion_at_the_extents_end_stays_on_the_output() {
    let (mut compositor, _) = agent_seat();
    let mut driver = VirtualDriver::connect(&mut compositor);
    let pointer = driver.add_pointer(None);
    driver.move_to(pointer, EXTENT, EXTENT);
    driver.roundtrip(&mut compositor);
    let at = compositor.pointer();
    assert!(at.output.is_some(), "{at:?}");
    assert_eq!((at.x, at.y), (1919.0, 1079.0));
}

/// A virtual pointer's inputs are recorded as its client's device, and Yuna's own key after
/// them as the seat's: the seat's device comes back once the virtual device's event is handled
/// (ADR-0155).
#[test]
fn a_virtual_devices_inputs_are_recorded_as_its_own() {
    use yuna_core::{InputDevice, InputKind, PageLimits};
    let (mut compositor, a) = agent_seat();
    let mut on_a = InputClient::connect(&mut compositor, "agent-2");
    open(&mut on_a, &mut compositor);
    settle(&mut compositor);
    let window_a = windows_of(&compositor)[0];
    let output = compositor
        .output_descriptions()
        .into_iter()
        .find(|description| description.seat == a)
        .expect("the seat's output")
        .id;
    let limits = PageLimits {
        frames: 64,
        records: 256,
    };
    let before = compositor
        .frames(output, u64::MAX, limits)
        .expect("the seat's output")
        .next;
    let mut driver = VirtualDriver::connect(&mut compositor);
    let pointer = driver.add_pointer(None);
    driver.move_to(pointer, inside(&compositor, window_a), EXTENT);
    driver.button(pointer, BUTTON_LEFT, true);
    driver.button(pointer, BUTTON_LEFT, false);
    driver.roundtrip(&mut compositor);
    compositor.tap_keys("x").expect("Yuna's own key");
    // A frame of the output, to cover them.
    compositor.rearrange();
    settle(&mut compositor);

    let page = compositor
        .frames(output, before, limits)
        .expect("the seat's output");
    let recorded: Vec<(InputKind, bool)> = page
        .inputs
        .iter()
        .map(|input| (input.kind, input.device == InputDevice::Seat))
        .collect();
    assert_eq!(
        recorded,
        vec![
            (InputKind::Motion, false),
            (InputKind::Button, false),
            (InputKind::Button, false),
            (InputKind::Key, true),
            (InputKind::Key, true),
        ],
        "{page:?}"
    );
    assert!(page.inputs.iter().all(|input| input.call.is_none()));
}
