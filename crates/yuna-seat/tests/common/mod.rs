//! What the random tests and the fuzz target `input` share: a small world of windows, popups and
//! devices that drives a [`Seat`] from bytes, and clients that check that all they are told
//! follows from what they were told before.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use yuna_seat::{
    Device, DragId, DragRequest, Event, KeyInput, KeyboardId, KeyboardTarget, KeymapId,
    MAX_FINGERS, MAX_HELD_BUTTONS, MAX_HELD_KEYS, Modifiers, Origin, PopupRefusal, PopupRequest,
    Refusal, Scroll, ScrollSource, Seat, Space, Stamp, Target,
};
use yuna_types::{ClientId, Point, SurfaceId};

/// A step: what to do, then two bytes that say to what and how.
pub type Step = [u8; 3];
const CLIENTS: u64 = 3;
const MAX_WINDOWS: usize = 5;
/// The seat's own keyboard.
const OWN: KeyboardId = KeyboardId(0);

/// A surface of the world: a window, or a popup of one.
#[derive(Debug, Clone, Copy)]
struct Surface {
    id: SurfaceId,
    client: ClientId,
    corner: Point,
    size: f64,
    /// The window under a popup.
    root: Option<SurfaceId>,
}

/// The surfaces, the last on top.
#[derive(Debug, Clone, Default)]
struct Desktop(Vec<Surface>);

impl Space for Desktop {
    fn under(&mut self, place: Point) -> Option<Target> {
        let holds = |surface: &&Surface| {
            let (x, y) = (place.x - surface.corner.x, place.y - surface.corner.y);
            (0.0..surface.size).contains(&x) && (0.0..surface.size).contains(&y)
        };
        self.0.iter().rev().find(holds).map(|surface| Target {
            surface: surface.id,
            client: surface.client,
            origin: surface.corner,
        })
    }

    fn origin(&mut self, surface: SurfaceId) -> Option<Point> {
        let found = self.0.iter().find(|it| it.id == surface)?;
        Some(found.corner)
    }

    fn window(&mut self, surface: SurfaceId) -> Option<SurfaceId> {
        let found = self.0.iter().find(|it| it.id == surface)?;
        Some(found.root.unwrap_or(surface))
    }
}

/// A surface, and a place in it.
type At = (SurfaceId, Point);

/// What a client was told, and what it was sent since the start.
#[derive(Debug, Clone, PartialEq, Default)]
struct Client {
    pointer: Option<At>,
    unframed: bool,
    keyboard: Option<SurfaceId>,
    keys: Vec<u32>,
    modifiers: Modifiers,
    modifiers_owed: bool,
    drag: Option<(DragId, SurfaceId, Point)>,
    /// Its buttons, presses and releases, with the surface and the place it knew then.
    buttons: Vec<(u32, bool, Option<At>)>,
    /// The buttons whose release may come, each with whether the pointer has stayed on the surface.
    pressed: BTreeMap<u32, bool>,
    drops: Vec<(DragId, SurfaceId, Point)>,
    /// How far each surface was scrolled down, by source, since the pointer entered it.
    scrolled: BTreeMap<u8, f64>,
    /// The fingers on it, by the names that it was told.
    fingers: BTreeMap<u32, At>,
    touch_unframed: bool,
    /// The fingers put down and lifted, with the surface and the place it knew then.
    touches: Vec<(bool, At)>,
    cancels: u32,
}

impl Client {
    /// Whether it ends as `other`, which was told more often of what led there. What it was told
    /// of scrolling, and whether it holds a button for pressed, are checked after each step instead:
    /// `other` left surfaces that it never entered, and came back to one that it never left.
    fn ends_as(&self, other: &Client) -> bool {
        let compared = |client: &Client| Client {
            scrolled: BTreeMap::new(),
            pressed: BTreeMap::new(),
            ..client.clone()
        };
        compared(self) == compared(other)
    }

