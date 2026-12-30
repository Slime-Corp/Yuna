//! Drags from one Wayland program to another on an agent's seat: what the source and the target
//! are told, and how a drag ends when a target leaves, is old, or cannot take it. The drags
//! between X11 and Wayland are in `x11_drags.rs`. Those an agent makes by MCP's `pointer` too, its
//! calls sent and answered as `yuna mcp` does ([`AgentDrag`]).

use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use wayland_client::protocol::wl_data_device_manager::DndAction;
use yuna::{BUTTON_LEFT, Compositor};
use yuna_types::{OutputId, SeatId, WindowId};

use crate::RED;
use crate::client::Client;
use crate::mcp::{Mcp, modern};
use crate::seats::{agent_seat, inside, settle, windows_of};
use crate::selection_client::{DragEvent, SelectionClient, SourceDragEvent};
use crate::x11_client::PATIENCE;

const TEXT: &str = "text/plain;charset=utf-8";

/// What a [`Drag`]'s source is told first: the drag, over the source's own window as it started,
/// left it for the target's, and no action is chosen.
const LEFT_ITS_OWN: SourceDragEvent = SourceDragEvent::Action(0);

/// How many data devices a program may have (`MAX_DEVICES_PER_CLIENT` in `selection/mod.rs`).
pub const MOST_DATA_DEVICES: usize = 8;

/// How many times a drag goes in a window and out of it, within one round: more than what Yuna keeps
/// for a program holds of the longest offers.
pub const BURST_OF_ENTRIES: usize = 30;

/// A place of an output that no window of these stories covers.
pub const OFF_EVERY_WINDOW: (f64, f64) = (1900.0, 1070.0);

/// The most types that a source may offer, of the longest names (`selection/protocol.rs`).
pub fn longest_types() -> Vec<String> {
    let name = |n| format!("application/x-yuna-long-{n:02}-{}", "a".repeat(228));
    (0..64).map(name).collect()
}

/// A Wayland program's drag of [`TEXT`], for a copy, in the hand on the source's own window, and
/// the window it goes to.
struct Drag {
    compositor: Compositor,
    seat: SeatId,
    source: SelectionClient,
    /// The index of the drag's source among its client's.
    dragged: usize,
    onto: WindowId,
}

/// Opens a drawn window of `client`, half an output wide at most, so that two show at once.
pub fn open(compositor: &mut Compositor, client: &mut Client) {
    let window = client.open_window(compositor);
    client.ack(window);
    client.attach(window, 640, 480, RED);
    client.commit(window);
    client.roundtrip(compositor);
    settle(compositor);
}

impl Drag {
    /// Starts a drag for a copy on a seat, once `target`, connected to it, opened its window there.
    fn start(target: impl FnOnce(&mut Compositor, SeatId)) -> Drag {
        Drag::start_for(DndAction::Copy, target)
    }

    /// [`Drag::start`], for `actions`.
    fn start_for(actions: DndAction, target: impl FnOnce(&mut Compositor, SeatId)) -> Drag {
        Drag::start_of(&[TEXT], actions, target)
    }

    /// [`Drag::start`], of `mime_types`, for `actions`.
    fn start_of(
        mime_types: &[&str],
        actions: DndAction,
        target: impl FnOnce(&mut Compositor, SeatId),
    ) -> Drag {
        let (mut compositor, seat) = agent_seat();
        let mut source = SelectionClient::connect_to(&mut compositor, seat);
        source.take_pointer(&mut compositor);
        open(&mut compositor, &mut source.client);
        target(&mut compositor, seat);
        let windows = windows_of(&compositor, seat);
        let mut drag = Drag {
            compositor,
            seat,
            source,
            dragged: 0,
            onto: windows[1],
        };
        drag.move_to(windows[0]);
        drag.button(true);
        drag.source.roundtrip(&mut drag.compositor);
        let origin = drag.source.client.window(0).surface.clone();
        let serial = drag.source.press_serial();
        drag.dragged = drag
            .source
            .start_drag_for(mime_types, Some(actions), &origin, serial);
        drag.source.roundtrip(&mut drag.compositor);
        drag
    }

    /// [`Drag::start`], onto a window of a program with a data device at `version`.
    fn start_onto(version: u32) -> (Drag, SelectionClient) {
        let mut target = None;
        let drag = Drag::start(|compositor, seat| {
            let mut client = SelectionClient::connect_at(compositor, seat, version);
            open(compositor, &mut client.client);
            target = Some(client);
        });
        (drag, target.expect("the target"))
    }

    fn move_to(&mut self, window: WindowId) {
        let (output, x, y) = inside(&self.compositor, window);
        self.compositor
            .pointer_move(self.seat, Some(output), x, y)
            .expect("a move");
    }

    fn button(&mut self, pressed: bool) {
        self.compositor
            .pointer_button(self.seat, BUTTON_LEFT, pressed)
            .expect("a button");
    }

    /// Moves the drag onto `target`'s window: the `enter`'s serial and offer.
    fn enter(&mut self, target: &mut SelectionClient) -> (u32, usize) {
        self.move_to(self.onto);
        target.roundtrip(&mut self.compositor);
        match target.state.drags.last() {
            Some(&DragEvent::Enter {
                serial,
                offer: Some(offer),
            }) => (serial, offer),
            other => panic!("the drag enters the target: {other:?}"),
        }
    }

    /// Moves the drag onto `target`'s window, which accepts it, and drops it there; its offer.
    fn drop_on(&mut self, target: &mut SelectionClient) -> usize {
        let (serial, offer) = self.enter(target);
        target.accept(offer, serial, Some(TEXT));
        target.roundtrip(&mut self.compositor);
        self.button(false);
        target.roundtrip(&mut self.compositor);
        assert!(target.state.drags.contains(&DragEvent::Drop));
        offer
    }

