//! What clients are sent.

use std::time::Duration;

use yuna_types::{ClientId, Point, SurfaceId};

use crate::{DragId, KeymapId};

/// The serial and the time of what a call sends. The core gives each call a serial of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    /// The serial that the call's events carry.
    pub serial: u32,
    /// The time on Yuna's clock.
    pub time: Duration,
}

/// The modifiers and the group in effect, as `wl_keyboard.modifiers` tells them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Modifiers {
    /// The modifiers held.
    pub depressed: u32,
    /// The modifiers that the next key uses up.
    pub latched: u32,
    /// The modifiers locked, such as Caps Lock.
    pub locked: u32,
    /// The group in effect.
    pub group: u32,
}

/// What scrolls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScrollSource {
    /// A wheel.
    Wheel,
    /// Fingers on a touchpad.
    Finger,
    /// A device that scrolls without steps, such as a trackpoint.
    Continuous,
    /// A wheel pushed sideways.
    WheelTilt,
}

/// A scroll along one axis.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AxisScroll {
    /// How far, in logical units, right or down.
    pub value: f64,
    /// The wheel's steps, each 120.
    pub steps_120: i32,
    /// Whether the scroll ended: the fingers were lifted.
    pub stop: bool,
    /// Whether the device's motion was opposite to the scroll ("natural scrolling").
    pub inverted: bool,
}

impl AxisScroll {
    fn is_empty(&self) -> bool {
        !self.has_distance() && !self.stop
    }

    fn has_distance(&self) -> bool {
        self.value != 0.0 || self.steps_120 != 0
    }

    /// Lays `next` over this one: the distances add up, and the scroll has ended if `next` ended it.
    fn add(&mut self, next: AxisScroll) {
        if next.is_empty() {
            return;
        }
        self.value += next.value;
        self.steps_120 = self.steps_120.saturating_add(next.steps_120);
        self.stop = next.stop;
        self.inverted = next.inverted;
    }
}

/// A scroll, as a device reports it at once.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Scroll {
    /// What scrolls, if known.
    pub source: Option<ScrollSource>,
    /// Across.
    pub horizontal: AxisScroll,
    /// Down.
    pub vertical: AxisScroll,
}

impl Scroll {
    pub(crate) fn is_empty(&self) -> bool {
        self.horizontal.is_empty() && self.vertical.is_empty()
    }

    /// The scroll cut in two, so that no axis has a distance and its end in one: a client reads that
    /// as one axis that ends while the other goes on.
    pub(crate) fn distance_then_end(self) -> [Scroll; 2] {
        let (mut distance, mut end) = (self, Scroll::default());
        end.source = self.source;
        for (first, then) in [
            (&mut distance.horizontal, &mut end.horizontal),
            (&mut distance.vertical, &mut end.vertical),
        ] {
            if first.has_distance() && std::mem::take(&mut first.stop) {
                then.stop = true;
                then.inverted = first.inverted;
            }
        }
        [distance, end]
    }

    /// Lays `next`, of the same source, over this one.
    pub(crate) fn add(&mut self, next: Scroll) {
        self.horizontal.add(next.horizontal);
        self.vertical.add(next.vertical);
    }
}