    /// Takes an event, which must follow from those before.
    fn take(&mut self, event: &Event) {
        let unframed = self.unframed;
        match event {
            Event::PointerEnter { surface, at, .. } => {
                assert_eq!(self.pointer, None, "entered twice");
                self.pointer = Some((*surface, *at));
                self.scrolled.clear();
                self.unframed = true;
            }
            Event::PointerLeave { surface, .. } => {
                assert_eq!(self.pointer.map(|(on, _)| on), Some(*surface), "left");
                assert!(!unframed, "a leave in the frame of another event");
                self.pointer = None;
                // A drag that starts then keeps the release for itself.
                self.pressed.values_mut().for_each(|stays| *stays = false);
                self.unframed = true;
            }
            Event::PointerMotion { at, .. } => {
                let (_, place) = self.pointer.as_mut().expect("a motion on a surface");
                *place = *at;
                self.unframed = true;
            }
            Event::PointerButton {
                button, pressed, ..
            } => {
                assert!(self.pointer.is_some(), "a button on a surface");
                if *pressed {
                    assert_ne!(self.pressed.insert(*button, true), Some(true), "twice");
                } else {
                    assert!(self.pressed.remove(button).is_some(), "not pressed");
                }
                self.buttons.push((*button, *pressed, self.pointer));
                self.unframed = true;
            }
            Event::PointerScroll { scroll, .. } => {
                assert!(self.pointer.is_some(), "a scroll on a surface");
                assert!(!unframed, "two sources in a frame");
                let says = [scroll.horizontal, scroll.vertical]
                    .iter()
                    .any(|along| along.value != 0.0 || along.steps_120 != 0 || along.stop);
                assert!(says, "a scroll of nothing");
                *self.scrolled.entry(source(scroll)).or_default() += scroll.vertical.value;
                self.unframed = true;
            }
            Event::PointerFrame { .. } => {
                assert!(unframed, "a frame of nothing");
                self.unframed = false;
            }
            Event::KeyboardEnter { surface, keys, .. } => {
                assert_eq!(self.keyboard, None, "entered twice");
                self.keyboard = Some(*surface);
                self.keys.clone_from(keys);
                self.modifiers_owed = true;
            }
            Event::KeyboardLeave { surface, .. } => {
                assert_eq!(self.keyboard, Some(*surface), "left");
                self.keyboard = None;
                self.keys.clear();
            }
            Event::Key { key, pressed, .. } => {
                assert!(self.keyboard.is_some() && !self.modifiers_owed);
                let held = self.keys.iter().position(|held| held == key);
                match held {
                    None if *pressed => self.keys.push(*key),
                    Some(index) if !*pressed => {
                        self.keys.remove(index);
                    }
                    _ => panic!("key {key} {pressed} with {:?} held", self.keys),
                }
            }
            Event::Modifiers { modifiers, .. } => {
                assert!(self.keyboard.is_some());
                self.modifiers = *modifiers;
                self.modifiers_owed = false;
            }
            Event::DragEnter {
                drag, surface, at, ..
            } => {
                assert_eq!(self.drag, None, "a drag entered twice");
                self.drag = Some((*drag, *surface, *at));
            }
            Event::DragMotion { drag, at, .. } => {
                let (on, _, place) = self.drag.as_mut().expect("a drag on a surface");
                assert_eq!(on, drag);
                *place = *at;
            }
            Event::DragLeave { drag, surface, .. } => {
                let (on, over, _) = self.drag.take().expect("a drag on a surface");
                assert_eq!((on, over), (*drag, *surface));
            }
            Event::DragDrop { drag, surface, .. } => {
                let over = self.drag.expect("a drag on a surface");
                assert_eq!((over.0, over.1), (*drag, *surface));
                self.drops.push(over);
            }
            Event::TouchDown {
                surface, id, at, ..
            } => {
                let put = (*surface, *at);
                assert_eq!(self.fingers.insert(*id, put), None, "its name is taken");
                self.touches.push((true, put));
                self.touch_unframed = true;
            }
            Event::TouchMotion { id, at, .. } => {
                let (_, place) = self.fingers.get_mut(id).expect("a finger down");
                assert_ne!(place, at, "a motion to where it is");
                *place = *at;
                self.touch_unframed = true;
            }
            Event::TouchUp { id, .. } => {
                let lifted = self.fingers.remove(id).expect("a finger down");
                self.touches.push((false, lifted));
                self.touch_unframed = true;
            }
            Event::TouchFrame { .. } => {
                assert!(self.touch_unframed, "a frame of nothing");
                self.touch_unframed = false;
            }
            Event::TouchCancel { .. } => {
                assert!(!self.fingers.is_empty(), "nothing to cancel");
                self.fingers.clear();
                self.touch_unframed = false;
                self.cancels += 1;
            }
            Event::Keymap(_) | Event::DismissPopups(_) | Event::DragEnded { .. } => {}
        }
        assert!(
            !unframed || !self.unframed || matches!(event, Event::Key { .. }),
            "{event:?} in a frame not ended"
        );
    }
}

/// What a press or a release is to be answered, by a device that `holds` it or not.
fn answer(holds: bool, pressed: bool, full: bool) -> Result<(), Refusal> {
    match (holds, pressed) {
        (true, true) => Err(Refusal::HeldAlready),
        (false, false) => Err(Refusal::NotHeld),
        (false, true) if full => Err(Refusal::TooMany),
        _ => Ok(()),
    }
}

fn source(scroll: &Scroll) -> u8 {
    match scroll.source {
        None => 0,
        Some(ScrollSource::Wheel) => 1,
        Some(ScrollSource::Finger) => 2,
        Some(ScrollSource::Continuous) => 3,
        Some(ScrollSource::WheelTilt) => 4,
    }
}