    /// What the source was told so far, in order.
    fn told(&mut self) -> &[SourceDragEvent] {
        self.source.roundtrip(&mut self.compositor);
        &self.source.source(self.dragged).drag
    }
}

/// A program with all the data devices that it may have keeps its connection as a drag of the longest
/// list of types goes in and out of its window over and over, before Yuna does anything else: each time,
/// it is given that list on each device.
#[test]
fn a_burst_of_entries_with_long_offers_is_written_as_it_comes() {
    let types = longest_types();
    let types: Vec<&str> = types.iter().map(String::as_str).collect();
    let mut target = None;
    let mut drag = Drag::start_of(&types, DndAction::Copy, |compositor, seat| {
        let mut client = SelectionClient::connect_to(compositor, seat);
        client.add_data_devices(MOST_DATA_DEVICES - 1);
        open(compositor, &mut client.client);
        target = Some(client);
    });
    let mut target = target.expect("the target");
    let (output, x, y) = inside(&drag.compositor, drag.onto);
    for _ in 0..BURST_OF_ENTRIES {
        for (x, y) in [(x, y), OFF_EVERY_WINDOW, (x, y)] {
            let moved = drag.compositor.pointer_move(drag.seat, Some(output), x, y);
            moved.expect("a move");
        }
    }
    settle(&mut drag.compositor);
    let read = target.try_roundtrip(&mut drag.compositor);
    read.expect("the target keeps its connection");
    let entered = matches!(target.state.drags.last(), Some(DragEvent::Enter { .. }));
    assert!(entered, "{:?}", target.state.drags.last());
}

/// The source is told each type its target accepts, and that it accepts none, beside the action
/// chosen: what its program shows under the pointer. Dropped, read and finished, it is told so.
#[test]
fn the_source_of_a_drag_is_told_what_its_target_accepts() {
    use SourceDragEvent::{Action, DropPerformed, Finished, Target};
    let (mut drag, mut target) = Drag::start_onto(3);
    let (serial, offer) = drag.enter(&mut target);
    // Each in a round of its own: of the answers of one round, the source is told the last.
    target.accept(offer, serial, None);
    target.roundtrip(&mut drag.compositor);
    target.set_actions(offer, DndAction::Copy, DndAction::Copy);
    target.roundtrip(&mut drag.compositor);
    target.accept(offer, serial, Some(TEXT));
    target.roundtrip(&mut drag.compositor);
    let copy = DndAction::Copy.bits();
    let answered = [
        LEFT_ITS_OWN,
        Target(None),
        Action(copy),
        Target(Some(TEXT.to_owned())),
    ];
    assert_eq!(drag.told(), answered);

    drag.button(false);
    target.roundtrip(&mut drag.compositor);
    let pipe = target.receive(offer, TEXT);
    target.roundtrip(&mut drag.compositor);
    drag.told();
    drag.source.answer(drag.dragged, b"Yuna");
    assert_eq!(pipe.read_all(), b"Yuna");
    target.finish(offer);
    target.roundtrip(&mut drag.compositor);
    assert_eq!(drag.told()[4..], [DropPerformed, Finished]);
}

/// A source whose program reads nothing as its drag is accepted and dropped finds the answer before the
/// drop, and the action that the target chose after it before the end: by it, it deletes what it moved.
#[test]
fn a_frozen_source_is_told_the_action_before_the_drop_and_before_the_end() {
    use SourceDragEvent::{Action, DropPerformed, Finished, Target};
    let both = DndAction::Copy | DndAction::Move;
    let mut target = None;
    let mut drag = Drag::start_for(both, |compositor, seat| {
        let mut client = SelectionClient::connect_to(compositor, seat);
        open(compositor, &mut client.client);
        target = Some(client);
    });
    let mut target = target.expect("the target");
    // Past what its socket holds.
    let own = windows_of(&drag.compositor, drag.seat)[0];
    let (output, x, y) = inside(&drag.compositor, own);
    for motion in 0..80_000 {
        let x = x + f64::from(motion % 20);
        let moved = drag.compositor.pointer_move(drag.seat, Some(output), x, y);
        moved.expect("a move");
        let round = drag.compositor.dispatch(Some(Duration::ZERO));
        round.expect("a round");
    }

    let (serial, offer) = drag.enter(&mut target);
    target.accept(offer, serial, Some(TEXT));
    target.set_actions(offer, both, DndAction::Copy);
    target.roundtrip(&mut drag.compositor);
    drag.button(false);
    target.roundtrip(&mut drag.compositor);
    target.set_actions(offer, both, DndAction::Move);
    target.finish(offer);
    target.roundtrip(&mut drag.compositor);
    let told = drag.told();
    let last = [
        Target(Some(TEXT.to_owned())),
        Action(DndAction::Copy.bits()),
        DropPerformed,
        Action(DndAction::Move.bits()),
        Finished,
    ];
    assert!(told.ends_with(&last), "{told:?}");
}

/// A target that finishes before the drop is left: the source, told so, could delete what it
/// moves while the drag is still in the hand. The drop and its finish then count.
#[test]
fn a_finish_before_the_drop_does_not_count() {
    use SourceDragEvent::{DropPerformed, Finished};
    let (mut drag, mut target) = Drag::start_onto(3);
    let (serial, offer) = drag.enter(&mut target);
    target.set_actions(offer, DndAction::Copy, DndAction::Copy);
    target.accept(offer, serial, Some(TEXT));
    target.finish(offer);
    target.roundtrip(&mut drag.compositor);
    assert!(!drag.told().contains(&Finished));

    drag.button(false);
    target.finish(offer);
    target.roundtrip(&mut drag.compositor);
    assert_eq!(drag.told()[3..], [DropPerformed, Finished]);
}