/// What a client must be sent, or the core must do. A place is relative to its surface's corner.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The pointer enters `surface`.
    PointerEnter {
        /// Its client.
        client: ClientId,
        /// The surface entered.
        surface: SurfaceId,
        /// Its serial, which a request to set the cursor names.
        serial: u32,
        /// The place in it.
        at: Point,
    },
    /// The pointer leaves `surface`.
    PointerLeave {
        /// Its client.
        client: ClientId,
        /// The surface left.
        surface: SurfaceId,
        /// Its serial.
        serial: u32,
    },
    /// The pointer moves in the surface it is on.
    PointerMotion {
        /// Its client.
        client: ClientId,
        /// When.
        time: Duration,
        /// The place in the surface.
        at: Point,
    },
    /// A button is pressed or released.
    PointerButton {
        /// The client told.
        client: ClientId,
        /// Its serial.
        serial: u32,
        /// When.
        time: Duration,
        /// The button, as Linux numbers it.
        button: u32,
        /// Whether it is pressed.
        pressed: bool,
    },
    /// The surface that the pointer is on is scrolled.
    PointerScroll {
        /// Its client.
        client: ClientId,
        /// When.
        time: Duration,
        /// The scroll.
        scroll: Scroll,
    },
    /// Ends a group of pointer events.
    PointerFrame {
        /// The client told.
        client: ClientId,
    },
    /// A finger is put on `surface`. A frame follows, as after each event of a touch but its cancel.
    TouchDown {
        /// Its client.
        client: ClientId,
        /// The surface touched.
        surface: SurfaceId,
        /// Its serial, which a popup's grab may name.
        serial: u32,
        /// When.
        time: Duration,
        /// The finger's name until it is lifted, which no other finger down has.
        id: u32,
        /// The place in the surface.
        at: Point,
    },
    /// A finger moves, outside the surface that it was put on too.
    TouchMotion {
        /// The client of that surface.
        client: ClientId,
        /// When.
        time: Duration,
        /// The finger.
        id: u32,
        /// The place in that surface.
        at: Point,
    },
    /// A finger is lifted, or the surface that it was put on is destroyed.
    TouchUp {
        /// The client of that surface.
        client: ClientId,
        /// Its serial.
        serial: u32,
        /// When.
        time: Duration,
        /// The finger.
        id: u32,
    },
    /// Ends a group of events of a touch.
    TouchFrame {
        /// The client told.
        client: ClientId,
    },
    /// All the fingers on the client's surfaces are taken from it: what they did is to be forgotten.
    TouchCancel {
        /// The client told.
        client: ClientId,
    },
    /// The keyboard enters `surface`; its modifiers always follow.
    KeyboardEnter {
        /// Its client.
        client: ClientId,
        /// The surface entered.
        surface: SurfaceId,
        /// Its serial, which a popup's grab may name.
        serial: u32,
        /// The keys held, in the order they were pressed, as Linux numbers them.
        keys: Vec<u32>,
    },
    /// The keyboard leaves `surface`. Given for a surface destroyed too, which the core may no longer
    /// be able to name to its client.
    KeyboardLeave {
        /// Its client.
        client: ClientId,
        /// The surface left.
        surface: SurfaceId,
        /// Its serial.
        serial: u32,
    },
    /// Every client's keyboards take `keymap`.
    Keymap(KeymapId),
    /// A key is pressed or released.
    Key {
        /// The client told.
        client: ClientId,
        /// Its serial.
        serial: u32,
        /// When.
        time: Duration,
        /// The key, as Linux numbers it.
        key: u32,
        /// Whether it is pressed.
        pressed: bool,
    },
    /// The modifiers change.
    Modifiers {
        /// The client told.
        client: ClientId,
        /// Its serial.
        serial: u32,
        /// The modifiers in effect.
        modifiers: Modifiers,
    },
    /// These popups, which grabbed the seat, are to be dismissed, the last first: it is the topmost.
    /// The core then calls [`look_again`](crate::Seat::look_again): the pointer may still be on one.
    DismissPopups(Vec<SurfaceId>),
    /// A drag enters `surface`, whose client is to be offered its data.
    DragEnter {
        /// The drag.
        drag: DragId,
        /// The surface's client.
        client: ClientId,
        /// The surface entered.
        surface: SurfaceId,
        /// Its serial.
        serial: u32,
        /// The place in it.
        at: Point,
    },
    /// A drag moves in the surface it is over.
    DragMotion {
        /// The drag.
        drag: DragId,
        /// The surface's client.
        client: ClientId,
        /// When.
        time: Duration,
        /// The place in the surface.
        at: Point,
    },
    /// A drag leaves `surface`.
    DragLeave {
        /// The drag.
        drag: DragId,
        /// The surface's client.
        client: ClientId,
        /// The surface left.
        surface: SurfaceId,
    },
    /// A drag is dropped on `surface`; its leave follows.
    DragDrop {
        /// The drag.
        drag: DragId,
        /// The surface's client.
        client: ClientId,
        /// The surface under it.
        surface: SurfaceId,
    },
    /// The pointer lets a drag go: the core tells its source how it ended.
    DragEnded {
        /// The drag.
        drag: DragId,
        /// Whether the user dropped it, on a surface or not, rather than something cancelling it.
        released: bool,
    },
}