/// The client that an event is for, or none when it is for all or for the core.
fn client_of(event: &Event) -> Option<ClientId> {
    match event {
        Event::PointerEnter { client, .. }
        | Event::PointerLeave { client, .. }
        | Event::PointerMotion { client, .. }
        | Event::PointerButton { client, .. }
        | Event::PointerScroll { client, .. }
        | Event::PointerFrame { client }
        | Event::KeyboardEnter { client, .. }
        | Event::KeyboardLeave { client, .. }
        | Event::Key { client, .. }
        | Event::Modifiers { client, .. }
        | Event::DragEnter { client, .. }
        | Event::DragMotion { client, .. }
        | Event::DragLeave { client, .. }
        | Event::DragDrop { client, .. }
        | Event::TouchDown { client, .. }
        | Event::TouchMotion { client, .. }
        | Event::TouchUp { client, .. }
        | Event::TouchFrame { client }
        | Event::TouchCancel { client } => Some(*client),
        Event::Keymap(_) | Event::DismissPopups(_) | Event::DragEnded { .. } => None,
    }
}

/// How often the steps did what random ones do rarely: the tests check that they reach it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Reach {
    pub grabs: u32,
    pub nested_grabs: u32,
    /// Grabs that borrowed the keyboard from another window than theirs.
    pub borrowed: u32,
    pub dismissals: u32,
    pub drags: u32,
    pub drops: u32,
    pub enters_again: u32,
    pub ends: u32,
    pub withheld: u32,
    pub pinches: u32,
    pub cancels: u32,
    pub touches_that_dismiss: u32,
}

impl Reach {
    pub fn add(&mut self, other: Reach) {
        self.grabs += other.grabs;
        self.nested_grabs += other.nested_grabs;
        self.borrowed += other.borrowed;
        self.dismissals += other.dismissals;
        self.drags += other.drags;
        self.drops += other.drops;
        self.enters_again += other.enters_again;
        self.ends += other.ends;
        self.withheld += other.withheld;
        self.pinches += other.pinches;
        self.cancels += other.cancels;
        self.touches_that_dismiss += other.touches_that_dismiss;
    }
}

/// Runs the same steps on clients that stop reading at times and on clients that always read.
///
/// # Panics
///
/// When a client is told what cannot follow what it was told before, when one that reads does not
/// know what is true, or when the two runs end otherwise: not the same presses at the same places,
/// not the same drops, not the same knowledge.
pub fn frozen_or_not(steps: &[Step]) -> Reach {
    let frozen = World::run(steps, true);
    let reading = World::run(steps, false);
    let ids: BTreeSet<_> = frozen
        .clients
        .keys()
        .chain(reading.clients.keys())
        .collect();
    let nothing = Client::default();
    for id in ids {
        let frozen = frozen.clients.get(id).unwrap_or(&nothing);
        let reading = reading.clients.get(id).unwrap_or(&nothing);
        assert!(frozen.ends_as(reading), "{frozen:#?}\n{reading:#?}");
    }
    assert_eq!(frozen.seat.pointer_on(), reading.seat.pointer_on());
    frozen.reach
}

/// A seat, what is on screen, and the clients.
#[derive(Debug, Clone)]
struct World {
    seat: Seat,
    desktop: Desktop,
    clients: BTreeMap<ClientId, Client>,
    congested: BTreeSet<ClientId>,
    /// Whether clients stop reading when a step says so.
    freezes: bool,
    /// The keyboards, each with its modifiers.
    keyboards: BTreeMap<u64, u32>,
    /// Who holds which key of which keyboard, and which button, by the steps alone.
    keys_held: Vec<(u64, Device, u32)>,
    buttons_held: Vec<(Device, u32)>,
    fingers_down: Vec<(Device, u32)>,
    keymap_told: KeymapId,
    /// The latest serials given: those a client may answer.
    serials: Vec<(ClientId, u32)>,
    last_press: Option<(ClientId, u32)>,
    serial: u32,
    next: u64,
    dragging: Option<DragId>,
    /// How far each surface was scrolled since the start, by source.
    scrolled: BTreeMap<(SurfaceId, u8), f64>,
    /// The same, when the pointer last came to each surface that its client did not know it on.
    scrolled_before: BTreeMap<(SurfaceId, u8), f64>,
    /// The surface that the pointer was on after the last step, and those the clients knew.
    was_on: Option<SurfaceId>,
    was_told: BTreeMap<ClientId, Option<SurfaceId>>,
    /// The clients that hold a button for pressed which is theirs no more, until they are told that
    /// the pointer left.
    taken_from: BTreeSet<ClientId>,
    reach: Reach,
}