/// A target whose program leaves after the drop, before it finished, cancels the drag: its
/// source waits for no one.
#[test]
fn a_target_that_leaves_after_the_drop_cancels_the_drag() {
    use SourceDragEvent::{Cancelled, DropPerformed};
    let (mut drag, mut target) = Drag::start_onto(3);
    let (serial, offer) = drag.enter(&mut target);
    target.set_actions(offer, DndAction::Copy, DndAction::Copy);
    target.accept(offer, serial, Some(TEXT));
    target.roundtrip(&mut drag.compositor);
    drag.button(false);
    target.roundtrip(&mut drag.compositor);
    drop(target);
    settle(&mut drag.compositor);
    assert_eq!(drag.told()[3..], [DropPerformed, Cancelled]);
}

/// A target older than `finish`, version 2, is done with the drop once it destroys its offer:
/// the source is told the drag finished, not cancelled.
#[test]
fn a_target_older_than_finish_completes_the_drag_as_it_destroys_its_offer() {
    use SourceDragEvent::{DropPerformed, Finished, Target};
    let (mut drag, mut target) = Drag::start_onto(2);
    let offer = drag.drop_on(&mut target);
    target.destroy_offer(offer);
    target.roundtrip(&mut drag.compositor);
    let accepted = Target(Some(TEXT.to_owned()));
    let told = [LEFT_ITS_OWN, accepted, DropPerformed, Finished];
    assert_eq!(drag.told(), told);
}

/// A drag dropped on a program that takes no drags, without a data device, is cancelled.
#[test]
fn a_drop_on_a_program_without_a_data_device_is_cancelled() {
    let mut target = None;
    let mut drag = Drag::start(|compositor, seat| {
        let mut client = Client::connect_to(compositor, seat);
        open(compositor, &mut client);
        target = Some(client);
    });
    drag.move_to(drag.onto);
    drag.button(false);
    assert_eq!(drag.told(), [LEFT_ITS_OWN, SourceDragEvent::Cancelled]);
}

/// Two programs of a seat, each with its window, the pointer pressed on the first's.
struct Pressed {
    compositor: Compositor,
    seat: SeatId,
    windows: Vec<WindowId>,
    pressed: SelectionClient,
    other: SelectionClient,
}

impl Pressed {
    /// The first program's data device at `version`.
    fn at(version: u32) -> Pressed {
        let (mut compositor, seat) = agent_seat();
        let mut pressed = SelectionClient::connect_at(&mut compositor, seat, version);
        pressed.take_pointer(&mut compositor);
        open(&mut compositor, &mut pressed.client);
        let mut other = SelectionClient::connect_to(&mut compositor, seat);
        open(&mut compositor, &mut other.client);
        let mut scene = Pressed {
            windows: windows_of(&compositor, seat),
            compositor,
            seat,
            pressed,
            other,
        };
        scene.move_to(0, 0.0);
        scene.button(true);
        scene.roundtrip();
        scene
    }

    /// Moves the pointer `dx` into window `at`.
    fn move_to(&mut self, at: usize, dx: f64) {
        let (output, x, y) = inside(&self.compositor, self.windows[at]);
        self.compositor
            .pointer_move(self.seat, Some(output), x + dx, y)
            .expect("a move");
    }

    fn button(&mut self, pressed: bool) {
        self.compositor
            .pointer_button(self.seat, BUTTON_LEFT, pressed)
            .expect("a button");
    }

    fn roundtrip(&mut self) {
        self.pressed.roundtrip(&mut self.compositor);
        self.other.roundtrip(&mut self.compositor);
    }
}

/// A program names the press another was sent: it starts no drag, and nothing of its own is
/// dropped where the user clicks.
#[test]
fn a_program_does_not_drag_with_the_button_another_was_sent() {
    let mut scene = Pressed::at(3);
    let origin = scene.other.client.window(0).surface.clone();
    let press = scene.pressed.press_serial();
    let dragged = scene
        .other
        .start_drag_for(&[TEXT], Some(DndAction::Copy), &origin, press);
    scene.roundtrip();
    scene.move_to(0, 5.0);
    scene.button(false);
    scene.roundtrip();
    let told = &scene.pressed.state.drags;
    assert!(told.is_empty(), "{told:?}");
    let source = &scene.other.source(dragged).drag;
    assert!(!source.contains(&SourceDragEvent::DropPerformed));
}

/// While a program holds a button, a drag that names another serial than its press's is refused;
/// the press's own then starts one.
#[test]
fn a_drag_starts_with_the_serial_of_its_press_alone() {
    let mut scene = Pressed::at(3);
    let origin = scene.pressed.client.window(0).surface.clone();
    let press = scene.pressed.press_serial();
    let copy = Some(DndAction::Copy);
    for serial in [0, press.wrapping_sub(1), press.wrapping_add(1)] {
        scene.pressed.start_drag_for(&[TEXT], copy, &origin, serial);
    }
    scene.roundtrip();
    scene.move_to(0, 5.0);
    scene.roundtrip();
    let told = &scene.pressed.state.drags;
    assert!(told.is_empty(), "{told:?}");
    scene.pressed.start_drag_for(&[TEXT], copy, &origin, press);
    scene.roundtrip();
    scene.move_to(0, 7.0);
    scene.roundtrip();
    assert!(!scene.pressed.state.drags.is_empty());
}

/// A drag without a source is told to its own program alone, wherever it goes.
#[test]
fn a_drag_within_a_program_is_told_to_no_other() {
    let mut scene = Pressed::at(3);
    let origin = scene.pressed.client.window(0).surface.clone();
    let press = scene.pressed.press_serial();
    scene.pressed.start_local_drag(&origin, press);
    scene.roundtrip();
    for (at, dx) in [(0, 5.0), (1, 0.0), (1, 5.0), (0, 0.0), (1, 9.0)] {
        scene.move_to(at, dx);
    }
    scene.button(false);
    scene.roundtrip();
    let told = &scene.other.state.drags;
    assert!(told.is_empty(), "{told:?}");
    let own = &scene.pressed.state.drags;
    assert!(
        own.iter()
            .any(|event| matches!(event, DragEvent::Enter { offer: None, .. })),
        "{own:?}"
    );
}

