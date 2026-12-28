//! A seat, an agent's
//! ([ADR-0138](../../../../docs/adr/0138-agents-seats-one-seat-per-yuna-from-stage-2s-core.md),
//! [ADR-0095](../../../../docs/adr/0095-an-agents-seat-through-mcp-its-tools-input-keyboard-layouts-and-closing.md)):
//! a client sees its Yuna's one seat and its outputs, the pointer and the keyboard reach the window
//! they are on alone, a click focuses, text types through the keymap its client reads, a popup grab
//! and a drag take a press's serial their own client was given, and a seat that closes lets go of
//! everything first.
//!
//! The compositor serves an agent's seat, `agent-2`, with an output of 1920 × 1080 at scale 1.

use yuna::{
    AGENT_SEAT, BUTTON_LEFT, BUTTON_RIGHT, Compositor, Config, OWNER_SEAT, OutputMode, ServedSeat,
};
use yuna_types::{OutputId, SeatId, WindowId};

use crate::client::{Client, Parent, Placement};
use crate::input_client::{InputClient, InputEvent, Shape};
use crate::{RED, agents_compositor, manual_compositor, run_armed_deadlines};

/// The size of each test window's buffer, which is what the layout shows of it.
const WINDOW: (i32, i32) = (400, 300);

/// A compositor of an agent's seat with an output.
pub(crate) fn agent_seat() -> (Compositor, SeatId) {
    let mut compositor = agents_compositor();
    let mode = OutputMode::new(1920, 1080, 60.0, 1.0).expect("a mode");
    compositor
        .add_output(AGENT_SEAT, mode)
        .expect("the seat's output");
    (compositor, AGENT_SEAT)
}

/// An agent's seat numbered as the owner's, or an output or a window numbered 0, is refused at the
/// start, each by its own message.
#[test]
fn a_seat_or_an_id_out_of_range_is_refused_at_the_start() {
    let refusal = |config: Config| {
        Compositor::new(config)
            .err()
            .expect("the configuration is refused")
            .to_string()
    };
    let owners = refusal(Config {
        seat: ServedSeat::Agent(OWNER_SEAT),
        ..crate::of_an_agents_seat()
    });
    assert!(owners.contains("no agent's seat is numbered 1"), "{owners}");
    let zero = refusal(Config {
        first_id: 0,
        ..crate::of_an_agents_seat()
    });
    assert!(zero.contains("numbered 0"), "{zero}");
}

/// Opens a window of `input`'s client with a buffer of [`WINDOW`]'s size.
pub(crate) fn open(input: &mut InputClient, compositor: &mut Compositor) -> usize {
    let window = input.client.open_window(compositor);
    input.client.ack(window);
    input.client.attach(window, WINDOW.0, WINDOW.1, RED);
    input.client.commit(window);
    input.roundtrip(compositor);
    window
}

/// Runs every refresh due, twice over, so that outputs of two rates are all arranged.
pub(crate) fn settle(compositor: &mut Compositor) {
    run_armed_deadlines(compositor);
    run_armed_deadlines(compositor);
}

/// Seat `seat`'s windows, in the order they opened.
pub(crate) fn windows_of(compositor: &Compositor, seat: SeatId) -> Vec<WindowId> {
    compositor
        .windows()
        .into_iter()
        .filter(|window| window.seat == seat)
        .map(|window| window.id)
        .collect()
}

/// A point 10 units inside `window`'s top-left corner, on the output that shows it, in that
/// output's coordinates.
pub(crate) fn inside(compositor: &Compositor, window: WindowId) -> (OutputId, f64, f64) {
    let description = compositor
        .windows()
        .into_iter()
        .find(|description| description.id == window)
        .expect("the window");
    let output = description.output.expect("shown");
    let rect = description.rect.expect("placed");
    let output_rect = compositor
        .output_descriptions()
        .into_iter()
        .find(|description| description.id == output)
        .expect("the output")
        .rect;
    (
        output,
        rect.x - output_rect.x + 10.0,
        rect.y - output_rect.y + 10.0,
    )
}

/// Moves `seat`'s pointer inside `window` and clicks `button` there.
pub(crate) fn click(compositor: &mut Compositor, seat: SeatId, window: WindowId, button: u32) {
    let (output, x, y) = inside(compositor, window);
    compositor
        .pointer_move(seat, Some(output), x, y)
        .expect("the pointer moves");
    assert_eq!(compositor.pointer(seat).window, Some(window));
    compositor
        .pointer_button(seat, button, true)
        .expect("a press");
    compositor
        .pointer_button(seat, button, false)
        .expect("a release");
}

