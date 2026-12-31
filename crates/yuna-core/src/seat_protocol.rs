//! `wl_seat` and `cursor-shape-v1`, a protocol module in Yuna's own shape
//! ([the rules](../../../docs/rules/protocol-modules.md)): each client's `wl_pointer`s,
//! `wl_keyboard`s and `wl_touch`es (`touch.rs`), how each version is told an event of the seat, and
//! the cursor asked for.
//!
//! It decides nothing of the seat: `yuna-seat` says who is told what, and [`SeatProtocol::tell`]
//! writes it on every object of that client.

use std::fs::File;
use std::os::fd::AsFd;
use std::rc::Rc;
use std::time::Duration;

use rustc_hash::FxHashMap;
use yuna_seat::{AxisScroll, Event, Modifiers, Scroll, ScrollSource};
use yuna_types::{ClientId, Point};
use yuna_wayland::seat::{
    Axis, AxisSource, Capabilities, CursorShapeError, KeyboardEvent, PointerEvent, SeatError,
    SeatEvent, SeatOutbox, shape_name,
};
use yuna_wayland::{ObjectHandle, ObjectId, ProtocolError, Serial};

use crate::keymap_file::KeymapFile;
use touch::Touch;

mod touch;

/// The most `wl_pointer`s, and as many `wl_keyboard`s and `wl_touch`es, that one client is told events on: each event
/// is written once for each. Toolkits make one or two. One made past it stays silent.
pub(crate) const MAX_DEVICES_OF_A_CLIENT: usize = 32;

/// The most keymaps, each a descriptor, that wait to be written to a client: past it, one whose
/// socket takes no more is ended, as one whose buffer is full. A person changes a layout a few times; a game that a virtual
/// keyboard types into while it is frozen is told one at each change of keyboard.
pub(crate) const MAX_UNREAD_KEYMAPS: usize = 64;

/// How many times a second a held key repeats, and after how many milliseconds, as most desktops
/// have it. Clients repeat a held key themselves.
const REPEAT_RATE: i32 = 25;
const REPEAT_DELAY_MS: i32 = 600;

/// The versions of `wl_pointer` that brought what older ones are not told.
const POINTER_FRAME: u32 = 5;
const POINTER_WHEEL_TILT: u32 = 6;
const POINTER_VALUE120: u32 = 8;
const POINTER_RELATIVE_DIRECTION: u32 = 9;

/// The versions of `wl_keyboard` that brought the repeat's rate, and the promise to map the keymap
/// privately.
const KEYBOARD_REPEAT_INFO: u32 = 4;
const KEYBOARD_PRIVATE_KEYMAP: u32 = 7;

/// The cursor that a client asked for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Cursor {
    /// None.
    Hidden,
    /// The one of this CSS name.
    Named(&'static str),
    /// One that it draws on this surface, whose point `hotspot`, in logical units, is the pointer's.
    Surface {
        surface: ObjectId,
        hotspot: (f64, f64),
    },
}

/// What the client that asks for a cursor has of the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PointerRight {
    /// Nothing: the pointer is elsewhere.
    None,
    /// The pointer is on a surface of its own: it names the `enter` that it was told.
    IsOn,
    /// It holds the pointer, by a button pressed on it or a drag that it started: any serial does,
    /// as programs name the press.
    Holds,
}

/// [`MAX_UNREAD_KEYMAPS`] wait for this client: they are to be written before it is told more, or
/// the client ended if it takes none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TooManyKeymaps(pub ClientId);

/// The seat, as clients see it.
pub(crate) struct SeatProtocol {
    name: String,
    capabilities: Capabilities,
    keymap: Rc<KeymapFile>,
    clients: FxHashMap<ClientId, ClientObjects>,
    /// Whether a client was given a keymap since all were last written.
    is_keymap_unwritten: bool,
    cursor: Cursor,
}