/// A drag whose source offers no type is told to no program, and cancelled at the release.
#[test]
fn a_drag_that_offers_nothing_enters_no_program() {
    let mut scene = Pressed::at(3);
    let origin = scene.pressed.client.window(0).surface.clone();
    let press = scene.pressed.press_serial();
    let copy = Some(DndAction::Copy);
    let dragged = scene.pressed.start_drag_for(&[], copy, &origin, press);
    scene.roundtrip();
    for (at, dx) in [(0, 5.0), (1, 0.0), (1, 5.0)] {
        scene.move_to(at, dx);
    }
    scene.button(false);
    scene.roundtrip();
    assert_eq!(scene.pressed.state.drags, []);
    assert_eq!(scene.other.state.drags, []);
    let source = &scene.pressed.source(dragged).drag;
    assert_eq!(*source, [SourceDragEvent::Cancelled]);
}

/// A drag's icon that has another role, a window's surface, is a protocol error.
#[test]
fn a_drags_icon_has_no_other_role() {
    let mut scene = Pressed::at(3);
    let origin = scene.pressed.client.window(0).surface.clone();
    let press = scene.pressed.press_serial();
    scene.pressed.start_drag_with_icon(&origin, &origin, press);
    let error = scene.pressed.client.protocol_error(&mut scene.compositor);
    assert_eq!(
        (error.interface.as_str(), error.code),
        ("wl_data_device", 0)
    );
}

/// A program older than drags' actions drags to a newer one: the drag is a copy, all the older
/// protocol knew.
#[test]
fn a_drag_from_an_older_program_is_a_copy() {
    let mut scene = Pressed::at(2);
    let origin = scene.pressed.client.window(0).surface.clone();
    let press = scene.pressed.press_serial();
    scene.pressed.start_drag_for(&[TEXT], None, &origin, press);
    scene.roundtrip();
    scene.move_to(1, 0.0);
    scene.roundtrip();
    let Some(&DragEvent::Enter {
        serial,
        offer: Some(offer),
    }) = scene.other.state.drags.last()
    else {
        panic!("{:?}", scene.other.state.drags);
    };
    let both = DndAction::Copy | DndAction::Move;
    scene.other.set_actions(offer, both, DndAction::Move);
    scene.other.accept(offer, serial, Some(TEXT));
    scene.roundtrip();
    let copy = Some(DndAction::Copy.bits());
    assert_eq!(scene.other.state.offers[offer].action, copy);
    scene.button(false);
    scene.roundtrip();
    assert!(scene.other.state.drags.contains(&DragEvent::Drop));
}

/// The ways a target leaves a drag before its drop: it destroys its offer, or its program dies in
/// the round of the release, or before.
#[derive(Debug, Clone, Copy)]
enum Leaves {
    OfferDestroyed,
    Dead,
    LongDead,
}

/// A drag released where its target accepted it, then left, is cancelled: its source waits for no
/// end that never comes.
#[test]
fn a_target_that_left_before_the_drop_takes_none() {
    for leaves in [Leaves::OfferDestroyed, Leaves::Dead, Leaves::LongDead] {
        let (mut drag, mut target) = Drag::start_onto(3);
        let (serial, offer) = drag.enter(&mut target);
        target.set_actions(offer, DndAction::Copy, DndAction::Copy);
        target.accept(offer, serial, Some(TEXT));
        target.roundtrip(&mut drag.compositor);
        let ends = [SourceDragEvent::Finished, SourceDragEvent::Cancelled];
        match leaves {
            Leaves::OfferDestroyed => {
                target.destroy_offer(offer);
                target.roundtrip(&mut drag.compositor);
                // The drag is still in the hand.
                assert!(!drag.told().iter().any(|told| ends.contains(told)));
            }
            Leaves::Dead => drop(target),
            Leaves::LongDead => {
                drop(target);
                settle(&mut drag.compositor);
            }
        }
        drag.button(false);
        settle(&mut drag.compositor);
        let told = drag.told();
        assert_eq!(told.last(), Some(&ends[1]), "{leaves:?}: {told:?}");
    }
}

/// A target too slow, which accepts a drag that left its window meanwhile, is not heard: the
/// source would show that it may be dropped where it may not.
#[test]
fn a_target_that_accepts_once_the_drag_left_is_not_heard() {
    let (mut drag, mut target) = Drag::start_onto(3);
    let (serial, offer) = drag.enter(&mut target);
    let output = inside(&drag.compositor, drag.onto).0;
    drag.compositor
        .pointer_move(drag.seat, Some(output), 1900.0, 1070.0)
        .expect("a move off every window");
    // The target chose no action yet: leaving it changes nothing for the source.
    let left = [LEFT_ITS_OWN];
    assert_eq!(drag.told(), left);
    target.accept(offer, serial, Some(TEXT));
    target.set_actions(offer, DndAction::Copy, DndAction::Copy);
    target.roundtrip(&mut drag.compositor);
    assert_eq!(drag.told(), left, "once the target answered");
    drag.button(false);
    assert_eq!(drag.told().last(), Some(&SourceDragEvent::Cancelled));
}

/// The ways a source leaves its drag while it is in the hand, over a target that accepted it: its
/// program destroys it, the only way it has to give a drag up; the surface it started on goes; its
/// program dies.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SourceLeaves {
    Destroyed,
    SurfaceGone,
    Dead,
}