impl World {
    fn new(freezes: bool) -> World {
        let mut world = World {
            seat: Seat::new(OWN, KeymapId(0)),
            desktop: Desktop::default(),
            clients: BTreeMap::new(),
            congested: BTreeSet::new(),
            freezes,
            keyboards: BTreeMap::from([(OWN.0, 0)]),
            keys_held: Vec::new(),
            buttons_held: Vec::new(),
            fingers_down: Vec::new(),
            keymap_told: KeymapId(0),
            serials: Vec::new(),
            last_press: None,
            serial: 0,
            next: 1,
            dragging: None,
            scrolled: BTreeMap::new(),
            scrolled_before: BTreeMap::new(),
            was_on: None,
            was_told: BTreeMap::new(),
            taken_from: BTreeSet::new(),
            reach: Reach::default(),
        };
        world.open_window(0, 0);
        world.open_window(1, 0x55);
        world
    }

    /// Runs `steps`, checking after each, then has every client read.
    fn run(steps: &[Step], freezes: bool) -> World {
        let mut world = World::new(freezes);
        for &[what, a, b] in steps {
            world.step(what, a, b);
            world.check();
        }
        for client in std::mem::take(&mut world.congested) {
            world.drain(client);
        }
        world.check();
        world
    }

    fn stamp(&mut self) -> Stamp {
        self.serial += 1;
        Stamp {
            serial: self.serial,
            time: Duration::from_millis(u64::from(self.serial)),
        }
    }

    fn open_window(&mut self, client: u8, place: u8) {
        let id = SurfaceId(self.next);
        self.next += 1;
        self.desktop.0.push(Surface {
            id,
            client: ClientId(u64::from(client) % CLIENTS),
            corner: Point {
                x: f64::from(place & 15) * 10.0,
                y: f64::from(place >> 4) * 10.0,
            },
            size: 60.0,
            root: None,
        });
    }

    fn windows(&self) -> Vec<Surface> {
        let windows = self.desktop.0.iter().filter(|it| it.root.is_none());
        windows.copied().collect()
    }

    fn device(a: u8) -> Device {
        // A person's first device half the time, so that releases meet their press.
        let (origin, number) = match a & 7 {
            0..=3 => (Origin::Person, 0),
            4 => (Origin::Person, 1),
            5 | 6 => (Origin::Agent, 0),
            _ => (Origin::Client(ClientId(0)), 0),
        };
        Device { origin, number }
    }