/// What a client has of the seat, and what it was told.
#[derive(Default)]
struct ClientObjects {
    pointers: Vec<Pointer>,
    keyboards: Vec<Keyboard>,
    touches: Vec<Touch>,
    /// How many of its units a logical unit is: more than one for Xwayland alone. Known once it
    /// makes a device.
    scale: f64,
    /// The surface that it was told the pointer is on.
    pointer_on: Option<PointerOn>,
    /// The surface that it was told the keyboard is on, and the serial of that `enter`.
    keyboard_on: Option<(ObjectId, Serial)>,
    /// Whether it stopped reading.
    is_congested: bool,
    /// Whether the keymap changed since the last that it was sent.
    is_owed_keymap: bool,
    /// The keymaps sent since all that it was sent was last written.
    unread_keymaps: usize,
    /// The file that its keyboards below version 7 read the keymap from, once one needed it.
    own_keymap: Option<File>,
}

struct PointerOn {
    surface: ObjectId,
    serial: Serial,
    at: Point,
}

struct Pointer {
    object: ObjectId,
    version: u32,
    /// What a wheel turned since its last whole step, across and down, each step 120: versions 5
    /// to 7 are told whole steps alone.
    part_of_a_step: [i32; 2],
}

struct Keyboard {
    object: ObjectId,
    version: u32,
}

impl SeatProtocol {
    /// A seat of this name and these devices, whose keymap is `keymap`.
    pub(crate) fn new(
        name: String,
        capabilities: Capabilities,
        keymap: KeymapFile,
    ) -> SeatProtocol {
        SeatProtocol {
            name,
            capabilities,
            keymap: Rc::new(keymap),
            clients: FxHashMap::default(),
            is_keymap_unwritten: false,
            cursor: Cursor::Named("default"),
        }
    }

    /// A client binds `wl_seat`.
    pub(crate) fn bound(&self, object: &ObjectHandle, out: &mut impl SeatOutbox) {
        if object.version() >= 2 {
            out.seat_event(object.id(), SeatEvent::Name(&self.name));
        }
        out.seat_event(object.id(), SeatEvent::Capabilities(self.capabilities));
    }

    /// `client`, whose units are `scale` in a logical one, makes a `wl_pointer`: it is told the
    /// surface that the pointer is on, if it is the client's.
    pub(crate) fn pointer_made(
        &mut self,
        client: ClientId,
        scale: f64,
        seat: &ObjectHandle,
        made: &ObjectHandle,
        out: &mut impl SeatOutbox,
    ) -> Result<(), ProtocolError> {
        if !self.capabilities.pointer {
            return Err(SeatError::MissingCapability
                .on(seat.id().clone(), "wl_seat.get_pointer: missing capability"));
        }
        let objects = self.objects_of(client, scale);
        if objects.pointers.len() >= MAX_DEVICES_OF_A_CLIENT {
            tracing::debug!(
                client = client.0,
                "a client's wl_pointer past its bound is silent"
            );
            return Ok(());
        }
        let pointer = Pointer {
            object: made.id().clone(),
            version: made.version(),
            part_of_a_step: [0, 0],
        };
        if let Some(on) = &objects.pointer_on {
            let at = (on.at.x * scale, on.at.y * scale);
            let entered = PointerEvent::Enter {
                serial: on.serial,
                surface: &on.surface,
                at,
            };
            out.pointer_event(&pointer.object, entered);
            pointer.frame(out);
        }
        objects.pointers.push(pointer);
        Ok(())
    }

    /// `client` makes a `wl_keyboard`: it is given the keymap, and told the surface that the
    /// keyboard is on, if it is the client's, with the keys held and the modifiers in effect.
    pub(crate) fn keyboard_made(
        &mut self,
        client: ClientId,
        scale: f64,
        seat: &ObjectHandle,
        made: &ObjectHandle,
        held: (&[u32], Modifiers),
        out: &mut impl SeatOutbox,
    ) -> Result<(), ProtocolError> {
        if !self.capabilities.keyboard {
            return Err(SeatError::MissingCapability.on(
                seat.id().clone(),
                "wl_seat.get_keyboard: missing capability",
            ));
        }
        let keymap = self.keymap.clone();
        let objects = self.objects_of(client, scale);
        if objects.keyboards.len() >= MAX_DEVICES_OF_A_CLIENT {
            tracing::debug!(
                client = client.0,
                "a client's wl_keyboard past its bound is silent"
            );
            return Ok(());
        }
        let keyboard = Keyboard {
            object: made.id().clone(),
            version: made.version(),
        };
        objects.give(&keyboard, &keymap, out);
        self.is_keymap_unwritten = true;
        let objects = self.objects_of(client, scale);
        if keyboard.version >= KEYBOARD_REPEAT_INFO {
            let repeat = KeyboardEvent::RepeatInfo {
                rate: REPEAT_RATE,
                delay: REPEAT_DELAY_MS,
            };
            out.keyboard_event(&keyboard.object, repeat);
        }
        if let Some((surface, serial)) = &objects.keyboard_on {
            let (keys, modifiers) = held;
            let entered = KeyboardEvent::Enter {
                serial: *serial,
                surface,
                keys,
            };
            out.keyboard_event(&keyboard.object, entered);
            out.keyboard_event(&keyboard.object, modifiers_event(*serial, modifiers));
        }
        objects.keyboards.push(keyboard);
        Ok(())
    }