/// A drag whose source, surface or program goes is over there and then, as over an X11 window
/// (`x11_drags.rs`): its target is told it leaves, no drop follows the release, and a source still
/// there is cancelled.
#[test]
fn a_drag_ends_when_its_source_goes() {
    for leaves in [
        SourceLeaves::Destroyed,
        SourceLeaves::SurfaceGone,
        SourceLeaves::Dead,
    ] {
        let (mut drag, mut target) = Drag::start_onto(3);
        let (serial, offer) = drag.enter(&mut target);
        target.set_actions(offer, DndAction::Copy, DndAction::Copy);
        target.accept(offer, serial, Some(TEXT));
        target.roundtrip(&mut drag.compositor);
        // The refresh that follows the press gives the source's window the keyboard, and tells
        // the pointer's place again.
        settle(&mut drag.compositor);
        target.roundtrip(&mut drag.compositor);
        target.state.drags.clear();
        match leaves {
            SourceLeaves::Destroyed => drag.source.destroy_source(drag.dragged),
            SourceLeaves::SurfaceGone => {
                drag.source.client.close(0);
                drag.source.client.destroy_surface(0);
            }
            SourceLeaves::Dead => {
                let bystander = SelectionClient::connect_to(&mut drag.compositor, drag.seat);
                drop(std::mem::replace(&mut drag.source, bystander));
            }
        }
        drag.source.roundtrip(&mut drag.compositor);
        settle(&mut drag.compositor);
        target.roundtrip(&mut drag.compositor);
        let left = [DragEvent::Leave];
        assert_eq!(target.state.drags, left, "{leaves:?}, before a motion");

        let windows = windows_of(&drag.compositor, drag.seat);
        drag.move_to(*windows.last().expect("the target's window"));
        drag.button(false);
        settle(&mut drag.compositor);
        target.roundtrip(&mut drag.compositor);
        assert_eq!(target.state.drags, left, "{leaves:?}");
        if leaves == SourceLeaves::SurfaceGone {
            assert_eq!(drag.told().last(), Some(&SourceDragEvent::Cancelled));
        }
    }
}

/// From version 3, a target that accepts no type, or takes no action, is not dropped on, and the
/// source is told so.
#[test]
fn a_target_that_accepts_no_type_or_no_action_is_not_dropped_on() {
    for accepts_type in [false, true] {
        let (mut drag, mut target) = Drag::start_onto(3);
        let (serial, offer) = drag.enter(&mut target);
        if accepts_type {
            target.accept(offer, serial, Some(TEXT));
        } else {
            target.set_actions(offer, DndAction::Copy, DndAction::Copy);
        }
        target.roundtrip(&mut drag.compositor);
        drag.button(false);
        target.roundtrip(&mut drag.compositor);
        assert!(!target.state.drags.contains(&DragEvent::Drop));
        assert_eq!(drag.told().last(), Some(&SourceDragEvent::Cancelled));
    }
}

/// What the protocol forbids a target: to finish once it accepts nothing, to finish twice, to ask
/// anything of an offer finished, and to prefer two actions. Each ends the target alone, and the
/// source is told the drag's end.
#[test]
fn a_target_that_breaks_the_protocol_leaves_alone() {
    const INVALID_FINISH: u32 = 0;
    const INVALID_ACTION: u32 = 2;
    type Breaks = fn(&mut SelectionClient, usize, u32);
    let cases: [(Breaks, u32, SourceDragEvent); 4] = [
        (
            |target, offer, serial| {
                target.accept(offer, serial, None);
                target.finish(offer);
            },
            INVALID_FINISH,
            SourceDragEvent::Cancelled,
        ),
        (
            |target, offer, _| {
                target.finish(offer);
                target.finish(offer);
            },
            INVALID_FINISH,
            SourceDragEvent::Finished,
        ),
        (
            |target, offer, serial| {
                target.finish(offer);
                target.accept(offer, serial, Some(TEXT));
            },
            INVALID_FINISH,
            SourceDragEvent::Finished,
        ),
        (
            |target, offer, _| {
                let both = DndAction::Copy | DndAction::Move;
                target.set_actions(offer, both, both);
            },
            INVALID_ACTION,
            SourceDragEvent::Cancelled,
        ),
    ];
    for (breaks, code, end) in cases {
        let (mut drag, mut target) = Drag::start_onto(3);
        let (serial, offer) = drag.enter(&mut target);
        target.set_actions(offer, DndAction::Copy, DndAction::Copy);
        target.accept(offer, serial, Some(TEXT));
        target.roundtrip(&mut drag.compositor);
        drag.button(false);
        target.roundtrip(&mut drag.compositor);
        breaks(&mut target, offer, serial);
        let error = target.client.protocol_error(&mut drag.compositor);
        assert_eq!(
            (error.interface.as_str(), error.code),
            ("wl_data_offer", code)
        );
        settle(&mut drag.compositor);
        assert_eq!(drag.told().last(), Some(&end));
    }
}

/// A program that starts its drag once the pointer moved, as toolkits do, has the window under it
/// told at once, though the pointer moves no more; dropped there, the drag goes through. Started on
/// its own window, the drag enters that one.
#[test]
fn a_drag_enters_the_window_under_the_pointer_as_it_starts() {
    let (mut compositor, seat) = agent_seat();
    let mut source = SelectionClient::connect_to(&mut compositor, seat);
    source.take_pointer(&mut compositor);
    open(&mut compositor, &mut source.client);
    let mut target = SelectionClient::connect_to(&mut compositor, seat);
    open(&mut compositor, &mut target.client);
    let [from, onto] = windows_of(&compositor, seat)[..] else {
        panic!("two windows")
    };
    let mut drag = Drag {
        compositor,
        seat,
        source,
        dragged: 0,
        onto,
    };
    let start = |drag: &mut Drag| {
        let origin = drag.source.client.window(0).surface.clone();
        let serial = drag.source.press_serial();
        drag.dragged = drag
            .source
            .start_drag_for(&[TEXT], Some(DndAction::Copy), &origin, serial);
        drag.source.roundtrip(&mut drag.compositor);
    };
    drag.move_to(from);
    drag.button(true);
    drag.source.roundtrip(&mut drag.compositor);
    start(&mut drag);
    assert!(
        matches!(drag.source.state.drags[..], [DragEvent::Enter { .. }]),
        "on its own window: {:?}",
        drag.source.state.drags
    );
    drag.button(false);
    drag.source.roundtrip(&mut drag.compositor);

    drag.button(true);
    drag.source.roundtrip(&mut drag.compositor);
    drag.move_to(onto);
    drag.source.roundtrip(&mut drag.compositor);
    assert!(target.state.drags.is_empty());
    start(&mut drag);
    target.roundtrip(&mut drag.compositor);
    let Some(&DragEvent::Enter {
        serial,
        offer: Some(offer),
    }) = target.state.drags.last()
    else {
        panic!("the drag enters the target: {:?}", target.state.drags)
    };
    target.accept(offer, serial, Some(TEXT));
    target.set_actions(offer, DndAction::Copy, DndAction::Copy);
    target.roundtrip(&mut drag.compositor);
    drag.button(false);
    target.roundtrip(&mut drag.compositor);
    assert!(target.state.drags.contains(&DragEvent::Drop));
}