    fn step(&mut self, what: u8, a: u8, b: u8) {
        let stamp = self.stamp();
        let mut out = Vec::new();
        let device = World::device(a);
        // What a client that stopped reading must not be sent, however long it lasts.
        let mut silent = false;
        if (224..=253).contains(&what) {
            self.touch(what, device, (a >> 3, b));
            return;
        }
        match what % 32 {
            0..=5 => {
                silent = true;
                let place = Point {
                    x: f64::from(a),
                    y: f64::from(b),
                };
                self.seat
                    .move_pointer(place, stamp, &mut self.desktop, &mut out);
            }
            6..=11 => {
                let button = u32::from(b % 5 / 3);
                self.button(device, button, what % 2 == 0, stamp, &mut out);
            }
            12 => {
                silent = true;
                let mut scroll = Scroll {
                    source: [
                        None,
                        Some(ScrollSource::Wheel),
                        Some(ScrollSource::Finger),
                        Some(ScrollSource::Continuous),
                    ][usize::from(a & 3)],
                    ..Scroll::default()
                };
                scroll.vertical.value = f64::from(b as i8);
                if let Some(on) = self.seat.pointer_on() {
                    let owed = (on.surface, source(&scroll));
                    *self.scrolled.entry(owed).or_default() += scroll.vertical.value;
                }
                self.seat.scroll(scroll, stamp, &mut out);
            }
            13 => {
                // A window moves, or comes to the front, under a pointer at rest.
                silent = true;
                if !self.desktop.0.is_empty() {
                    let index = usize::from(a) % self.desktop.0.len();
                    if b & 1 == 0 {
                        self.desktop.0[index].corner.x += f64::from(b as i8);
                    } else {
                        let surface = self.desktop.0.remove(index);
                        self.desktop.0.push(surface);
                    }
                }
                self.seat.look_again(stamp, &mut self.desktop, &mut out);
            }
            14..=17 => self.key(device, b, what % 2 == 0, stamp, &mut out),
            18 => {
                let id = u64::from(a) % 3;
                if let Some(modifiers) = self.keyboards.get_mut(&id) {
                    *modifiers = u32::from(b & 3);
                    let modifiers = modifiers_of(*modifiers);
                    let _ = self
                        .seat
                        .set_modifiers(KeyboardId(id), modifiers, stamp, &mut out);
                    if modifiers != Modifiers::default() {
                        assert_eq!(self.seat.keyboard(), KeyboardId(id), "modifiers use it");
                    }
                }
            }
            19 => {
                let id = u64::from(a) % 3;
                if b & 3 != 0 {
                    self.keyboards.entry(id).or_insert(0);
                    self.seat.add_keyboard(KeyboardId(id), KeymapId(id));
                } else if id != OWN.0 && self.keyboards.remove(&id).is_some() {
                    self.keys_held.retain(|(keyboard, ..)| *keyboard != id);
                    self.seat.remove_keyboard(KeyboardId(id), stamp, &mut out);
                }
            }
            20 => {
                let modifiers = modifiers_of(self.keyboards[&OWN.0]);
                let keymap = KeymapId(10 + u64::from(a & 1));
                let set = self
                    .seat
                    .set_keymap(OWN, keymap, modifiers, stamp, &mut out);
                assert_eq!(set, Ok(()));
            }
            21 | 22 => {
                let windows = self.windows();
                let wanted = windows
                    .get(usize::from(a) % (windows.len() + 1))
                    .map(|window| KeyboardTarget {
                        surface: window.id,
                        client: window.client,
                    });
                self.seat
                    .set_keyboard(wanted, stamp, &mut self.desktop, &mut out);
            }
            23 => self.open_popup(a, b, stamp, &mut out),
            24 | 25 => {
                // A drag, most often from the last button pressed, else from one of the latest serials.
                let latest = self.serials.len().saturating_sub(1 + usize::from(a >> 6));
                let serial = self.serials.get(latest).copied();
                if let Some((client, serial)) = self.last_press.filter(|_| b & 7 != 0).or(serial) {
                    let request = DragRequest {
                        drag: DragId(self.next),
                        client,
                        serial,
                    };
                    self.next += 1;
                    let started = self
                        .seat
                        .start_drag(request, stamp, &mut self.desktop, &mut out);
                    if started.is_ok() {
                        self.reach.drags += 1;
                        // Those with nothing pressed, or that read, are taken out at the check.
                        self.taken_from.extend(self.clients.keys());
                        self.dragging = Some(request.drag);
                    }
                }
            }
            26 => {
                if let Some(drag) = self.dragging {
                    self.seat
                        .cancel_drag(drag, stamp, &mut self.desktop, &mut out);
                    assert_eq!(self.seat.drag(), None);
                }
            }
            27 => {
                if self.windows().len() < MAX_WINDOWS {
                    self.open_window(a, b);
                    self.seat.look_again(stamp, &mut self.desktop, &mut out);
                }
            }
            28 => {
                if !self.desktop.0.is_empty() {
                    let index = usize::from(a) % self.desktop.0.len();
                    let gone = self.desktop.0.remove(index);
                    self.forget(gone.id);
                    self.seat
                        .surface_gone(gone.id, stamp, &mut self.desktop, &mut out);
                }
            }
            29 => {
                let client = ClientId(u64::from(a) % CLIENTS);
                if b & 7 == 0 {
                    self.desktop.0.retain(|surface| surface.client != client);
                    self.clients.remove(&client);
                    self.congested.remove(&client);
                    // Another may come under its number: nothing was taken from that one.
                    self.taken_from.remove(&client);
                    self.seat
                        .client_gone(client, stamp, &mut self.desktop, &mut out);
                    assert!(out.iter().all(|event| client_of(event) != Some(client)));
                }
            }
            30 => {
                let client = ClientId(u64::from(a) % CLIENTS);
                if self.freezes && b & 3 != 0 && self.congested.insert(client) {
                    self.seat.congested(client);
                } else if self.freezes && b & 3 == 0 && self.congested.remove(&client) {
                    self.drain(client);
                }
            }
            // The session is locked, one device's going in four.
            _ if b & 3 == 0 => {
                self.reach.ends += 1;
                // As after a drag's start; but the pointer may enter again the surface that it was
                // on, which it leaves for the client that a button is taken from, if that one knew
                // it there: one frozen since before enters it once, with what is scrolled there.
                let is_taken_from = self.seat.pointer_on().is_some_and(|on| {
                    self.clients.get(&on.client).is_some_and(|client| {
                        client.pointer.is_some_and(|(known, _)| known == on.surface)
                            && client.pressed.values().any(|stays| *stays)
                    }) && !self.taken_from.contains(&on.client)
                });
                if is_taken_from {
                    self.was_on = None;
                }
                self.taken_from.extend(self.clients.keys());
                self.seat.end_grabs(stamp, &mut self.desktop, &mut out);
                assert_eq!(self.seat.drag(), None);
                assert!(self.seat.popups().is_empty());
            }
            _ => self.device_gone(device),
        }
        self.take(&out, silent);
    }

    fn button(
        &mut self,
        device: Device,
        button: u32,
        pressed: bool,
        stamp: Stamp,
        out: &mut Vec<Event>,
    ) {
        let holds = self.buttons_held.contains(&(device, button));
        let full = self.buttons_held.len() >= MAX_HELD_BUTTONS;
        let done = self
            .seat
            .button(device, button, pressed, stamp, &mut self.desktop, out);
        assert_eq!(done, answer(holds, pressed, full));
        if done.is_ok() {
            self.buttons_held.retain(|held| *held != (device, button));
            if pressed {
                self.buttons_held.push((device, button));
            }
        }
    }