    pub(crate) fn pointer_destroyed(&mut self, object: &ObjectId) {
        for objects in self.clients.values_mut() {
            objects.pointers.retain(|pointer| pointer.object != *object);
        }
    }

    pub(crate) fn keyboard_destroyed(&mut self, object: &ObjectId) {
        for objects in self.clients.values_mut() {
            objects
                .keyboards
                .retain(|keyboard| keyboard.object != *object);
        }
    }

    pub(crate) fn client_gone(&mut self, client: ClientId) {
        self.clients.remove(&client);
    }

    /// `surface` is destroyed: the pointer left it, which its client is not told, for it could not be
    /// named.
    pub(crate) fn surface_gone(&mut self, surface: &ObjectId) {
        for objects in self.clients.values_mut() {
            let left = |on: &mut PointerOn| on.surface == *surface;
            if objects.pointer_on.take_if(left).is_some() {
                objects.forget_parts_of_steps();
            }
        }
    }

    /// Whether one keymap more may wait for `client`, as each keyboard that it makes brings one.
    pub(crate) fn may_give_keymap(&self, client: ClientId) -> bool {
        let objects = self.clients.get(&client);
        objects.is_none_or(|objects| objects.unread_keymaps < MAX_UNREAD_KEYMAPS)
    }

    /// All that `client` was sent is written.
    pub(crate) fn written(&mut self, client: ClientId) {
        if let Some(objects) = self.clients.get_mut(&client) {
            objects.unread_keymaps = 0;
        }
    }

    /// All that every client was sent is written, but for those that do not read.
    pub(crate) fn all_written(&mut self) {
        if std::mem::take(&mut self.is_keymap_unwritten) {
            for objects in self.clients.values_mut().filter(|it| !it.is_congested) {
                objects.unread_keymaps = 0;
            }
        }
    }

    /// `client` stopped reading, before it made any device of the seat maybe: it is given a keymap
    /// only before what is read with it.
    pub(crate) fn congested(&mut self, client: ClientId) {
        self.clients.entry(client).or_default().is_congested = true;
    }

    /// `client` reads again: it is given the keymap that it is owed.
    pub(crate) fn drained(&mut self, client: ClientId, out: &mut impl SeatOutbox) {
        if let Some(objects) = self.clients.get_mut(&client) {
            objects.is_congested = false;
            objects.unread_keymaps = 0;
            objects.give_owed_keymap(&self.keymap, out);
        }
    }

    /// Every client's keyboards take `keymap`, which they are given now, or, for a client that reads
    /// nothing or has too many to read, before the next event of its keyboard.
    pub(crate) fn keymap_changed(&mut self, keymap: KeymapFile, out: &mut impl SeatOutbox) {
        self.keymap = Rc::new(keymap);
        for objects in self.clients.values_mut() {
            objects.is_owed_keymap = true;
            objects.own_keymap = None;
            if !objects.is_congested && objects.takes_a_keymap() {
                objects.give_owed_keymap(&self.keymap, out);
            }
        }
        self.is_keymap_unwritten = true;
    }