/// How long MCP's `release` waits at most for a drag to settle (`mcp/input.rs`).
pub(crate) const SETTLE_LIMIT: Duration = Duration::from_secs(1);

/// A place of a seat's pointer: an output, and logical units from its corner.
pub(crate) type Spot = (OutputId, f64, f64);

/// A seat an MCP server drives as an agent does, by its `pointer` tool, with its Wayland program.
pub(crate) struct AgentDrag {
    pub mcp: Mcp,
    pub seat: SeatId,
    pub wl: SelectionClient,
}

impl AgentDrag {
    /// `compositor`'s `seat`, its windows open, driven by MCP's calls from now on.
    pub(crate) fn new(compositor: Compositor, seat: SeatId, wl: SelectionClient) -> AgentDrag {
        AgentDrag {
            mcp: Mcp::serving(compositor),
            seat,
            wl,
        }
    }

    /// Runs the server's rounds, the Wayland program reading its events between them and
    /// accepting any drag that enters it if `accepts`, until `done` gives something.
    #[track_caller]
    pub(crate) fn until<T>(
        &mut self,
        what: &str,
        accepts: bool,
        mut done: impl FnMut(&mut AgentDrag, Vec<Value>) -> Option<T>,
    ) -> T {
        let deadline = Instant::now() + PATIENCE;
        let mut read = self.wl.state.drags.len();
        loop {
            let replies = self.mcp.replies();
            self.wl.read_events();
            while let Some(&event) = self.wl.state.drags.get(read) {
                read += 1;
                if let DragEvent::Enter {
                    serial,
                    offer: Some(offer),
                    ..
                } = event
                    && accepts
                {
                    self.wl.accept(offer, serial, Some(TEXT));
                    self.wl.set_actions(offer, DndAction::Copy, DndAction::Copy);
                    self.wl.client.send();
                }
            }
            if let Some(value) = done(self, replies) {
                return value;
            }
            assert!(Instant::now() < deadline, "{what}: not within {PATIENCE:?}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    pub(crate) fn settle(&mut self, how_long: Duration) {
        let end = Instant::now() + how_long;
        self.until("time passes", true, |_, _| {
            (Instant::now() >= end).then_some(())
        });
    }

    /// Sends request `id`, `pointer`'s `action`, at `spot` if one is given, without waiting.
    pub(crate) fn send(&mut self, id: u64, action: &str, spot: Option<Spot>) {
        let mut arguments = json!({"action": action});
        if let Some((output, x, y)) = spot {
            arguments["output"] = json!(output.0);
            arguments["x"] = json!(x);
            arguments["y"] = json!(y);
        }
        self.send_on(self.seat.0, id, arguments);
    }

    /// Sends request `id`, `pointer` with `arguments`, for `seat`, without waiting.
    pub(crate) fn send_on(&mut self, seat: u64, id: u64, mut arguments: Value) {
        arguments["seat"] = json!(seat);
        // These stories time the action itself, not what it changes (`watching.rs`).
        arguments["watch_ms"] = json!(0);
        let params = modern(json!({"name": "pointer", "arguments": arguments}));
        self.mcp.send(&json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params,
        }));
    }

    /// Makes `pointer` do `action`, at `spot` if one is given, and waits for its answer; returns how
    /// long it took.
    #[track_caller]
    pub(crate) fn pointer(
        &mut self,
        id: u64,
        action: &str,
        spot: Option<Spot>,
        accepts: bool,
    ) -> Duration {
        let sent = Instant::now();
        self.send(id, action, spot);
        self.until(action, accepts, |_, replies| {
            let reply = replies.into_iter().find(|reply| reply["id"] == json!(id))?;
            assert_ne!(reply["result"]["isError"], json!(true), "{reply}");
            Some(())
        });
        sent.elapsed()
    }
}

/// A Wayland window of [`AgentDrag`]'s program, and another beside it: their middles.
fn agent_over_two_windows() -> (AgentDrag, Spot, Spot) {
    let (mut compositor, seat) = agent_seat();
    let mut wl = SelectionClient::connect_to(&mut compositor, seat);
    wl.take_pointer(&mut compositor);
    open(&mut compositor, &mut wl.client);
    open(&mut compositor, &mut wl.client);
    let [from, onto] = [0, 1].map(|index| {
        let window = windows_of(&compositor, seat)[index];
        let (output, x, y) = inside(&compositor, window);
        (output, x, y)
    });
    (AgentDrag::new(compositor, seat, wl), from, onto)
}