fn roundtrip_all(compositor: &mut Compositor, clients: &mut [&mut InputClient]) {
    for client in clients {
        client.roundtrip(compositor);
    }
}

/// The input events among `events`: pointer, keyboard and drag events, without the keymaps a
/// client is sent when it binds its keyboard.
fn input_events(events: &[InputEvent]) -> Vec<&InputEvent> {
    events
        .iter()
        .filter(|event| !matches!(event, InputEvent::Keymap))
        .collect()
}

/// The names of the outputs `client` was shown, in order.
fn output_names(client: &Client) -> Vec<&str> {
    let mut names: Vec<&str> = client
        .state
        .output_names
        .iter()
        .map(|(_, name)| name.as_str())
        .collect();
    names.sort_unstable();
    names
}

/// A client is shown its Yuna's one seat, the owner's or an agent's, and that seat's outputs; one
/// added later is announced to every client.
#[test]
fn a_client_sees_its_yunas_one_seat_and_its_outputs() {
    let mut owners = manual_compositor();
    let owner = InputClient::connect(&mut owners, OWNER_SEAT, "seat0");
    assert_eq!(owner.seat_names(), ["seat0"]);
    assert_eq!(output_names(&Client::connect(&mut owners)), ["HEADLESS-1"]);

    let (mut compositor, a) = agent_seat();
    let on_a = InputClient::connect(&mut compositor, a, "agent-2");
    assert_eq!(on_a.seat_names(), ["agent-2"]);
    let mut clients = [(); 2].map(|()| Client::connect_to(&mut compositor, a));
    let mode = OutputMode::new(1280, 720, 60.0, 1.0).expect("a mode");
    for client in &clients {
        assert_eq!(output_names(client), ["HEADLESS-1"]);
    }
    compositor.add_output(a, mode).expect("an output");
    for client in &mut clients {
        client.roundtrip(&mut compositor);
        client.roundtrip(&mut compositor);
        assert_eq!(output_names(client), ["HEADLESS-1", "HEADLESS-2"]);
    }
}

/// The pointer, its buttons and its wheel reach the client of the window under it alone, and the
/// keys that of the window focused: another client of the seat, its window drawn beside, gets
/// nothing. Input to a seat this Yuna does not serve, the owner's here, is refused, as on an
/// output it has not or off every output; and in the owner's Yuna, input by a command is refused to
/// the owner's seat.
#[test]
fn input_reaches_the_client_of_its_window_alone() {
    let (mut compositor, a) = agent_seat();
    let mut other = InputClient::connect(&mut compositor, a, "agent-2");
    let mut on_a = InputClient::connect(&mut compositor, a, "agent-2");
    open(&mut other, &mut compositor);
    open(&mut on_a, &mut compositor);
    settle(&mut compositor);
    roundtrip_all(&mut compositor, &mut [&mut on_a, &mut other]);
    let [other_window, window_a] = windows_of(&compositor, a)[..] else {
        panic!("two windows");
    };
    assert!(
        on_a.take_events()
            .iter()
            .any(|event| matches!(event, InputEvent::KeyboardEnter { .. }))
    );
    other.take_events();

    click(&mut compositor, a, window_a, BUTTON_LEFT);
    compositor.pointer_scroll(a, 0.0, 1.0).expect("a scroll");
    compositor.tap_keys(a, "x").expect("a tap");
    compositor.type_text(a, "é").expect("text typed");
    roundtrip_all(&mut compositor, &mut [&mut on_a, &mut other]);
    let events_a = on_a.take_events();
    let presses = events_a
        .iter()
        .filter(|event| matches!(event, InputEvent::Button { pressed: true, .. }))
        .count();
    assert_eq!(presses, 1, "{events_a:?}");
    assert!(
        events_a
            .iter()
            .any(|event| matches!(event, InputEvent::PointerEnter { .. }))
    );
    assert!(
        events_a
            .iter()
            .any(|event| matches!(event, InputEvent::Value120 { steps: 120, .. }))
    );
    assert_eq!(on_a.state.typed, "xé");
    let events = other.take_events();
    assert_eq!(input_events(&events), Vec::<&InputEvent>::new());
    assert_eq!(other.state.typed, "");

    // The other's turn: a click on its window, then, the keyboard moved there, a key.
    click(&mut compositor, a, other_window, BUTTON_LEFT);
    settle(&mut compositor);
    on_a.roundtrip(&mut compositor);
    on_a.take_events();
    compositor.tap_keys(a, "y").expect("a tap");
    roundtrip_all(&mut compositor, &mut [&mut on_a, &mut other]);
    assert_eq!(other.state.typed, "y");
    let events = on_a.take_events();
    assert_eq!(input_events(&events), Vec::<&InputEvent>::new());
    assert_eq!(on_a.state.typed, "xé");

    assert!(compositor.pointer_move(OWNER_SEAT, None, 1.0, 1.0).is_err());
    assert!(compositor.tap_keys(OWNER_SEAT, "a").is_err());
    let unknown = Some(OutputId(99));
    assert!(compositor.pointer_move(a, unknown, 1.0, 1.0).is_err());
    assert!(compositor.pointer_move(a, None, 1920.0, 0.0).is_err());
    assert!(compositor.pointer_move(a, None, f64::NAN, 0.0).is_err());
    compositor
        .check_windows()
        .expect("the shell agrees with the layout");
    compositor
        .check_popups_and_keyboard()
        .expect("the popups and the keyboards are sound");

    let mut owners = manual_compositor();
    assert!(owners.pointer_move(OWNER_SEAT, None, 1.0, 1.0).is_err());
    assert!(owners.tap_keys(OWNER_SEAT, "a").is_err());
}