    /// Two fingers of `device` at most, `a` saying which, do at once what `what` says, at or near `b`.
    fn touch(&mut self, what: u8, device: Device, (a, b): (u8, u8)) {
        // A finger that moves alone tells a frozen client nothing.
        let silent = (232..=241).contains(&what);
        let first = u32::from(a & 3);
        let place = |finger: u32| Point {
            x: f64::from(b & 15) * 14.0 + 30.0 * f64::from(finger - first),
            y: f64::from(b >> 4) * 14.0,
        };
        let count = 1 + u32::from(a >> 2 & 1);
        for finger in first..first + count {
            let held = (device, finger);
            let holds = self.fingers_down.contains(&held);
            let full = self.fingers_down.len() >= MAX_FINGERS;
            let (stamp, mut events) = (self.stamp(), Vec::new());
            let out = &mut events;
            let (seat, space, at) = (&mut self.seat, &mut self.desktop, place(finger));
            match what {
                224..=231 => {
                    let had_popups = !seat.popups().is_empty();
                    let done = seat.finger_down(device, finger, at, stamp, space, out);
                    assert_eq!(done, answer(holds, true, full));
                    if done.is_ok() {
                        self.fingers_down.push(held);
                        let dismissed = had_popups && self.seat.popups().is_empty();
                        self.reach.touches_that_dismiss += u32::from(dismissed);
                    }
                }
                232..=241 => {
                    let done = seat.finger_moves(device, finger, at, stamp, space, out);
                    assert_eq!(done, answer(holds, false, full));
                    self.reach.pinches += u32::from(done.is_ok() && finger > first);
                }
                242..=251 => {
                    let done = seat.finger_up(device, finger, stamp, out);
                    assert_eq!(done, answer(holds, false, full));
                    self.fingers_down.retain(|it| *it != held);
                }
                _ => {
                    seat.cancel_touch(device, out);
                    self.fingers_down.retain(|(of, _)| *of != device);
                    self.reach.cancels += 1;
                }
            }
            self.take(&events, silent);
        }
        let mut out = Vec::new();
        self.seat.end_touch_frame(&mut out);
        self.take(&out, silent);
    }

    fn key(&mut self, device: Device, b: u8, pressed: bool, stamp: Stamp, out: &mut Vec<Event>) {
        let id = u64::from(b >> 6) % 3;
        let key = u32::from(b & 7);
        let input = KeyInput {
            device,
            keyboard: KeyboardId(id),
            key,
            pressed,
        };
        let known = self.keyboards.contains_key(&id);
        let holds = self.keys_held.contains(&(id, device, key));
        let expected = match known {
            true => answer(holds, pressed, self.keys_held.len() >= MAX_HELD_KEYS),
            false => Err(Refusal::NoKeyboard),
        };
        let held = self.keyboards.entry(id).or_insert(0);
        let done = self.seat.key(
            input,
            || {
                // Four of the keys are modifiers.
                *held ^= (1 << key) & 0xf;
                modifiers_of(*held)
            },
            stamp,
            out,
        );
        assert_eq!(done, expected);
        if done.is_ok() {
            if pressed {
                self.keys_held.push((id, device, key));
                assert_eq!(self.seat.keyboard(), KeyboardId(id), "a press uses it");
            } else {
                self.keys_held.retain(|held| *held != (id, device, key));
            }
        }
        if !known {
            self.keyboards.remove(&id);
        }
    }

    fn open_popup(&mut self, a: u8, b: u8, stamp: Stamp, out: &mut Vec<Event>) {
        let windows = self.windows();
        let Some(window) = windows.get(usize::from(a) % windows.len().max(1)).copied() else {
            return;
        };
        let topmost = self.seat.popups().last().copied();
        let on_topmost = self
            .desktop
            .0
            .iter()
            .find(|it| b & 1 == 0 && Some(it.id) == topmost)
            .copied();
        let parent = on_topmost.unwrap_or(window);
        let latest = self.serials.len().saturating_sub(1 + usize::from(b >> 6));
        let Some((_, serial)) = self.serials.get(latest).copied() else {
            return;
        };
        let popup = Surface {
            id: SurfaceId(self.next),
            client: parent.client,
            corner: Point {
                x: parent.corner.x + f64::from(b & 0x3e),
                y: parent.corner.y + 40.0,
            },
            size: 40.0,
            root: Some(parent.root.unwrap_or(parent.id)),
        };
        self.next += 1;
        self.desktop.0.push(popup);
        let request = PopupRequest {
            popup: popup.id,
            parent: parent.id,
            root: popup.root.unwrap_or(parent.id),
            borrows_keyboard: b & 8 != 0,
            client: popup.client,
            serial,
        };
        let granted = self
            .seat
            .grab_for_popup(request, stamp, &mut self.desktop, out);
        match granted {
            Ok(()) => {
                self.reach.grabs += 1;
                let is_nested = self.seat.popups().len() > 1;
                self.reach.nested_grabs += u32::from(is_nested);
                if request.borrows_keyboard && !is_nested {
                    self.reach.borrowed += 1;
                    let on = self.seat.keyboard_on().map(|on| on.surface);
                    assert_eq!(on, Some(popup.id), "it borrows the keyboard");
                }
                assert_eq!(self.seat.popups().last(), Some(&popup.id));
            }
            Err(PopupRefusal::Serial | PopupRefusal::NotTopmost) => {
                self.desktop.0.retain(|surface| surface.id != popup.id);
            }
            Err(PopupRefusal::ParentWithoutGrab) => panic!("its parent grabs, or is a window"),
        }
    }