/// An agent presses a Wayland window, then moves and releases, or releases at a place at once: its
/// program starts its drag once the pointer moved, as toolkits do, and the drag drops there.
#[test]
fn an_agents_release_drops_a_wayland_drag_started_at_the_motion() {
    for moves_first in [false, true] {
        let (mut agent, from, onto) = agent_over_two_windows();
        agent.pointer(1, "press", Some(from), true);
        agent.settle(Duration::from_millis(50));
        if moves_first {
            agent.send(2, "move", Some(onto));
            agent.send(3, "release", None);
        } else {
            agent.send(3, "release", Some(onto));
        }
        let sent = Instant::now();
        let early = agent.mcp.replies();
        assert_eq!(early.len(), usize::from(moves_first), "{early:?}");
        let origin = agent.wl.client.window(0).surface.clone();
        let serial = agent.wl.press_serial();
        let source = agent
            .wl
            .start_drag_for(&[TEXT], Some(DndAction::Copy), &origin, serial);
        agent.wl.client.send();
        agent.until("the release", true, |_, replies| {
            replies
                .iter()
                .any(|reply| reply["id"] == json!(3))
                .then_some(())
        });
        let took = sent.elapsed();
        assert!(took < SETTLE_LIMIT, "accepted, yet it took {took:?}");
        agent.until("the drop", true, |agent, _| {
            agent
                .wl
                .state
                .drags
                .contains(&DragEvent::Drop)
                .then_some(())
        });
        let told = &agent.wl.source(source).drag;
        assert!(!told.contains(&SourceDragEvent::Cancelled), "{told:?}");
    }
}

/// What becomes of a drag in the hand over a window that has not accepted it.
#[derive(Debug, Clone, Copy)]
enum Then {
    /// The window accepts it, later than a release waits for a drag to start.
    AcceptedLate,
    /// It is released off every window.
    LeavesForNothing,
    /// Its program destroys its source.
    SourceDestroyed,
}

/// An agent's release waits for the window under the drag to accept it. It waits no more for a
/// window the drag left, nor for a drag whose source is gone.
#[test]
fn an_agents_release_waits_for_the_window_under_a_wayland_drag() {
    for then in [
        Then::AcceptedLate,
        Then::LeavesForNothing,
        Then::SourceDestroyed,
    ] {
        let (mut agent, from, onto) = agent_over_two_windows();
        agent.pointer(1, "press", Some(from), false);
        agent.settle(Duration::from_millis(50));
        let origin = agent.wl.client.window(0).surface.clone();
        let serial = agent.wl.press_serial();
        let source = agent
            .wl
            .start_drag_for(&[TEXT], Some(DndAction::Copy), &origin, serial);
        agent.wl.client.send();
        // The `enter`s so far: its own window's, then the other's.
        let entered = |agent: &mut AgentDrag, nth: usize| {
            agent.until("the drag enters", false, |agent, _| {
                let told = agent.wl.state.drags.iter();
                told.filter_map(|event| match event {
                    DragEvent::Enter { serial, offer } => Some((*serial, (*offer)?)),
                    _ => None,
                })
                .nth(nth)
            })
        };
        entered(&mut agent, 0);
        agent.pointer(2, "move", Some(onto), false);
        let (serial, offer) = entered(&mut agent, 1);
        let sent = Instant::now();
        let end = match then {
            Then::AcceptedLate => {
                agent.send(3, "release", None);
                while sent.elapsed() < Duration::from_millis(400) {
                    assert!(agent.mcp.replies().is_empty(), "nothing accepted yet");
                    thread::sleep(Duration::from_millis(1));
                }
                agent.wl.accept(offer, serial, Some(TEXT));
                agent
                    .wl
                    .set_actions(offer, DndAction::Copy, DndAction::Copy);
                agent.wl.client.send();
                SourceDragEvent::DropPerformed
            }
            Then::LeavesForNothing => {
                let nothing = (onto.0, 1900.0, 1070.0);
                agent.pointer(3, "release", Some(nothing), false);
                assert!(sent.elapsed() < SETTLE_LIMIT, "{:?}", sent.elapsed());
                SourceDragEvent::Cancelled
            }
            Then::SourceDestroyed => {
                agent.wl.destroy_source(source);
                agent.wl.client.send();
                agent.pointer(3, "release", None, false);
                assert!(sent.elapsed() < SETTLE_LIMIT, "{:?}", sent.elapsed());
                continue;
            }
        };
        agent.until("the drag's end", false, |agent, _| {
            let told = &agent.wl.source(source).drag;
            told.contains(&end).then_some(())
        });
    }
}

/// An agent that holds a button on its program's window, another program's beside it, which reads
/// nothing and whose data device is at `version`; and the middle of that one.
fn agent_beside_a_frozen_window(version: u32) -> (AgentDrag, SelectionClient, Spot) {
    let (mut compositor, seat) = agent_seat();
    let mut wl = SelectionClient::connect_to(&mut compositor, seat);
    wl.take_pointer(&mut compositor);
    open(&mut compositor, &mut wl.client);
    let mut frozen = SelectionClient::connect_at(&mut compositor, seat, version);
    frozen.take_pointer(&mut compositor);
    open(&mut compositor, &mut frozen.client);
    let [from, onto] = [0, 1].map(|index| {
        let window = windows_of(&compositor, seat)[index];
        inside(&compositor, window)
    });
    // Past what its socket holds.
    for motion in 0..80_000 {
        let x = onto.1 + f64::from(motion % 50);
        compositor
            .pointer_move(seat, Some(onto.0), x, onto.2)
            .expect("the pointer moves");
        compositor.dispatch(Some(Duration::ZERO)).expect("a round");
    }

    let mut agent = AgentDrag::new(compositor, seat, wl);
    agent.pointer(1, "press", Some(from), false);
    agent.settle(Duration::from_millis(50));
    (agent, frozen, onto)
}