/// A press focuses the window under it; the seat's keyboard follows at the next refresh, and a
/// key then reaches that window. The window under the pointer is told in the result.
#[test]
fn a_press_focuses_its_window_and_the_keyboard_follows_at_the_refresh() {
    let (mut compositor, a) = agent_seat();
    let mut first = InputClient::connect(&mut compositor, a, "agent-2");
    let mut second = InputClient::connect(&mut compositor, a, "agent-2");
    open(&mut first, &mut compositor);
    open(&mut second, &mut compositor);
    settle(&mut compositor);
    let [window_1, window_2] = windows_of(&compositor, a)[..] else {
        panic!("two windows");
    };
    assert_eq!(compositor.keyboard_window(a), Some(window_2));

    click(&mut compositor, a, window_1, BUTTON_LEFT);
    let focused = |compositor: &Compositor| {
        compositor
            .windows()
            .into_iter()
            .find(|window| window.focused && window.seat == a)
            .map(|window| window.id)
    };
    assert_eq!(
        compositor.keyboard_window(a),
        Some(window_2),
        "not before the refresh"
    );
    settle(&mut compositor);
    assert_eq!(focused(&compositor), Some(window_1));
    assert_eq!(compositor.keyboard_window(a), Some(window_1));
    compositor.type_text(a, "ok").expect("text typed");
    roundtrip_all(&mut compositor, &mut [&mut first, &mut second]);
    assert_eq!(
        (first.state.typed.as_str(), second.state.typed.as_str()),
        ("ok", "")
    );
    let pointer = compositor.pointer(a);
    assert_eq!(pointer.window, Some(window_1));
    assert_eq!(pointer.surface_position, Some((10.0, 10.0)));
    assert!(pointer.buttons.is_empty());
}