    /// Writes an event of the seat on its client's objects. `surface` is the surface that it names,
    /// none for one destroyed since: its client was told nothing of it, and is told nothing on it.
    /// What is no event of `wl_pointer`, `wl_keyboard` nor `wl_touch` is the core's. Refused, nothing is told,
    /// and it may be told again.
    pub(crate) fn tell(
        &mut self,
        event: &Event,
        surface: Option<ObjectId>,
        out: &mut impl SeatOutbox,
    ) -> Result<(), TooManyKeymaps> {
        let Some(client) = client_of(event) else {
            return Ok(());
        };
        // One that has none of the seat's objects yet is told where the devices are as it makes them.
        let objects = self.clients.entry(client).or_default();
        let refused = |()| TooManyKeymaps(client);
        match event {
            Event::PointerEnter { serial, at, .. } => {
                objects.pointer_on = surface.map(|surface| PointerOn {
                    surface,
                    serial: Serial(*serial),
                    at: *at,
                });
                objects.tell_entered(out);
            }
            Event::PointerLeave { serial, .. } => {
                if let Some(left) = objects.pointer_on.take()
                    && surface.is_some()
                {
                    let left = PointerEvent::Leave {
                        serial: Serial(*serial),
                        surface: &left.surface,
                    };
                    objects.tell_pointers(left, out);
                }
                objects.forget_parts_of_steps();
            }
            Event::PointerMotion { time, at, .. } => {
                let at = *at;
                if let Some(on) = &mut objects.pointer_on {
                    on.at = at;
                    let moved = PointerEvent::Motion {
                        time: millis(*time),
                        at: (at.x * objects.scale, at.y * objects.scale),
                    };
                    objects.tell_pointers(moved, out);
                }
            }
            Event::PointerButton {
                serial,
                time,
                button,
                pressed,
                ..
            } if objects.pointer_on.is_some() => {
                let button = PointerEvent::Button {
                    serial: Serial(*serial),
                    time: millis(*time),
                    button: *button,
                    pressed: *pressed,
                };
                objects.tell_pointers(button, out);
            }
            Event::PointerScroll { time, scroll, .. } if objects.pointer_on.is_some() => {
                for pointer in &mut objects.pointers {
                    pointer.scroll(millis(*time), scroll, objects.scale, out);
                }
            }
            Event::PointerFrame { .. } => {
                for pointer in &objects.pointers {
                    pointer.frame(out);
                }
            }
            Event::KeyboardEnter { serial, keys, .. } => {
                objects.read_with(&self.keymap, out).map_err(refused)?;
                objects.keyboard_on = surface.map(|surface| (surface, Serial(*serial)));
                if let Some((surface, serial)) = &objects.keyboard_on {
                    let entered = KeyboardEvent::Enter {
                        serial: *serial,
                        surface,
                        keys,
                    };
                    objects.tell_keyboards(entered, out);
                }
            }
            Event::KeyboardLeave { serial, .. } => {
                if let Some((left, _)) = objects.keyboard_on.take()
                    && surface.is_some()
                {
                    let left = KeyboardEvent::Leave {
                        serial: Serial(*serial),
                        surface: &left,
                    };
                    objects.tell_keyboards(left, out);
                }
            }
            Event::Key {
                serial,
                time,
                key,
                pressed,
                ..
            } if objects.keyboard_on.is_some() => {
                objects.read_with(&self.keymap, out).map_err(refused)?;
                let key = KeyboardEvent::Key {
                    serial: Serial(*serial),
                    time: millis(*time),
                    key: *key,
                    pressed: *pressed,
                };
                objects.tell_keyboards(key, out);
            }
            Event::Modifiers {
                serial, modifiers, ..
            } if objects.keyboard_on.is_some() => {
                objects.read_with(&self.keymap, out).map_err(refused)?;
                objects.tell_keyboards(modifiers_event(Serial(*serial), *modifiers), out);
            }
            Event::TouchDown { .. }
            | Event::TouchMotion { .. }
            | Event::TouchUp { .. }
            | Event::TouchFrame { .. }
            | Event::TouchCancel { .. } => objects.tell_touch(event, surface.as_ref(), out),
            _ => {}
        }
        Ok(())
    }

    /// Whether `client`, which has `right` over the pointer, may ask for a cursor with `serial`.
    pub(crate) fn may_set_cursor(
        &self,
        client: ClientId,
        serial: Serial,
        right: PointerRight,
    ) -> bool {
        match right {
            PointerRight::None => false,
            PointerRight::Holds => true,
            PointerRight::IsOn => self
                .clients
                .get(&client)
                .and_then(|objects| objects.pointer_on.as_ref())
                .is_some_and(|on| on.serial == serial),
        }
    }

