//! Yuna's seat and keyboards beside Smithay's: the same devices over the same windows, and all that
//! each tells the clients compared after every step, serials and times included.
//!
//! Smithay judges but for a written list, the differences of `docs/rules/seat.md`. Each has its test
//! below, which shows what both do; the random steps then put Smithay in Yuna's place, or do not
//! make the case.
//!
//! What Smithay cannot judge here: popups' grabs, which it ties to Wayland's own objects (the
//! comparison in Yuna's own tests does), and clients that stop reading, which it does not know
//! (`crates/yuna-seat/tests/properties.rs`).
//!
//! `PROPTEST_CASES` gives the number of sequences, [`CASES`] without it.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Write;
use std::rc::Rc;
use std::time::Duration;

use proptest::prelude::*;
use proptest::test_runner::{FileFailurePersistence, TestRunner};
use yuna_input::{Act, GivenKeymap, Input, InputRefusal, KeyboardLayout, SeatKeymap};
use yuna_seat::{
    AxisScroll, Device, DragId, DragRequest, Event, KeyboardId, KeyboardTarget, KeymapId,
    Modifiers, Origin, Refusal, Scroll, ScrollSource, Space, Stamp, Target,
};
use yuna_seat_reference::{LAYOUTS, Smithay};
use yuna_types::{ClientId, Point, SurfaceId};

/// A step: what to do, then two bytes that say to what and how.
type Step = [u8; 3];
/// Enough for each rare step to happen, in seconds; far more are run by hand after a change.
const CASES: u32 = 1_000;
const CLIENTS: u64 = 3;
const MAX_WINDOWS: usize = 6;
const WINDOW: f64 = 80.0;
/// The clients' virtual keyboards.
const VIRTUAL: u64 = 3;
/// Linux's numbers of A, B, 1, left Shift, left Ctrl, AltGr, Caps Lock and Num Lock.
const KEYS: [u32; 8] = [30, 48, 2, 42, 29, 100, 58, 69];

/// A layout of [`LAYOUTS`], compiled for the seat and as a client gives it.
struct Layout {
    own: SeatKeymap,
    given: GivenKeymap,
    text: String,
}

/// The [`LAYOUTS`], compiled.
fn layouts() -> Rc<Vec<Layout>> {
    Rc::new(LAYOUTS.iter().map(|names| compiled(names)).collect())
}

fn compiled(names: &str) -> Layout {
    let own = SeatKeymap::compile(KeyboardLayout {
        layout: names.to_owned(),
        variant: String::new(),
        options: String::new(),
    });
    let own = own.expect("the layout compiles");
    let mut file = unnamed_file();
    file.write_all(own.text().as_bytes()).expect("written");
    let given = GivenKeymap::read(&file, own.text().len()).expect("a keymap");
    Layout {
        text: given.text(),
        own,
        given,
    }
}