/// Text types through the seat's `us` keymap, Shift held where a character needs it, and reads
/// back the same through the keymaps the client was sent: a character `us` lacks comes with a
/// keymap of its own, then the seat's again. A tap holds its modifiers. Bad keys and too much
/// text are refused.
#[test]
fn text_types_through_the_keymaps_the_client_reads() {
    let (mut compositor, a) = agent_seat();
    let mut client = InputClient::connect(&mut compositor, a, "agent-2");
    open(&mut client, &mut compositor);
    settle(&mut compositor);
    client.roundtrip(&mut compositor);
    client.take_events();

    let text = "Hello, World!\t~ ç→😀 back to us.\n";
    compositor.type_text(a, text).expect("text typed");
    client.roundtrip(&mut compositor);
    // Return types a carriage return, as on every keyboard.
    assert_eq!(client.state.typed, text.replace('\n', "\r"));
    let keymaps = client
        .take_events()
        .iter()
        .filter(|event| matches!(event, InputEvent::Keymap))
        .count();
    // One run outside `us`, "ç→😀": its keymap, then the seat's again.
    assert_eq!(keymaps, 2);

    client.state.typed.clear();
    compositor.tap_keys(a, "ctrl+shift+t").expect("a tap");
    client.roundtrip(&mut compositor);
    let events = client.take_events();
    let keys: Vec<bool> = events
        .iter()
        .filter_map(|event| match event {
            InputEvent::Key { pressed, .. } => Some(*pressed),
            _ => None,
        })
        .collect();
    assert_eq!(keys, [true, true, true, false, false, false]);
    // Shift (1) and Control (4) held together.
    assert!(
        events.contains(&InputEvent::Modifiers { depressed: 5 }),
        "{events:?}"
    );
    assert!(events.last() == Some(&InputEvent::Modifiers { depressed: 0 }));

    assert!(compositor.key(a, "NoSuchKey", true).is_err());
    assert!(compositor.tap_keys(a, "ctrl+ctrl").is_err());
    compositor.key(a, "Return", true).expect("a press");
    assert!(compositor.key(a, "Return", true).is_err(), "held already");
    assert!(compositor.tap_keys(a, "Return").is_err(), "held already");
    compositor
        .key(a, "return", false)
        .expect("a release, any case");
    assert!(compositor.key(a, "Return", false).is_err(), "not held");
    assert!(
        compositor
            .type_text(a, &"a".repeat(yuna::MAX_TYPED + 1))
            .is_err()
    );
    // A key the text needs, held, refuses the whole text: nothing typed, no Shift left held.
    client.roundtrip(&mut compositor);
    client.state.typed.clear();
    compositor.key(a, "a", true).expect("a press");
    assert!(compositor.type_text(a, "bA").is_err());
    compositor.key(a, "a", false).expect("a release");
    assert!(
        compositor.key(a, "Shift_L", false).is_err(),
        "Shift is not held"
    );
    client.roundtrip(&mut compositor);
    assert_eq!(client.state.typed, "a");
}

/// A wheel step scrolls 15 units and 120ths of a step; the cursor a client asks with its
/// `enter` serial is what the pointer reports; a serial of no `enter` is ignored.
#[test]
fn the_wheel_scrolls_and_the_cursor_is_the_one_its_client_asked() {
    let (mut compositor, a) = agent_seat();
    let mut client = InputClient::connect(&mut compositor, a, "agent-2");
    open(&mut client, &mut compositor);
    settle(&mut compositor);
    let window = windows_of(&compositor, a)[0];
    let (output, x, y) = inside(&compositor, window);
    compositor
        .pointer_move(a, Some(output), x, y)
        .expect("a move");
    client.roundtrip(&mut compositor);
    assert_eq!(compositor.pointer(a).cursor, "default");
    let serial = client.pointer_enter_serial();
    client.set_cursor_shape(serial.wrapping_add(1000), Shape::Wait);
    client.roundtrip(&mut compositor);
    assert_eq!(compositor.pointer(a).cursor, "default", "a wrong serial");
    client.set_cursor_shape(serial, Shape::Text);
    client.roundtrip(&mut compositor);
    assert_eq!(compositor.pointer(a).cursor, "text");
    client.take_events();

    compositor.pointer_scroll(a, -1.0, 2.0).expect("a scroll");
    client.roundtrip(&mut compositor);
    let events = client.take_events();
    assert!(events.contains(&InputEvent::Axis {
        horizontal: false,
        value: 30.0
    }));
    assert!(events.contains(&InputEvent::Value120 {
        horizontal: false,
        steps: 240
    }));
    assert!(events.contains(&InputEvent::Axis {
        horizontal: true,
        value: -15.0
    }));
    assert!(events.contains(&InputEvent::Value120 {
        horizontal: true,
        steps: -120
    }));
    assert_eq!(events.last(), Some(&InputEvent::Frame));
    assert!(compositor.pointer_scroll(a, 0.0, 0.0).is_err());
    assert!(compositor.pointer_scroll(a, 0.0, 1e9).is_err());
}