    /// The cursor of the shape that the wire calls `shape`, for a device of `cursor-shape-v1`.
    pub(crate) fn cursor_of_shape(
        device: &ObjectHandle,
        shape: u32,
    ) -> Result<Cursor, ProtocolError> {
        shape_name(shape, device.version())
            .map(Cursor::Named)
            .map_err(|_| {
                CursorShapeError::InvalidShape.on(device.id().clone(), "no shape has this number")
            })
    }

    pub(crate) fn set_cursor(&mut self, cursor: Cursor) {
        self.cursor = cursor;
    }

    /// The pointer is on another surface, whose client says its own cursor; or on none.
    pub(crate) fn forget_cursor(&mut self) {
        self.cursor = Cursor::Named("default");
    }

    pub(crate) fn cursor(&self) -> &Cursor {
        &self.cursor
    }

    /// The content of `surface` moved by `offset`: a cursor drawn there keeps its place, as its
    /// client gave no other hotspot.
    pub(crate) fn move_cursor(&mut self, moved: &ObjectId, offset: (f64, f64)) {
        if let Cursor::Surface { surface, hotspot } = &mut self.cursor
            && surface == moved
        {
            hotspot.0 -= offset.0;
            hotspot.1 -= offset.1;
        }
    }

    fn objects_of(&mut self, client: ClientId, scale: f64) -> &mut ClientObjects {
        let objects = self.clients.entry(client).or_default();
        objects.scale = scale;
        objects
    }
}

impl ClientObjects {
    fn tell_pointers(&self, event: PointerEvent<'_>, out: &mut impl SeatOutbox) {
        for pointer in &self.pointers {
            out.pointer_event(&pointer.object, event);
        }
    }

    /// The pointer left: what a wheel turned there is no part of a step elsewhere.
    fn forget_parts_of_steps(&mut self) {
        for pointer in &mut self.pointers {
            pointer.part_of_a_step = [0, 0];
        }
    }

    fn tell_keyboards(&self, event: KeyboardEvent<'_>, out: &mut impl SeatOutbox) {
        for keyboard in &self.keyboards {
            out.keyboard_event(&keyboard.object, event);
        }
    }

    /// Tells its pointers the surface that they entered.
    fn tell_entered(&self, out: &mut impl SeatOutbox) {
        if let Some(on) = &self.pointer_on {
            let entered = PointerEvent::Enter {
                serial: on.serial,
                surface: &on.surface,
                at: (on.at.x * self.scale, on.at.y * self.scale),
            };
            self.tell_pointers(entered, out);
        }
    }

    /// Before an event that its keyboards read with the keymap: they are given the one they are
    /// owed. Refused when it has too many to read.
    fn read_with(&mut self, keymap: &KeymapFile, out: &mut impl SeatOutbox) -> Result<(), ()> {
        if self.is_owed_keymap && !self.takes_a_keymap() {
            return Err(());
        }
        self.give_owed_keymap(keymap, out);
        Ok(())
    }

    /// Whether each of its keyboards may be given one keymap more.
    fn takes_a_keymap(&self) -> bool {
        self.unread_keymaps + self.keyboards.len() <= MAX_UNREAD_KEYMAPS
    }

    fn give_owed_keymap(&mut self, keymap: &KeymapFile, out: &mut impl SeatOutbox) {
        if std::mem::take(&mut self.is_owed_keymap) {
            let keyboards = std::mem::take(&mut self.keyboards);
            for keyboard in &keyboards {
                self.give(keyboard, keymap, out);
            }
            self.keyboards = keyboards;
        }
    }

    /// Gives `keyboard`, one of its own, `keymap`, the seat's.
    fn give(&mut self, keyboard: &Keyboard, keymap: &KeymapFile, out: &mut impl SeatOutbox) {
        let file = if keyboard.version >= KEYBOARD_PRIVATE_KEYMAP {
            keymap.shared()
        } else {
            if self.own_keymap.is_none() {
                self.own_keymap = keymap
                    .own_copy()
                    .inspect_err(|error| {
                        tracing::error!(%error, "a client is not given the keymap: no file for it");
                    })
                    .ok();
            }
            let Some(own) = &self.own_keymap else {
                return;
            };
            own.as_fd()
        };
        let size = keymap.size();
        out.keyboard_event(&keyboard.object, KeyboardEvent::Keymap { file, size });
        self.unread_keymaps += 1;
    }
}