    /// A device goes: the core releases what it held.
    fn device_gone(&mut self, device: Device) {
        for button in self.seat.buttons_of(device) {
            let (stamp, mut out) = (self.stamp(), Vec::new());
            self.button(device, button, false, stamp, &mut out);
            self.take(&out, false);
        }
        for finger in self.seat.fingers_of(device) {
            let (stamp, mut out) = (self.stamp(), Vec::new());
            let lifted = self.seat.finger_up(device, finger, stamp, &mut out);
            assert_eq!(lifted, Ok(()));
            self.seat.end_touch_frame(&mut out);
            self.take(&out, false);
        }
        self.fingers_down.retain(|(holder, _)| *holder != device);
        for (keyboard, key) in self.seat.keys_of(device) {
            let (stamp, mut out) = (self.stamp(), Vec::new());
            self.key(
                device,
                (keyboard.0 as u8) << 6 | key as u8,
                false,
                stamp,
                &mut out,
            );
            self.take(&out, false);
        }
        assert!(
            self.keys_held
                .iter()
                .all(|(_, holder, _)| *holder != device)
        );
        assert!(
            self.buttons_held
                .iter()
                .all(|(holder, _)| *holder != device)
        );
    }

    fn drain(&mut self, client: ClientId) {
        let (stamp, mut out) = (self.stamp(), Vec::new());
        self.seat.drained(client, stamp, &mut out);
        // One surface entered at most, a scroll for each source on two surfaces, a motion for each
        // finger: whatever happened.
        assert!(out.len() <= 40 + MAX_FINGERS + 1, "{} events", out.len());
        self.take(&out, false);
    }

    /// The clients forget a surface that they destroyed.
    fn forget(&mut self, surface: SurfaceId) {
        for client in self.clients.values_mut() {
            if client.pointer.is_some_and(|(on, _)| on == surface) {
                client.pointer = None;
                client.pressed.values_mut().for_each(|stays| *stays = false);
            }
        }
    }

    /// Gives the events to their clients, and does the core's part of the rest.
    fn take(&mut self, events: &[Event], silent: bool) {
        for event in events {
            if let Some(client) = client_of(event) {
                if silent {
                    assert!(!self.congested.contains(&client), "{event:?} while frozen");
                }
                if let Event::PointerButton {
                    serial,
                    pressed: true,
                    ..
                } = event
                {
                    self.last_press = Some((client, *serial));
                }
                match event {
                    Event::PointerButton { serial, .. }
                    | Event::Key { serial, .. }
                    | Event::TouchDown { serial, .. }
                    | Event::TouchUp { serial, .. }
                    | Event::KeyboardEnter { serial, .. } => self.serials.push((client, *serial)),
                    _ => {}
                }
                self.clients.entry(client).or_default().take(event);
                if matches!(event, Event::PointerLeave { .. }) {
                    self.taken_from.remove(&client);
                    self.was_told.insert(client, None);
                }
            }
            match event {
                Event::Keymap(keymap) => {
                    assert_ne!(self.keymap_told, *keymap);
                    self.keymap_told = *keymap;
                    self.reach.enters_again += u32::from(
                        events
                            .iter()
                            .any(|it| matches!(it, Event::KeyboardLeave { .. })),
                    );
                }
                Event::DismissPopups(popups) => {
                    self.reach.dismissals += 1;
                    self.desktop
                        .0
                        .retain(|surface| !popups.contains(&surface.id));
                }
                Event::DragEnded { drag, released } => {
                    assert_eq!(self.dragging.take(), Some(*drag));
                    self.reach.drops += u32::from(*released);
                }
                _ => {}
            }
        }
        // The popups dismissed no longer take the pointer, then their client destroys them.
        let dismissed = events.iter().filter_map(|it| match it {
            Event::DismissPopups(popups) => Some(popups),
            _ => None,
        });
        for popups in dismissed {
            let (stamp, mut out) = (self.stamp(), Vec::new());
            self.seat.look_again(stamp, &mut self.desktop, &mut out);
            self.take(&out, false);
            for popup in popups {
                self.forget(*popup);
                let (stamp, mut out) = (self.stamp(), Vec::new());
                self.seat
                    .surface_gone(*popup, stamp, &mut self.desktop, &mut out);
                self.take(&out, false);
            }
        }
    }