/// A menu opened on a right press takes its grab with the press's serial; a click outside the
/// client's surfaces dismisses it. Another client that names that serial is refused its grab, its
/// popup dismissed: the serial went to no window of its own.
#[test]
fn a_popup_grab_takes_a_press_serial_its_client_was_given() {
    let (mut compositor, a) = agent_seat();
    let mut client = InputClient::connect(&mut compositor, a, "agent-2");
    let mut other = InputClient::connect(&mut compositor, a, "agent-2");
    let window = open(&mut client, &mut compositor);
    let other_window = open(&mut other, &mut compositor);
    settle(&mut compositor);
    let window_a = windows_of(&compositor, a)[0];
    client.roundtrip(&mut compositor);
    client.take_events();

    let (output, x, y) = inside(&compositor, window_a);
    compositor
        .pointer_move(a, Some(output), x, y)
        .expect("a move");
    compositor
        .pointer_button(a, BUTTON_RIGHT, true)
        .expect("a press");
    client.roundtrip(&mut compositor);
    let serial = client
        .take_events()
        .iter()
        .find_map(|event| match event {
            InputEvent::Button {
                pressed: true,
                serial,
                ..
            } => Some(*serial),
            _ => None,
        })
        .expect("the press");
    let placement = Placement::below_right((100, 80), (10, 10, 1, 1));
    let seat_a = client.wl_seat("agent-2");
    let menu = client
        .client
        .create_popup(Parent::Window(window), placement);
    client.client.grab_popup_on(menu, &seat_a, serial);
    client.client.commit_popup(menu);
    client.roundtrip(&mut compositor);
    client.client.ack_popup(menu);
    client.client.attach_popup(menu, 100, 80, RED);
    client.client.commit_popup(menu);
    client.roundtrip(&mut compositor);
    assert!(!client.client.popup(menu).done, "the grab is granted");
    compositor
        .pointer_button(a, BUTTON_RIGHT, false)
        .expect("a release");

    // The other client names the serial this one got.
    let seat_of_other = other.wl_seat("agent-2");
    let stolen = other
        .client
        .create_popup(Parent::Window(other_window), placement);
    other.client.grab_popup_on(stolen, &seat_of_other, serial);
    other.client.commit_popup(stolen);
    other.roundtrip(&mut compositor);
    assert!(
        other.client.popup(stolen).done,
        "the other client's grab is refused"
    );
    assert!(!client.client.popup(menu).done);

    // A click outside the client's surfaces ends the grab.
    compositor
        .pointer_move(a, Some(output), 1900.0, 1000.0)
        .expect("a move");
    compositor
        .pointer_button(a, BUTTON_LEFT, true)
        .expect("a press");
    compositor
        .pointer_button(a, BUTTON_LEFT, false)
        .expect("a release");
    client.roundtrip(&mut compositor);
    assert!(
        client.client.popup(menu).done,
        "dismissed by the click outside"
    );
    compositor
        .check_popups_and_keyboard()
        .expect("the popups and the keyboards are sound");
}