impl Pointer {
    fn frame(&self, out: &mut impl SeatOutbox) {
        if self.version >= POINTER_FRAME {
            out.pointer_event(&self.object, PointerEvent::Frame);
        }
    }

    /// Tells a scroll in the order that `wl_pointer` asks: its source, then, on each axis, its steps
    /// and its direction before its distance.
    fn scroll(&mut self, time: u32, scroll: &Scroll, scale: f64, out: &mut impl SeatOutbox) {
        if let Some(source) = scroll.source
            && self.version >= POINTER_FRAME
        {
            let source = match source {
                ScrollSource::Wheel => AxisSource::Wheel,
                ScrollSource::Finger => AxisSource::Finger,
                ScrollSource::Continuous => AxisSource::Continuous,
                ScrollSource::WheelTilt if self.version >= POINTER_WHEEL_TILT => {
                    AxisSource::WheelTilt
                }
                ScrollSource::WheelTilt => AxisSource::Wheel,
            };
            out.pointer_event(&self.object, PointerEvent::AxisSource(source));
        }
        let axes = [
            (Axis::Horizontal, scroll.horizontal),
            (Axis::Vertical, scroll.vertical),
        ];
        for (index, (axis, scroll)) in axes.into_iter().enumerate() {
            self.scroll_axis(time, (index, axis), scroll, scale, out);
        }
    }

    fn scroll_axis(
        &mut self,
        time: u32,
        (index, axis): (usize, Axis),
        scroll: AxisScroll,
        scale: f64,
        out: &mut impl SeatOutbox,
    ) {
        if scroll.value != 0.0 || scroll.steps_120 != 0 {
            if scroll.steps_120 != 0 && self.version >= POINTER_VALUE120 {
                let value = scroll.steps_120;
                out.pointer_event(&self.object, PointerEvent::AxisValue120 { axis, value });
            } else if scroll.steps_120 != 0 && self.version >= POINTER_FRAME {
                let turned = &mut self.part_of_a_step[index];
                *turned = turned.saturating_add(scroll.steps_120);
                let steps = *turned / 120;
                *turned %= 120;
                if steps != 0 {
                    out.pointer_event(&self.object, PointerEvent::AxisDiscrete { axis, steps });
                }
            }
            if self.version >= POINTER_RELATIVE_DIRECTION {
                let inverted = scroll.inverted;
                let direction = PointerEvent::AxisRelativeDirection { axis, inverted };
                out.pointer_event(&self.object, direction);
            }
            let value = scroll.value * scale;
            out.pointer_event(&self.object, PointerEvent::Axis { time, axis, value });
        }
        if scroll.stop {
            self.part_of_a_step[index] = 0;
            if self.version >= POINTER_FRAME {
                out.pointer_event(&self.object, PointerEvent::AxisStop { time, axis });
            }
        }
    }
}

/// The client that an event of `wl_pointer`, `wl_keyboard` or `wl_touch` is for.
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
        | Event::TouchDown { client, .. }
        | Event::TouchMotion { client, .. }
        | Event::TouchUp { client, .. }
        | Event::TouchFrame { client }
        | Event::TouchCancel { client } => Some(*client),
        Event::Keymap(_)
        | Event::DismissPopups(_)
        | Event::DragEnter { .. }
        | Event::DragMotion { .. }
        | Event::DragLeave { .. }
        | Event::DragDrop { .. }
        | Event::DragEnded { .. } => None,
    }
}

fn modifiers_event(serial: Serial, modifiers: Modifiers) -> KeyboardEvent<'static> {
    KeyboardEvent::Modifiers {
        serial,
        depressed: modifiers.depressed,
        latched: modifiers.latched,
        locked: modifiers.locked,
        group: modifiers.group,
    }
}

/// A time as the wire has it, which wraps every 49 days.
fn millis(time: Duration) -> u32 {
    time.as_millis() as u32
}

#[cfg(test)]
mod tests;