/// It waits too for a window whose program reads nothing as the drag comes over it, so that nothing
/// is told of it yet: once that program reads and accepts, the drop is its own.
#[test]
fn an_agents_release_waits_for_a_window_that_was_frozen_as_the_drag_came() {
    let (mut agent, mut frozen, onto) = agent_beside_a_frozen_window(3);
    let origin = agent.wl.client.window(0).surface.clone();
    let serial = agent.wl.press_serial();
    let source = agent
        .wl
        .start_drag_for(&[TEXT], Some(DndAction::Copy), &origin, serial);
    agent.wl.client.send();
    agent.settle(Duration::from_millis(50));
    agent.pointer(2, "move", Some(onto), false);
    let sent = Instant::now();
    agent.send(3, "release", None);
    while sent.elapsed() < Duration::from_millis(300) {
        assert!(agent.mcp.replies().is_empty(), "nothing accepted yet");
        thread::sleep(Duration::from_millis(1));
    }
    let (serial, offer) = agent.until("the drag enters", false, |_, _| {
        frozen.read_events();
        frozen.state.drags.iter().find_map(|event| match event {
            DragEvent::Enter { serial, offer } => Some((*serial, (*offer)?)),
            _ => None,
        })
    });
    frozen.accept(offer, serial, Some(TEXT));
    frozen.set_actions(offer, DndAction::Copy, DndAction::Copy);
    frozen.client.send();
    agent.until("the drop", false, |agent, _| {
        let told = &agent.wl.source(source).drag;
        told.contains(&SourceDragEvent::DropPerformed).then_some(())
    });
}

/// It does not wait for one that is never told of the drag: a drag within its own program.
#[test]
fn an_agents_release_waits_for_no_frozen_window_that_the_drag_offers_nothing() {
    let (mut agent, _frozen, onto) = agent_beside_a_frozen_window(3);
    let origin = agent.wl.client.window(0).surface.clone();
    let serial = agent.wl.press_serial();
    agent.wl.start_local_drag(&origin, serial);
    agent.wl.client.send();
    agent.settle(Duration::from_millis(50));
    agent.pointer(2, "move", Some(onto), false);
    let took = agent.pointer(3, "release", None, false);
    // One that waits does so from the move, just before.
    assert!(took < SETTLE_LIMIT / 2, "{took:?}");
}

/// Nor for one of a version that may never answer: it takes the drop without.
#[test]
fn an_agents_release_waits_for_no_frozen_window_that_need_not_answer() {
    let (mut agent, mut frozen, onto) = agent_beside_a_frozen_window(2);
    let origin = agent.wl.client.window(0).surface.clone();
    let serial = agent.wl.press_serial();
    let copy = Some(DndAction::Copy);
    agent.wl.start_drag_for(&[TEXT], copy, &origin, serial);
    agent.wl.client.send();
    agent.settle(Duration::from_millis(50));
    agent.pointer(2, "move", Some(onto), false);
    let took = agent.pointer(3, "release", None, false);
    assert!(took < SETTLE_LIMIT / 2, "{took:?}");
    agent.until("the drop", false, |_, _| {
        frozen.read_events();
        frozen.state.drags.contains(&DragEvent::Drop).then_some(())
    });
}

/// A program that asks for one drag after another with one press, faster than the program under the
/// pointer reads: the first goes on, the others are refused, and that program is not cut off
/// ([ADR-0131](../../../../docs/adr/0131-bounds-on-what-a-client-or-an-agent-may-ask.md)).
#[test]
fn a_program_starting_drags_without_end_makes_one_offer() {
    let mut scene = Pressed::at(3);
    scene.move_to(1, 0.0);
    scene.roundtrip();
    let types: Vec<String> = (0..64)
        .map(|n| format!("application/x-yuna-hostile-{n:02}-{}", "a".repeat(200)))
        .collect();
    let types: Vec<&str> = types.iter().map(String::as_str).collect();
    let origin = scene.pressed.client.window(0).surface.clone();
    let press = scene.pressed.press_serial();
    let copy = Some(DndAction::Copy);
    let source = scene.pressed.start_drag_for(&types, copy, &origin, press);
    // 200 offers of these types are some 3 MiB, three times what Yuna keeps for a client.
    for _ in 0..100 {
        scene.pressed.start_drag_again(source, &origin, press);
        scene.pressed.start_drag_again(source, &origin, press);
        scene.pressed.roundtrip(&mut scene.compositor);
    }
    let enters = |scene: &mut Pressed| {
        let read = scene.other.try_roundtrip(&mut scene.compositor);
        read.expect("the program under the pointer is not cut off");
        let told = scene.other.state.drags.iter();
        told.filter(|event| matches!(event, DragEvent::Enter { .. }))
            .count()
    };
    assert_eq!(enters(&mut scene), 1, "by the first drag");
    scene.move_to(1, 5.0);
    assert_eq!(enters(&mut scene), 1, "it goes on at the motion");
    assert_eq!(scene.other.state.drags.last(), Some(&DragEvent::Motion));
}

/// A program that can start no drag, having no data device, is released at once; so is a press
/// whose pointer did not move. One that could, and starts none, waits a little.
#[test]
fn an_agents_release_on_a_wayland_window_waits_only_where_a_drag_may_start() {
    let (mut agent, from, onto) = agent_over_two_windows();
    agent.pointer(1, "press", Some(from), true);
    let sent = Instant::now();
    agent.pointer(2, "release", Some(onto), true);
    let took = sent.elapsed();
    assert!(
        (Duration::from_millis(200)..SETTLE_LIMIT).contains(&took),
        "{took:?}"
    );
    agent.send(3, "press", None);
    agent.send(4, "release", None);
    assert_eq!(agent.mcp.replies().len(), 2, "no motion since the press");

    let (mut compositor, seat) = agent_seat();
    let mut plain = Client::connect_to(&mut compositor, seat);
    open(&mut compositor, &mut plain);
    let wl = SelectionClient::connect_to(&mut compositor, seat);
    let (output, x, y) = inside(&compositor, windows_of(&compositor, seat)[0]);
    let mut agent = AgentDrag::new(compositor, seat, wl);
    agent.send(5, "press", Some((output, x, y)));
    agent.send(6, "release", Some((output, x + 40.0, y)));
    assert_eq!(agent.mcp.replies().len(), 2, "no data device, no drag");
}