/// A drag started with a press's serial carries its offer to the seat's windows it crosses, and
/// drops where the button is released, the target having accepted it. A client that asks for
/// a drag with a serial another was given starts none.
#[test]
fn a_drag_crosses_its_seats_windows_and_never_starts_from_anothers_press() {
    let (mut compositor, a) = agent_seat();
    let mut source = InputClient::connect(&mut compositor, a, "agent-2");
    let mut target = InputClient::connect(&mut compositor, a, "agent-2");
    let mut other = InputClient::connect(&mut compositor, a, "agent-2");
    let source_window = open(&mut source, &mut compositor);
    open(&mut target, &mut compositor);
    let other_window = open(&mut other, &mut compositor);
    settle(&mut compositor);
    let [window_1, window_2, _] = windows_of(&compositor, a)[..] else {
        panic!("three windows");
    };
    roundtrip_all(&mut compositor, &mut [&mut source, &mut target, &mut other]);
    source.take_events();
    target.take_events();

    // The other client first: the pointer pressed on the source's window, it starts a drag with
    // that press's serial.
    let (output, x, y) = inside(&compositor, window_1);
    compositor
        .pointer_move(a, Some(output), x, y)
        .expect("a move");
    compositor
        .pointer_button(a, BUTTON_LEFT, true)
        .expect("a press");
    source.roundtrip(&mut compositor);
    let serial = source
        .take_events()
        .iter()
        .find_map(|event| match event {
            InputEvent::Button {
                pressed: true,
                serial,
                ..
            } => Some(*serial),
            _ => None,
        })
        .expect("the press");
    let other_surface = other.client.window(other_window).surface.clone();
    let stolen = other.start_drag(&other_surface, serial);
    other.roundtrip(&mut compositor);
    let (output_2, x_2, y_2) = inside(&compositor, window_2);
    compositor
        .pointer_move(a, Some(output_2), x_2, y_2)
        .expect("a move");
    target.roundtrip(&mut compositor);
    assert!(
        !target
            .take_events()
            .iter()
            .any(|event| matches!(event, InputEvent::DragEnter { .. })),
        "no drag crosses the windows"
    );
    compositor
        .pointer_button(a, BUTTON_LEFT, false)
        .expect("a release");
    other.roundtrip(&mut compositor);
    assert!(!other.state.sources[stolen].drop_performed);

    // Now the source's own drag.
    compositor
        .pointer_move(a, Some(output), x, y)
        .expect("a move");
    compositor
        .pointer_button(a, BUTTON_LEFT, true)
        .expect("a press");
    source.roundtrip(&mut compositor);
    let serial = source
        .take_events()
        .iter()
        .find_map(|event| match event {
            InputEvent::Button {
                pressed: true,
                serial,
                ..
            } => Some(*serial),
            _ => None,
        })
        .expect("the press");
    let origin = source.client.window(source_window).surface.clone();
    let drag = source.start_drag(&origin, serial);
    source.roundtrip(&mut compositor);
    compositor
        .pointer_move(a, Some(output_2), x_2, y_2)
        .expect("a move");
    target.roundtrip(&mut compositor);
    let enter_serial = target
        .take_events()
        .iter()
        .find_map(|event| match event {
            InputEvent::DragEnter { serial, .. } => Some(*serial),
            _ => None,
        })
        .expect("the drag enters the target");
    target.accept_drag(enter_serial);
    target.roundtrip(&mut compositor);
    compositor
        .pointer_button(a, BUTTON_LEFT, false)
        .expect("a release");
    roundtrip_all(&mut compositor, &mut [&mut source, &mut target]);
    assert!(target.take_events().contains(&InputEvent::Drop));
    let told = &source.state.sources[drag];
    // A drop is performed only once the target accepted a type and an action.
    assert!(told.drop_performed && !told.cancelled, "{told:?}");
}

/// Closing the seat releases the keys and buttons it holds, and its focus leaves, before its
/// clients are ended; then its windows and its outputs are gone, and no client connects any more.
#[test]
fn closing_a_seat_lets_go_of_everything_before_its_clients_end() {
    let (mut compositor, a) = agent_seat();
    let mut on_a = InputClient::connect(&mut compositor, a, "agent-2");
    open(&mut on_a, &mut compositor);
    settle(&mut compositor);
    let window_a = windows_of(&compositor, a)[0];
    let (output, x, y) = inside(&compositor, window_a);
    compositor
        .pointer_move(a, Some(output), x, y)
        .expect("a move");
    compositor
        .pointer_button(a, BUTTON_LEFT, true)
        .expect("a press");
    compositor.key(a, "Shift_L", true).expect("a press");
    on_a.roundtrip(&mut compositor);
    on_a.take_events();

    let pids = compositor.close_seat(a).expect("the seat closes");
    assert_eq!(
        pids,
        [std::process::id() as i32],
        "its one client, in this process"
    );
    on_a.read_until_closed();
    let events = on_a.take_events();
    let position = |wanted: fn(&InputEvent) -> bool| {
        events
            .iter()
            .position(wanted)
            .unwrap_or_else(|| panic!("missing in {events:?}"))
    };
    let key_up = position(|e| matches!(e, InputEvent::Key { pressed: false, .. }));
    let button_up = position(|e| matches!(e, InputEvent::Button { pressed: false, .. }));
    let keyboard_left = position(|e| matches!(e, InputEvent::KeyboardLeave { .. }));
    let pointer_left = position(|e| matches!(e, InputEvent::PointerLeave { .. }));
    assert!(
        key_up < keyboard_left && button_up < pointer_left,
        "{events:?}"
    );

    assert_eq!(windows_of(&compositor, a), Vec::new());
    assert_eq!(compositor.outputs(), Vec::new());
    assert_eq!(compositor.layout().seats(), [], "the layout keeps none");
    assert!(compositor.close_seat(a).is_err(), "closed already");
    assert!(compositor.connect_client_to(a).is_err(), "no seat");
    let refused = compositor
        .listen_for_seat(a, "never-made".into())
        .expect_err("no seat");
    assert!(refused.to_string().contains("no agent seat 2"), "{refused}");
    assert!(compositor.tap_keys(a, "x").is_err(), "no seat");
    settle(&mut compositor);
    crate::assert_rests(&mut compositor);
    compositor
        .check_windows()
        .expect("the shell agrees with the layout");
    compositor
        .check_popups_and_keyboard()
        .expect("the popups and the keyboards are sound");
    let mut owners = manual_compositor();
    assert!(owners.close_seat(OWNER_SEAT).is_err(), "never closed");
}