    /// What must hold between two calls.
    fn check(&mut self) {
        let on = self.seat.pointer_on();
        let keyboard = self.seat.keyboard_on();
        assert!(self.seat.buttons().count() <= MAX_HELD_BUTTONS);
        assert!(self.seat.keys().count() <= MAX_HELD_KEYS);
        assert_eq!(self.seat.drag(), self.dragging);
        assert!(
            on.is_none() || self.dragging.is_none(),
            "a drag has the pointer"
        );
        assert_eq!(self.seat.keymap(), self.keymap_told);
        let exists = |surface| self.desktop.0.iter().any(|it| it.id == surface);
        assert!(on.is_none_or(|on| exists(on.surface)));
        assert!(keyboard.is_none_or(|on| exists(on.surface)));
        assert!(self.seat.popups().iter().all(|popup| exists(*popup)));

        let fingers: Vec<_> = self.seat.fingers().collect();
        let down: Vec<_> = fingers.iter().map(|it| (it.device, it.number)).collect();
        assert_eq!(down, self.fingers_down);
        for (id, client) in &self.clients {
            assert!(!client.touch_unframed, "a frame ends each group");
            let touches = fingers.iter().filter_map(|finger| finger.on);
            let touches: Vec<_> = touches.filter(|(on, _)| on.client == *id).collect();
            assert_eq!(client.fingers.len(), touches.len());
            for (on, name) in touches {
                assert!(exists(on.surface));
                let (surface, at) = client.fingers[&name];
                assert_eq!(surface, on.surface);
                assert!(at == on.at || self.congested.contains(id), "it knows where");
            }
        }

        for (id, client) in &self.clients {
            let mut pressed = client.pressed.iter().filter(|(_, stays)| **stays);
            if client.pressed.values().all(|stays| !stays) {
                self.taken_from.remove(id);
            } else if pressed.any(|(button, _)| self.seat.buttons().all(|held| held != *button)) {
                self.taken_from.insert(*id);
            }
        }
        let surface = on.map(|on| on.surface);
        if let Some(on) = on
            && self.was_on != surface
            && (self.was_told.get(&on.client).copied().flatten() != surface
                || self.seat.told_pointer(on.client).map(|on| on.surface) != surface
                || self.taken_from.contains(&on.client))
        {
            let so_far = self.scrolled.range((on.surface, 0)..=(on.surface, u8::MAX));
            self.scrolled_before.extend(so_far);
        }
        self.was_on = surface;
        self.was_told.clear();

        for (id, client) in &self.clients {
            self.was_told.insert(*id, client.pointer.map(|(on, _)| on));
            assert!(!client.unframed, "a frame ends each group");
            assert!(!client.modifiers_owed, "modifiers follow each enter");
            let has_keyboard = keyboard.filter(|on| on.client == *id);
            assert_eq!(client.keyboard, has_keyboard.map(|on| on.surface));
            if has_keyboard.is_some() {
                assert_eq!(client.keys, self.seat.keys().collect::<Vec<_>>());
                assert_eq!(client.modifiers, self.seat.modifiers());
            }
            let told = self.seat.told_pointer(*id);
            assert_eq!(client.pointer, told.map(|on| (on.surface, on.at)));
            let now = on.filter(|on| on.client == *id);
            if self.congested.contains(id) {
                self.reach.withheld += u32::from(told != now);
            } else {
                assert_eq!(told, now, "a client that reads knows");
                if let Some(now) = now {
                    for source in 0..5 {
                        let total = |of: &BTreeMap<(SurfaceId, u8), f64>| {
                            of.get(&(now.surface, source)).copied().unwrap_or(0.0)
                        };
                        let made = total(&self.scrolled) - total(&self.scrolled_before);
                        let told = client.scrolled.get(&source).copied().unwrap_or(0.0);
                        assert_eq!(told, made, "scrolled by {source}");
                    }
                }
                for (button, stays) in &client.pressed {
                    let held = self.seat.buttons().any(|held| held == *button);
                    assert!(held || !stays, "told neither of a release nor of a leave");
                }
                assert!(client.drag.is_none() || self.dragging.is_some());
            }
        }
    }
}

fn modifiers_of(held: u32) -> Modifiers {
    Modifiers {
        depressed: held,
        ..Modifiers::default()
    }
}