fn unnamed_file() -> File {
    let name = format!(
        "yuna-seat-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    );
    let path = std::env::temp_dir().join(name);
    let mut options = File::options();
    let file = options.read(true).write(true).create_new(true).open(&path);
    std::fs::remove_file(&path).expect("removed");
    file.expect("a file")
}

/// The windows, the last on top.
#[derive(Debug, Clone, Default)]
struct Desktop(Vec<Target>);

impl Space for Desktop {
    fn under(&mut self, place: Point) -> Option<Target> {
        let holds = |window: &&Target| {
            let (x, y) = (place.x - window.origin.x, place.y - window.origin.y);
            (0.0..WINDOW).contains(&x) && (0.0..WINDOW).contains(&y)
        };
        self.0.iter().rev().find(holds).copied()
    }

    fn origin(&mut self, surface: SurfaceId) -> Option<Point> {
        let window = self.0.iter().find(|window| window.surface == surface)?;
        Some(window.origin)
    }

    fn window(&mut self, surface: SurfaceId) -> Option<SurfaceId> {
        Some(surface)
    }
}

/// A press that a client was sent, as the harness heard it from Smithay.
#[derive(Debug, Clone, Copy)]
struct Press {
    serial: u32,
    client: ClientId,
    surface: SurfaceId,
    /// Whether a drag may start from it: it holds the pointer for Smithay, and its surface stays.
    may_drag: bool,
    dragged: bool,
    /// Whether the client waits for the release.
    waits: bool,
}

/// How often the steps did what random ones do rarely.
#[derive(Debug, Clone, Copy, Default)]
struct Reach {
    events: u32,
    presses: u32,
    drags: u32,
    later_drags: u32,
    drops: u32,
    cancels: u32,
    gone_while_held: u32,
    drags_ended: u32,
    keys: u32,
    modifiers_set: u32,
    keymaps_told: u32,
    /// Another keyboard came in use with keys held on either.
    entered_again: u32,
    keyboards_gone: u32,
    /// A device left its keyboard, and the modifiers that it had asked went with it.
    taken_back: u32,
}

/// Modifiers that a device asked, with nothing done on its keyboard since.
#[derive(Debug, Clone, Copy)]
struct Asked {
    device: Device,
    /// What is to be left once it goes.
    left: Modifiers,
}

struct Both {
    ours: Input,
    layouts: Rc<Vec<Layout>>,
    /// The layout of the seat's own keymap, and of each that a device brought.
    own: usize,
    brought: BTreeMap<u64, usize>,
    asked: Option<Asked>,
    /// The virtual keyboards that asked modifiers on the keymap that they have.
    asks: BTreeSet<u64>,
    theirs: Smithay,
    desktop: Desktop,
    place: Point,
    serial: u32,
    next: u64,
    /// The keys that each device holds.
    keys_held: Vec<(Device, u32)>,
    /// The devices that hold each button.
    holders: BTreeMap<u32, Vec<Device>>,
    /// The press of each button held that a client was sent.
    presses: BTreeMap<u32, Press>,
    /// Whether a held button keeps the pointer.
    held: bool,
    /// Whether the drag is a later one of its press, before the pointer moves or looks again.
    waits: bool,
    /// The window that keeps the pointer or that the drag started from.
    from: Option<SurfaceId>,
    drag: Option<DragId>,
    reach: Reach,
}

impl Both {
    fn new(layouts: &Rc<Vec<Layout>>) -> Both {
        let layouts = Rc::clone(layouts);
        let mut both = Both {
            ours: Input::new(&layouts[0].own),
            layouts,
            own: 0,
            brought: BTreeMap::new(),
            asked: None,
            asks: BTreeSet::new(),
            theirs: Smithay::new(),
            desktop: Desktop::default(),
            place: Point { x: 0.0, y: 0.0 },
            serial: 0,
            next: 1,
            keys_held: Vec::new(),
            holders: BTreeMap::new(),
            presses: BTreeMap::new(),
            held: false,
            waits: false,
            from: None,
            drag: None,
            reach: Reach::default(),
        };
        for (client, place) in [(0, 0x00), (1, 0x06), (2, 0x60), (0, 0x55)] {
            both.open(client, place);
        }
        both
    }

    fn open(&mut self, client: u8, place: u8) {
        self.desktop.0.push(Target {
            surface: SurfaceId(self.next),
            client: ClientId(u64::from(client) % CLIENTS),
            origin: Point {
                x: f64::from(place & 15) * 12.0,
                y: f64::from(place >> 4) * 12.0,
            },
        });
        self.next += 1;
    }

    fn stamp(&mut self) -> Stamp {
        self.serial += 1;
        Stamp {
            serial: self.serial,
            time: Duration::from_millis(u64::from(self.serial)),
        }
    }

    fn under(&mut self) -> Option<Target> {
        self.desktop.under(self.place)
    }

    fn device(a: u8) -> Device {
        Device {
            origin: if a & 6 == 6 {
                Origin::Agent
            } else {
                Origin::Person
            },
            number: 0,
        }
    }

    /// A device with keys: the person's, the agent's, or a client's virtual keyboard.
    fn keyboard(a: u8) -> Device {
        match u64::from(a % 8) {
            number @ 0..VIRTUAL => Both::virtual_keyboard(number),
            _ => Both::device(a),
        }
    }

    fn virtual_keyboard(number: u64) -> Device {
        Device {
            origin: Origin::Client(ClientId(number)),
            number,
        }
    }

    /// The keyboard of `device`, for Smithay: one of its own if it brought a keymap.
    fn of(&self, device: Device) -> Option<Device> {
        let is_virtual = matches!(device.origin, Origin::Client(_));
        (is_virtual && self.brought.contains_key(&device.number)).then_some(device)
    }

    /// Smithay's number for `device`.
    fn source(device: Device) -> u64 {
        match device.origin {
            Origin::Person => 0,
            Origin::Agent => 1,
            Origin::Client(_) => 2 + device.number,
        }
    }

    fn key(&mut self, device: Device, key: u32, pressed: bool, stamp: Stamp, out: &mut Vec<Event>) {
        let act = Act::Key { key, pressed };
        let done = self.ours.handle(device, act, stamp, &mut self.desktop, out);
        let holds = self.keys_held.contains(&(device, key));
        if holds == pressed {
            // Smithay says nothing of it either, but a keyboard comes in use by a press alone.
            let refusal = match pressed {
                true => Refusal::HeldAlready,
                false => Refusal::NotHeld,
            };
            assert_eq!(done, Err(InputRefusal::Seat(refusal)));
            return;
        }
        assert_eq!(done, Ok(()));
        self.reach.keys += 1;
        if pressed {
            self.keys_held.push((device, key));
        } else {
            self.keys_held.retain(|held| *held != (device, key));
        }
        self.asked = None;
        let of = self.of(device);
        self.theirs
            .key(of, Both::source(device), key, pressed, stamp);
    }

    fn set_modifiers(&mut self, device: Device, a: u8, b: u8, stamp: Stamp, out: &mut Vec<Event>) {
        // Shift, Ctrl, Alt; Shift; Caps Lock, Num Lock; and a group, past the last too.
        let asked = Modifiers {
            depressed: u32::from(b & 0b1101),
            latched: u32::from(a >> 7),
            locked: u32::from(b >> 4 & 1) << 1 | u32::from(b >> 5 & 1) << 4,
            group: u32::from(b >> 6),
        };
        let of = self.of(device);
        // What another device asks too stays.
        let is_alone = |number: &u64| {
            of.is_some() || *number == device.number || self.brought.contains_key(number)
        };
        let is_seen = of == self.theirs.in_use()
            && self.ours.seat().keys().next().is_none()
            && self.asks.iter().all(is_alone);
        let before = match self.asked {
            Some(earlier) if earlier.device == device => Some(earlier.left),
            _ if self.asks.contains(&device.number) => None,
            _ => Some(self.ours.seat().modifiers()),
        };
        self.ours
            .handle(device, Act::Modifiers(asked), stamp, &mut self.desktop, out)
            .expect("taken");
        let now = self.ours.seat().modifiers();
        self.asked = before.filter(|_| is_seen).map(|before| Asked {
            device,
            left: Modifiers {
                depressed: before.depressed & now.depressed,
                latched: before.latched & now.latched,
                locked: before.locked & now.locked,
                group: before.group,
            },
        });
        self.asks.insert(device.number);
        self.theirs.set_modifiers(of, asked, stamp);
        self.reach.modifiers_set += 1;
    }

    /// A virtual keyboard brings a keymap in the place of the one it brought, if any.
    fn give_keymap(&mut self, number: u64, layout: usize, stamp: Stamp, out: &mut Vec<Event>) {
        let device = Both::virtual_keyboard(number);
        let layouts = Rc::clone(&self.layouts);
        let given = &layouts[layout].given;
        if self.brought.contains_key(&number) {
            self.ours.give_keymap(device, Some(given), || stamp, out);
            self.asks.remove(&number);
            self.asked = None;
        } else {
            let Some(left) = self.is_to_leave(device) else {
                return;
            };
            let held = self.ours.seat().keys_of(device);
            self.ours.give_keymap(device, Some(given), || stamp, out);
            self.they_let_go(device, &held, left, stamp);
        }
        self.brought.insert(number, layout);
        self.theirs.set_layout(Some(device), layout, stamp);
    }

    fn keyboard_gone(&mut self, number: u64, stamp: Stamp, out: &mut Vec<Event>) {
        let device = Both::virtual_keyboard(number);
        let Some(left) = self.is_to_leave(device) else {
            return;
        };
        let held = self.ours.seat().keys_of(device);
        self.ours
            .device_gone(device, || stamp, &mut self.desktop, out);
        self.they_let_go(device, &held, left, stamp);
        if self.brought.remove(&number).is_some() {
            self.theirs.remove_keyboard(device, stamp);
        }
        self.reach.keyboards_gone += 1;
    }

    /// The modifiers that `device` is to leave on its keyboard, if it asked any. Outside, None when
    /// what was there without them is not known: the case is `yuna-input`'s own stories'.
    fn is_to_leave(&self, device: Device) -> Option<Option<Modifiers>> {
        match self.asked {
            Some(asked) if asked.device == device => Some(Some(asked.left)),
            _ if self.asks.contains(&device.number) => None,
            _ => Some(None),
        }
    }

    /// Smithay's keyboard is told what Yuna's does by itself for a device that leaves it.
    fn they_let_go(
        &mut self,
        device: Device,
        held: &[(KeyboardId, u32)],
        left: Option<Modifiers>,
        stamp: Stamp,
    ) {
        self.keys_held.retain(|(holder, _)| *holder != device);
        let of = self.of(device);
        for (_, key) in held.iter().rev() {
            self.theirs
                .key(of, Both::source(device), *key, false, stamp);
        }
        if let Some(left) = left {
            self.theirs.leave_modifiers(of, left, stamp);
            self.reach.taken_back += 1;
        }
        self.asks.remove(&device.number);
        self.asked = None;
    }

    /// The seat's own keymap changes, unless keys are held on it.
    fn change_own_keymap(&mut self, stamp: Stamp, out: &mut Vec<Event>) {
        let next = (self.own + 1) % LAYOUTS.len();
        let done = self
            .ours
            .set_own_keymap(&self.layouts[next].own, stamp, out);
        let has_keys = self.theirs.holds_keys(None);
        assert_eq!(
            done,
            if has_keys {
                Err(InputRefusal::KeysHeld)
            } else {
                Ok(())
            }
        );
        if done.is_ok() {
            self.own = next;
            self.theirs.set_layout(None, next, stamp);
            let brought = &self.brought;
            self.asks.retain(|number| brought.contains_key(number));
            self.asked = None;
        }
    }

    /// Smithay looks again at what is under the pointer, as Yuna has it do. A drag that has entered nothing yet does then.
    fn they_look_again(&mut self, stamp: Stamp) {
        if std::mem::take(&mut self.waits) {
            let under = self.under();
            self.theirs.motion(self.place, under, stamp);
        } else if self.held {
            // Difference: Smithay repeats the place to the window that has it.
            let under = self.under();
            self.theirs.look_while_held(under, stamp);
        } else {
            let under = self.under();
            self.theirs.look_again(under, stamp);
        }
    }

    fn step(&mut self, what: u8, a: u8, b: u8) {
        let stamp = self.stamp();
        let mut out = Vec::new();
        match what % 40 {
            0..=6 => {
                // Now and then a device moves the pointer to where it is.
                if what % 40 != 6 {
                    self.place = Point {
                        x: f64::from(a) * 0.7,
                        y: f64::from(b) * 0.7,
                    };
                }
                let act = Act::Move(self.place);
                self.act(Both::device(a), act, stamp, &mut out);
                self.waits = false;
                let under = self.under();
                self.theirs.motion(self.place, under, stamp);
            }
            7..=12 => self.button(
                Both::device(a),
                u32::from(b % 5 / 3),
                what % 2 == 1,
                stamp,
                &mut out,
            ),
            13 => {
                let scroll = scroll(a, b);
                self.act(Both::device(a), Act::Scroll(scroll), stamp, &mut out);
                self.theirs.scroll(scroll, stamp);
            }
            14 | 15 => {
                // Difference: a window that moves under a held button.
                if !self.held && !self.desktop.0.is_empty() {
                    let index = usize::from(a) % self.desktop.0.len();
                    if b & 1 == 0 {
                        self.desktop.0[index].origin.x += f64::from(b as i8);
                    } else {
                        let window = self.desktop.0.remove(index);
                        self.desktop.0.push(window);
                    }
                }
                self.ours
                    .seat_mut()
                    .look_again(stamp, &mut self.desktop, &mut out);
                self.they_look_again(stamp);
            }
            16..=20 => {
                let key = KEYS[usize::from(b % 8)];
                self.key(Both::keyboard(a), key, what % 2 == 0, stamp, &mut out);
            }
            21 | 22 => {
                let index = usize::from(a) % (self.desktop.0.len() + 1);
                let wanted = self.desktop.0.get(index).copied();
                let target = wanted.map(|window| KeyboardTarget {
                    surface: window.surface,
                    client: window.client,
                });
                self.ours
                    .seat_mut()
                    .set_keyboard(target, stamp, &mut self.desktop, &mut out);
                let target = wanted.map(|window| (window.surface, window.client));
                self.theirs.set_keyboard(target, stamp);
            }
            23..=25 => self.start_drag(a, b, stamp, &mut out),
            26 => {
                if let Some(drag) = self.drag.take() {
                    self.ours
                        .seat_mut()
                        .cancel_drag(drag, stamp, &mut self.desktop, &mut out);
                    self.theirs.cancel_drag(stamp);
                    self.waits = false;
                    self.they_look_again(stamp);
                    self.reach.cancels += 1;
                }
            }
            27 | 28 => {
                if self.desktop.0.len() < MAX_WINDOWS {
                    self.open(a, b);
                    self.ours
                        .seat_mut()
                        .look_again(stamp, &mut self.desktop, &mut out);
                    self.they_look_again(stamp);
                }
            }
            29 | 30 => {
                if !self.desktop.0.is_empty() {
                    let gone = self.desktop.0.remove(usize::from(a) % self.desktop.0.len());
                    let on = self.theirs.pointer_on() == Some(gone.surface);
                    self.reach.gone_while_held += u32::from(self.held && on);
                    self.reach.drags_ended +=
                        u32::from(self.drag.is_some() && self.from == Some(gone.surface));
                    if self.theirs.keyboard_on() == Some(gone.surface) {
                        self.theirs.set_keyboard(None, stamp);
                    }
                    self.theirs.surface_gone(gone.surface, false);
                    self.windows_gone(|surface| surface == gone.surface);
                    self.ours.seat_mut().surface_gone(
                        gone.surface,
                        stamp,
                        &mut self.desktop,
                        &mut out,
                    );
                    self.they_look_again(stamp);
                }
            }
            31..=33 => {
                let device = Both::virtual_keyboard(u64::from(a) % VIRTUAL);
                self.set_modifiers(device, a, b, stamp, &mut out);
            }
            34 | 35 => {
                let layout = usize::from(b) % LAYOUTS.len();
                self.give_keymap(u64::from(a) % VIRTUAL, layout, stamp, &mut out);
            }
            36 | 37 => self.keyboard_gone(u64::from(a) % VIRTUAL, stamp, &mut out),
            38 => self.change_own_keymap(stamp, &mut out),
            _ => {
                if b & 3 == 0 {
                    self.client_gone(ClientId(u64::from(a) % CLIENTS), stamp, &mut out);
                }
            }
        }
        self.compare(out);
    }

    fn act(&mut self, device: Device, act: Act, stamp: Stamp, out: &mut Vec<Event>) {
        let done = self.ours.handle(device, act, stamp, &mut self.desktop, out);
        assert_eq!(done, Ok(()));
    }

    fn button(
        &mut self,
        device: Device,
        button: u32,
        pressed: bool,
        stamp: Stamp,
        out: &mut Vec<Event>,
    ) {
        let done = self.ours.handle(
            device,
            Act::Button { button, pressed },
            stamp,
            &mut self.desktop,
            out,
        );
        let holders = self.holders.entry(button).or_default();
        let before = holders.len();
        if pressed == holders.contains(&device) {
            assert!(done.is_err());
            self.holders.retain(|_, holders| !holders.is_empty());
            return;
        }
        assert_eq!(done, Ok(()));
        if pressed {
            holders.push(device);
        } else {
            holders.retain(|holder| *holder != device);
        }
        // Difference: a button that two devices hold.
        if before.max(holders.len()) > 1 {
            return;
        }
        if !pressed {
            self.holders.remove(&button);
        }
        self.theirs.button(button, pressed, stamp);
        if pressed {
            if self.drag.is_none() && !self.held {
                self.held = true;
                self.from = self.theirs.pointer_on();
                // One held since before, whose drag was cancelled, holds the pointer no more.
                self.presses.values_mut().for_each(|it| it.may_drag = false);
            }
        } else if self.holders.is_empty() {
            self.held = false;
            self.waits = false;
            self.reach.drops += u32::from(self.drag.take().is_some());
            // Difference: Smithay waits for a motion to look at what a held button kept it from.
            self.they_look_again(stamp);
        }
    }

    fn start_drag(&mut self, a: u8, b: u8, stamp: Stamp, out: &mut Vec<Event>) {
        let presses: Vec<(u32, Press)> = self.presses.iter().map(|(b, p)| (*b, *p)).collect();
        let named = presses.get(usize::from(a) % presses.len().max(1)).copied();
        let (mut serial, mut client) = named.map_or((stamp.serial, ClientId(0)), |(_, it)| {
            (it.serial, it.client)
        });
        // Now and then, a serial or a client that is not the press's.
        match b % 8 {
            0 => serial += 1,
            1 => client = ClientId((client.0 + 1) % CLIENTS),
            _ => {}
        }
        let drag = DragId(self.next);
        self.next += 1;
        let request = DragRequest {
            drag,
            client,
            serial,
        };
        let started = self
            .ours
            .seat_mut()
            .start_drag(request, stamp, &mut self.desktop, out)
            .is_ok();
        // Difference: Smithay's grab outlives its press, while another button is held.
        let named = presses
            .iter()
            .find(|(_, it)| (it.serial, it.client) == (serial, client) && it.may_drag);
        assert_eq!(started, named.is_some() && self.drag.is_none());
        let (true, Some((button, press))) = (started, named) else {
            return;
        };
        let under = self.under();
        let from = (press.surface, press.client);
        self.theirs
            .start_drag(drag, from, under, !press.dragged, stamp);
        self.reach.drags += 1;
        self.reach.later_drags += u32::from(press.dragged);
        self.held = false;
        self.from = Some(press.surface);
        self.waits = press.dragged;
        self.drag = Some(drag);
        for press in self.presses.values_mut() {
            press.waits = false;
        }
        if let Some(press) = self.presses.get_mut(button) {
            press.dragged = true;
        }
    }

    fn client_gone(&mut self, client: ClientId, stamp: Stamp, out: &mut Vec<Event>) {
        let theirs: Vec<SurfaceId> = self
            .desktop
            .0
            .iter()
            .filter(|window| window.client == client)
            .map(|window| window.surface)
            .collect();
        self.desktop.0.retain(|window| window.client != client);
        for surface in &theirs {
            self.theirs.surface_gone(*surface, true);
        }
        if self
            .theirs
            .keyboard_on()
            .is_some_and(|on| theirs.contains(&on))
        {
            self.theirs.set_keyboard(None, stamp);
        }
        self.windows_gone(|surface| theirs.contains(&surface));
        self.presses.retain(|_, press| press.client != client);
        self.ours
            .seat_mut()
            .client_gone(client, stamp, &mut self.desktop, out);
        self.they_look_again(stamp);
    }

    /// Smithay hears that windows are gone, and with them what a button held there kept.
    fn windows_gone(&mut self, is_gone: impl Fn(SurfaceId) -> bool) {
        self.theirs.notice_the_gone();
        if self.from.is_some_and(&is_gone) && (self.held || self.drag.is_some()) {
            self.held = false;
            self.waits = false;
            self.drag = None;
        }
        for press in self.presses.values_mut() {
            press.may_drag &= !is_gone(press.surface);
        }
    }

    /// Compares what the clients were told, and where things are.
    fn compare(&mut self, ours: Vec<Event>) {
        let theirs = self.theirs.said();
        let theirs = self.without_orphan_releases(theirs);
        let ours = self.with_layouts(ours);
        let (ours, ours_ended) = split(ours);
        let (theirs, theirs_ended) = split(theirs);
        assert_eq!(ours, theirs, "ours, then Smithay's");
        assert_eq!(ours_ended, theirs_ended, "ours, then Smithay's");
        self.reach.events += ours.len() as u32;

        let seat = self.ours.seat();
        assert_eq!(seat.place(), self.place);
        assert_eq!(seat.drag(), self.drag);
        let on = seat.pointer_on().map(|on| on.surface);
        assert_eq!(on, self.theirs.pointer_on(), "the pointer's surface");
        let keyboard = seat.keyboard_on().map(|on| on.surface);
        assert_eq!(keyboard, self.theirs.keyboard_on());
        let mut keys: Vec<u32> = seat.keys().collect();
        keys.sort_unstable();
        assert_eq!(keys, self.theirs.keys());
        assert_eq!(seat.modifiers(), self.theirs.modifiers());
        let mut buttons: Vec<u32> = seat.buttons().collect();
        buttons.sort_unstable();
        assert_eq!(buttons, self.holders.keys().copied().collect::<Vec<_>>());
    }

    /// The keymaps that Yuna names, as Smithay's are: by the place of their layout.
    fn with_layouts(&mut self, mut told: Vec<Event>) -> Vec<Event> {
        let enters = told
            .iter()
            .any(|event| matches!(event, Event::KeyboardEnter { .. }));
        for event in &mut told {
            if let Event::Keymap(name) = event {
                let text = self.ours.keymap_text(*name).expect("a keymap in use");
                let place = self.layouts.iter().position(|it| it.text == text);
                *name = KeymapId(place.expect("a layout given") as u64);
                self.reach.keymaps_told += 1;
                self.reach.entered_again += u32::from(enters);
            }
        }
        told
    }

    /// Difference: Smithay sends a button's release to whatever the pointer is on, even when the
    /// client was not sent the press, or was told by a drag that it ended.
    fn without_orphan_releases(&mut self, said: Vec<Event>) -> Vec<Event> {
        let mut kept = Vec::new();
        let mut orphan = false;
        for event in said {
            match event {
                Event::PointerButton {
                    client,
                    serial,
                    button,
                    pressed: true,
                    ..
                } => {
                    self.reach.presses += 1;
                    let may_drag = self.theirs.is_held_by(serial);
                    let press = Press {
                        serial,
                        client,
                        surface: self.theirs.pointer_on().expect("it was told the press"),
                        may_drag,
                        dragged: false,
                        waits: true,
                    };
                    self.presses.insert(button, press);
                }
                Event::PointerButton { client, button, .. } => {
                    let press = self.presses.remove(&button);
                    orphan = !press.is_some_and(|it| it.waits && it.client == client);
                    if orphan {
                        continue;
                    }
                }
                Event::PointerFrame { .. } if std::mem::take(&mut orphan) => continue,
                _ => {}
            }
            kept.push(event);
        }
        // A press whose release nobody was sent is no longer held either.
        let holders = &self.holders;
        self.presses
            .retain(|button, _| holders.contains_key(button));
        kept
    }
}

/// The differences, each with what both do: a change here is a change of `docs/rules/seat.md`.
mod differences {
    use super::*;

    /// Both over one window at the corner, client 1, and one beside it, client 2.
    fn both() -> Both {
        let mut both = Both::new(&layouts());
        both.desktop.0.clear();
        for (number, x) in [(1, 0.0), (2, WINDOW)] {
            both.desktop.0.push(Target {
                surface: SurfaceId(number),
                client: ClientId(number),
                origin: Point { x, y: 0.0 },
            });
        }
        both
    }

    fn go(both: &mut Both, x: f64) -> (Vec<Event>, Vec<Event>) {
        both.place = Point { x, y: 10.0 };
        let (stamp, mut ours) = (both.stamp(), Vec::new());
        both.act(person(), Act::Move(both.place), stamp, &mut ours);
        let under = both.under();
        both.theirs.motion(both.place, under, stamp);
        (ours, both.theirs.said())
    }

    fn button(both: &mut Both, device: Device, pressed: bool) -> (Vec<Event>, Vec<Event>) {
        let (stamp, mut ours) = (both.stamp(), Vec::new());
        let act = Act::Button { button: 0, pressed };
        both.act(device, act, stamp, &mut ours);
        both.theirs.button(0, pressed, stamp);
        (ours, both.theirs.said())
    }

    /// Gives the serial.
    fn button_of(both: &mut Both, button: u32, pressed: bool) -> u32 {
        let stamp = both.stamp();
        let act = Act::Button { button, pressed };
        both.act(person(), act, stamp, &mut Vec::new());
        both.theirs.button(button, pressed, stamp);
        stamp.serial
    }

    fn person() -> Device {
        Both::device(0)
    }

    #[test]
    fn a_button_that_two_devices_hold_is_released_by_the_last() {
        let mut both = both();
        let agent = Both::device(6);
        go(&mut both, 10.0);
        button(&mut both, person(), true);
        let (ours, theirs) = button(&mut both, agent, true);
        assert!(ours.is_empty() && !theirs.is_empty());
        let (ours, theirs) = button(&mut both, person(), false);
        assert!(ours.is_empty() && !theirs.is_empty());
        let (ours, _) = button(&mut both, agent, false);
        assert!(!ours.is_empty());
    }

    #[test]
    fn a_window_that_moves_under_a_held_button_gives_the_place_in_it() {
        let mut both = both();
        go(&mut both, 10.0);
        button(&mut both, person(), true);
        both.desktop.0[0].origin.x = 300.0;
        let place = |events: &[Event]| match events {
            [Event::PointerMotion { at, .. }, Event::PointerFrame { .. }] => at.x,
            _ => panic!("{events:?}"),
        };
        let (ours, theirs) = go(&mut both, 11.0);
        assert_eq!((place(&ours), place(&theirs)), (-289.0, 11.0));
    }

    #[test]
    fn the_pointer_looks_again_as_a_held_button_lets_it_go() {
        let mut both = both();
        go(&mut both, 10.0);
        button(&mut both, person(), true);
        // The window it is held on moves away: the last motion did not see it.
        both.desktop.0[0].origin.x = 300.0;
        let (ours, theirs) = button(&mut both, person(), false);
        let leaves = |events: &[Event]| {
            events
                .iter()
                .any(|event| matches!(event, Event::PointerLeave { .. }))
        };
        assert!(leaves(&ours) && !leaves(&theirs));
    }

    #[test]
    fn a_release_goes_to_the_client_of_the_press_alone() {
        let mut both = both();
        go(&mut both, 10.0);
        button(&mut both, person(), true);
        // The program dies, the button held, and the pointer goes to another's window.
        let gone = both.desktop.0.remove(0);
        let (stamp, mut ours) = (both.stamp(), Vec::new());
        both.theirs.surface_gone(gone.surface, true);
        both.theirs.notice_the_gone();
        both.ours
            .seat_mut()
            .client_gone(gone.client, stamp, &mut both.desktop, &mut ours);
        go(&mut both, 90.0);
        let (ours, theirs) = button(&mut both, person(), false);
        assert_eq!(ours, []);
        assert!(matches!(theirs[0], Event::PointerButton { client, .. } if client == ClientId(2)));
    }

    #[test]
    fn a_drag_from_a_button_let_go_never_starts() {
        let mut both = both();
        go(&mut both, 10.0);
        let press = button_of(&mut both, 0, true);
        assert!(both.theirs.is_held_by(press));
        button_of(&mut both, 1, true);
        button_of(&mut both, 0, false);
        let request = DragRequest {
            drag: DragId(1),
            client: ClientId(1),
            serial: press,
        };
        let stamp = both.stamp();
        let seat = both.ours.seat_mut();
        let started = seat.start_drag(request, stamp, &mut both.desktop, &mut Vec::new());
        assert!(started.is_err());
        assert!(both.theirs.is_held_by(press));
    }

    #[test]
    fn a_place_is_not_repeated_to_the_window_that_holds_the_pointer() {
        let mut both = both();
        go(&mut both, 10.0);
        button(&mut both, person(), true);
        // The window beside it moves.
        both.desktop.0[1].origin.x += 10.0;
        let (stamp, mut ours) = (both.stamp(), Vec::new());
        both.ours
            .seat_mut()
            .look_again(stamp, &mut both.desktop, &mut ours);
        let under = both.under();
        both.theirs.motion(both.place, under, stamp);
        assert_eq!(ours, []);
        assert!(matches!(
            both.theirs.said()[..],
            [Event::PointerMotion { .. }, Event::PointerFrame { .. }]
        ));
    }

    #[test]
    fn a_scroll_that_says_nothing_is_not_sent() {
        let mut both = both();
        go(&mut both, 10.0);
        let (stamp, mut ours) = (both.stamp(), Vec::new());
        both.act(person(), Act::Scroll(Scroll::default()), stamp, &mut ours);
        both.theirs.scroll(Scroll::default(), stamp);
        assert_eq!(ours, []);
        assert_eq!(both.theirs.said().len(), 2);
    }
}

/// A scroll that says something: Smithay sends one that says nothing too, a difference.
fn scroll(a: u8, b: u8) -> Scroll {
    let along = |value: i8, bits: u8| AxisScroll {
        value: f64::from(value) / 4.0,
        steps_120: i32::from(value) * i32::from(bits & 1),
        stop: bits & 2 != 0,
        inverted: bits & 4 != 0,
    };
    let sources = [
        None,
        Some(ScrollSource::Wheel),
        Some(ScrollSource::Finger),
        Some(ScrollSource::Continuous),
    ];
    let vertical = if b == 0 { 1 } else { b as i8 };
    Scroll {
        source: sources[usize::from(a & 3)],
        horizontal: along((b as i8) >> 3, a >> 2),
        vertical: along(vertical, a >> 5),
    }
}

/// The clients' events, with the keys of an `enter` sorted, as Smithay keeps them in no order; and
/// how the drag ended, which the core alone is told, each at a place of its own among them.
fn split(events: Vec<Event>) -> (Vec<Event>, Vec<Event>) {
    let is_the_core_s = |event: &Event| matches!(event, Event::DragEnded { .. });
    let (ended, mut told): (Vec<Event>, Vec<Event>) = events.into_iter().partition(is_the_core_s);
    for event in &mut told {
        if let Event::KeyboardEnter { keys, .. } = event {
            keys.sort_unstable();
        }
    }
    (told, ended)
}

#[test]
fn yunas_seat_tells_the_clients_what_smithays_does() {
    let total = RefCell::new(Reach::default());
    let mut config = ProptestConfig::with_failure_persistence(FileFailurePersistence::Direct(
        "tests/judged.proptest-regressions",
    ));
    if std::env::var_os("PROPTEST_CASES").is_none() {
        config.cases = CASES;
    }
    let mut runner = TestRunner::new(config);
    let layouts = layouts();
    let sequences = prop::collection::vec(any::<Step>(), 0..150);
    let ran = runner.run(&sequences, |steps| {
        let mut both = Both::new(&layouts);
        for [what, a, b] in steps {
            both.step(what, a, b);
        }
        let mut total = total.borrow_mut();
        total.events += both.reach.events;
        total.presses += both.reach.presses;
        total.drags += both.reach.drags;
        total.later_drags += both.reach.later_drags;
        total.drops += both.reach.drops;
        total.cancels += both.reach.cancels;
        total.gone_while_held += both.reach.gone_while_held;
        total.drags_ended += both.reach.drags_ended;
        total.keys += both.reach.keys;
        total.modifiers_set += both.reach.modifiers_set;
        total.keymaps_told += both.reach.keymaps_told;
        total.entered_again += both.reach.entered_again;
        total.keyboards_gone += both.reach.keyboards_gone;
        total.taken_back += both.reach.taken_back;
        Ok(())
    });
    if let Err(failure) = ran {
        panic!("{failure}");
    }
    let total = total.into_inner();
    println!("{total:?}");
    // Steps that never drag nor press would agree too.
    let rare = [
        total.drags,
        total.later_drags,
        total.drops,
        total.cancels,
        total.gone_while_held,
        total.drags_ended,
        total.modifiers_set,
        total.keymaps_told,
        total.entered_again,
        total.keyboards_gone,
        total.taken_back,
    ];
    assert!(rare.iter().all(|reached| *reached > 0), "{total:?}");
}