/// The serial of the last keyboard `enter` among `events`.
fn last_enter(events: &[InputEvent]) -> u32 {
    events
        .iter()
        .rev()
        .find_map(|event| match event {
            InputEvent::KeyboardEnter { serial, .. } => Some(*serial),
            _ => None,
        })
        .expect("a keyboard enter")
}

/// A token asked with a serial its client was given activates a window; one that another client
/// asks with that serial, for a window without the keyboard, is not valid and only marks the
/// window urgent. The clients of an agent's seat see `ext-data-control-v1`, as the owner's do.
#[test]
fn a_token_is_valid_for_the_client_its_serial_was_given_to() {
    let (mut compositor, a) = agent_seat();
    let mut other = InputClient::connect(&mut compositor, a, "agent-2");
    let mut on_a = InputClient::connect(&mut compositor, a, "agent-2");
    let other_first = open(&mut other, &mut compositor);
    let other_second = open(&mut other, &mut compositor);
    let first = open(&mut on_a, &mut compositor);
    let second = open(&mut on_a, &mut compositor);
    settle(&mut compositor);
    roundtrip_all(&mut compositor, &mut [&mut on_a, &mut other]);
    let [other_window, _, window_1, _] = windows_of(&compositor, a)[..] else {
        panic!("four windows");
    };
    let serial = last_enter(&on_a.take_events());
    let seat = on_a.wl_seat("agent-2");
    let valid = on_a
        .client
        .request_token_on(&mut compositor, &seat, serial, second);
    on_a.client.activate(&valid, first);
    on_a.roundtrip(&mut compositor);
    settle(&mut compositor);
    assert_eq!(compositor.keyboard_window(a), Some(window_1));
    assert!(!compositor.is_urgent(window_1));

    roundtrip_all(&mut compositor, &mut [&mut on_a]);
    let serial = last_enter(&on_a.take_events());
    let seat = other.wl_seat("agent-2");
    let stolen = other
        .client
        .request_token_on(&mut compositor, &seat, serial, other_second);
    other.client.activate(&stolen, other_first);
    other.roundtrip(&mut compositor);
    settle(&mut compositor);
    assert!(compositor.is_urgent(other_window));
    assert_eq!(compositor.keyboard_window(a), Some(window_1));

    let owner = InputClient::connect(&mut manual_compositor(), OWNER_SEAT, "seat0");
    let data_control = "ext_data_control_manager_v1".to_owned();
    assert!(on_a.state.globals.contains(&data_control));
    assert!(owner.state.globals.contains(&data_control));
}

/// Text the seat's keymap cannot type goes through injected keymaps, 64 characters each, the
/// clients flushed after each so that a long run never grows a client's buffer (ADR-0147): a run
/// of 130 goes through three, one of 64 through one, each followed by the seat's keymap again,
/// and the text arrives whole and in order.
#[test]
fn a_long_injected_run_types_whole_through_keymaps_of_64() {
    let (mut compositor, a) = agent_seat();
    let mut client = InputClient::connect(&mut compositor, a, "agent-2");
    open(&mut client, &mut compositor);
    settle(&mut compositor);
    client.roundtrip(&mut compositor);
    client.take_events();
    client.state.typed.clear();
    let text = format!("ab{}cd{}", "😀".repeat(130), "ç".repeat(64));
    compositor.type_text(a, &text).expect("text typed");
    client.roundtrip(&mut compositor);
    assert_eq!(client.state.typed, text);
    let keymaps = client
        .take_events()
        .iter()
        .filter(|event| matches!(event, InputEvent::Keymap))
        .count();
    assert_eq!(
        keymaps, 8,
        "an injected keymap and the seat's, for each of the four runs of 64 at most"
    );
}
