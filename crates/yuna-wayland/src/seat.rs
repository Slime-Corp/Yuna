//! `wl_seat`, `wl_pointer`, `wl_keyboard`, `wl_touch`, and `cursor-shape-v1`: requests, events,
//! errors, value types and the small dispatch trait implemented by the core. Yuna has no tablet, and
//! tells a finger's place alone, neither its shape nor its orientation.

use std::os::fd::BorrowedFd;

use crate::{NewObject, ObjectHandle, ObjectId, ProtocolError, Serial};

/// The version of `wl_seat` Yuna offers.
pub const SEAT_VERSION: u32 = 9;

/// The version of `wp_cursor_shape_manager_v1` Yuna offers.
pub const CURSOR_SHAPE_VERSION: u32 = 2;

/// The role of a surface that a client shows as its cursor.
pub const CURSOR_ROLE: &str = "cursor_image";

/// Marker type for a newly created `wl_pointer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointerInterface;

/// Marker type for a newly created `wl_keyboard`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardInterface;

/// Marker type for a newly created `wl_touch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TouchInterface;

/// The devices a seat has, as `wl_seat.capabilities` tells them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Capabilities {
    /// A pointer.
    pub pointer: bool,
    /// A keyboard.
    pub keyboard: bool,
    /// A touchscreen.
    pub touch: bool,
}

/// The direction of a scroll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    /// Down.
    Vertical,
    /// Right.
    Horizontal,
}

/// What scrolls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxisSource {
    /// A wheel.
    Wheel,
    /// Fingers on a touchpad.
    Finger,
    /// A device that scrolls without steps.
    Continuous,
    /// A wheel pushed sideways, from version 6.
    WheelTilt,
}

/// Protocol errors on `wl_seat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum SeatError {
    /// The seat never had the device asked for.
    MissingCapability = 0,
}

impl SeatError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Protocol errors on `wl_pointer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum PointerError {
    /// The surface given as a cursor has another role.
    Role = 0,
}

impl PointerError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Protocol errors on `wp_cursor_shape_device_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum CursorShapeError {
    /// The shape is none of those that the object's version has.
    InvalidShape = 1,
}

impl CursorShapeError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// The shapes that `wp_cursor_shape_device_v1.set_shape` names, from 1, by their CSS names; the last
/// two came with version 2.
const SHAPES: [&str; 36] = [
    "default",
    "context-menu",
    "help",
    "pointer",
    "progress",
    "wait",
    "cell",
    "crosshair",
    "text",
    "vertical-text",
    "alias",
    "copy",
    "move",
    "no-drop",
    "not-allowed",
    "grab",
    "grabbing",
    "e-resize",
    "n-resize",
    "ne-resize",
    "nw-resize",
    "s-resize",
    "se-resize",
    "sw-resize",
    "w-resize",
    "ew-resize",
    "ns-resize",
    "nesw-resize",
    "nwse-resize",
    "col-resize",
    "row-resize",
    "all-scroll",
    "zoom-in",
    "zoom-out",
    "dnd-ask",
    "all-resize",
];

/// How many of [`SHAPES`] version 1 has.
const SHAPES_OF_VERSION_1: usize = 34;

/// The CSS name of the shape that the wire calls `raw`, for an object of this version; the raw value
/// of one that it does not have.
pub fn shape_name(raw: u32, version: u32) -> Result<&'static str, u32> {
    let known = match version {
        ..=1 => &SHAPES[..SHAPES_OF_VERSION_1],
        _ => &SHAPES[..],
    };
    let index = raw.checked_sub(1).and_then(|it| usize::try_from(it).ok());
    index.and_then(|index| known.get(index)).copied().ok_or(raw)
}

/// Requests on `wl_seat`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeatRequest {
    /// Create a `wl_pointer`.
    GetPointer {
        /// The new object.
        id: NewObject<PointerInterface>,
    },
    /// Create a `wl_keyboard`.
    GetKeyboard {
        /// The new object.
        id: NewObject<KeyboardInterface>,
    },
    /// Create a `wl_touch`.
    GetTouch {
        /// The new object.
        id: NewObject<TouchInterface>,
    },
}

/// Requests on `wl_pointer`, its release apart ([`SeatDispatch::pointer_destroyed`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PointerRequest {
    /// Show `surface` as the cursor, or none.
    SetCursor {
        /// The serial of the `enter` that this answers.
        serial: Serial,
        /// The surface drawn; none hides the cursor.
        surface: Option<ObjectId>,
        /// The place in it, in the client's units, that is the pointer's own.
        hotspot: (i32, i32),
    },
}

/// Requests on `wp_cursor_shape_device_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CursorShapeRequest {
    /// Show the cursor of this shape.
    SetShape {
        /// The serial of the `enter` that this answers.
        serial: Serial,
        /// Raw wire value, validated by the module ([`shape_name`]).
        shape: u32,
    },
}

/// Events of `wl_seat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeatEvent<'a> {
    /// The devices it has.
    Capabilities(Capabilities),
    /// Its name, from version 2.
    Name(&'a str),
}

/// Events of `wl_pointer`. Places and distances are in the client's units, times in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerEvent<'a> {
    /// It enters a surface.
    Enter {
        /// What a request to set the cursor names.
        serial: Serial,
        /// The surface.
        surface: &'a ObjectId,
        /// The place in it.
        at: (f64, f64),
    },
    /// It leaves a surface.
    Leave {
        /// Its serial.
        serial: Serial,
        /// The surface.
        surface: &'a ObjectId,
    },
    /// It moves in the surface it is on.
    Motion {
        /// When.
        time: u32,
        /// The place in the surface.
        at: (f64, f64),
    },
    /// A button is pressed or released.
    Button {
        /// Its serial.
        serial: Serial,
        /// When.
        time: u32,
        /// The button, as Linux numbers it.
        button: u32,
        /// Whether it is pressed.
        pressed: bool,
    },
    /// It scrolls this far.
    Axis {
        /// When.
        time: u32,
        /// Which way.
        axis: Axis,
        /// How far.
        value: f64,
    },
    /// The events before it belong together, from version 5.
    Frame,
    /// What scrolls, from version 5.
    AxisSource(AxisSource),
    /// The scroll ended, from version 5.
    AxisStop {
        /// When.
        time: u32,
        /// Which way.
        axis: Axis,
    },
    /// The wheel's whole steps, from version 5 to 7.
    AxisDiscrete {
        /// Which way.
        axis: Axis,
        /// How many.
        steps: i32,
    },
    /// The wheel's steps, each 120, from version 8.
    AxisValue120 {
        /// Which way.
        axis: Axis,
        /// How many, times 120.
        value: i32,
    },
    /// Whether the device moved the other way than what it scrolls, from version 9.
    AxisRelativeDirection {
        /// Which way.
        axis: Axis,
        /// Whether it did.
        inverted: bool,
    },
}

/// Events of `wl_keyboard`. Keys are numbered as Linux does, times are in milliseconds.
#[derive(Debug, Clone, Copy)]
pub enum KeyboardEvent<'a> {
    /// The keymap, in XKB's text, which reads the keys from now on.
    Keymap {
        /// A file that holds it, with a final NUL.
        file: BorrowedFd<'a>,
        /// Its size, that NUL counted.
        size: u32,
    },
    /// It enters a surface.
    Enter {
        /// Its serial.
        serial: Serial,
        /// The surface.
        surface: &'a ObjectId,
        /// The keys held.
        keys: &'a [u32],
    },
    /// It leaves a surface.
    Leave {
        /// Its serial.
        serial: Serial,
        /// The surface.
        surface: &'a ObjectId,
    },
    /// A key is pressed or released.
    Key {
        /// Its serial.
        serial: Serial,
        /// When.
        time: u32,
        /// The key.
        key: u32,
        /// Whether it is pressed.
        pressed: bool,
    },
    /// The modifiers and the group in effect.
    Modifiers {
        /// Its serial.
        serial: Serial,
        /// The modifiers held.
        depressed: u32,
        /// Those that the next key uses up.
        latched: u32,
        /// Those locked.
        locked: u32,
        /// The group.
        group: u32,
    },
    /// How a client repeats a held key, from version 4.
    RepeatInfo {
        /// How many times a second.
        rate: i32,
        /// After how many milliseconds.
        delay: i32,
    },
}

/// Events of `wl_touch`. Places are in the client's units, times in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TouchEvent<'a> {
    /// A finger is put on a surface.
    Down {
        /// What a request that answers it names.
        serial: Serial,
        /// When.
        time: u32,
        /// The surface.
        surface: &'a ObjectId,
        /// The finger's name, until it is lifted.
        id: u32,
        /// The place in the surface.
        at: (f64, f64),
    },
    /// A finger is lifted.
    Up {
        /// Its serial.
        serial: Serial,
        /// When.
        time: u32,
        /// The finger.
        id: u32,
    },
    /// A finger moves.
    Motion {
        /// When.
        time: u32,
        /// The finger.
        id: u32,
        /// The place in the surface that it was put on.
        at: (f64, f64),
    },
    /// The events before it belong together.
    Frame,
    /// All the fingers down are taken away: what they did is to be forgotten.
    Cancel,
}

/// Where the seat's module sends its events: [`Display`](crate::Display), or a list in its tests. An
/// event for an object that is gone is dropped.
///
/// The module writes here rather than return its events: a pointer's motion comes thousands of times
/// a second.
pub trait SeatOutbox {
    /// Sends an event of a `wl_seat`.
    fn seat_event(&mut self, object: &ObjectId, event: SeatEvent<'_>);

    /// Sends an event of a `wl_pointer`.
    fn pointer_event(&mut self, object: &ObjectId, event: PointerEvent<'_>);

    /// Sends an event of a `wl_keyboard`.
    fn keyboard_event(&mut self, object: &ObjectId, event: KeyboardEvent<'_>);

    /// Sends an event of a `wl_touch`.
    fn touch_event(&mut self, object: &ObjectId, event: TouchEvent<'_>);
}

/// Small dispatch trait for the seat's objects, implemented by the core. What a request asks is done
/// before its method returns.
pub trait SeatDispatch {
    /// A client binds the seat.
    fn seat_bound(&mut self, object: &ObjectHandle);

    /// Handles a request on a `wl_seat`.
    fn seat_request(&mut self, object: &ObjectHandle, request: SeatRequest);

    /// Handles a request on a `wl_pointer`.
    fn pointer_request(&mut self, object: &ObjectHandle, request: PointerRequest);

    /// Handles a request on a `wp_cursor_shape_device_v1`, always a pointer's: Yuna offers no tablet
    /// that could have one.
    fn cursor_shape_request(&mut self, object: &ObjectHandle, request: CursorShapeRequest);

    /// Called when a `wl_pointer` is destroyed, by its release or as its client goes.
    fn pointer_destroyed(&mut self, object: &ObjectId);

    /// Called when a `wl_keyboard` is destroyed, by its release or as its client goes.
    fn keyboard_destroyed(&mut self, object: &ObjectId);

    /// Called when a `wl_touch` is destroyed, by its release or as its client goes.
    fn touch_destroyed(&mut self, object: &ObjectId);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shape_is_named_from_1_and_the_last_two_from_version_2() {
        assert_eq!(shape_name(1, 1), Ok("default"));
        assert_eq!(shape_name(34, 1), Ok("zoom-out"));
        assert_eq!(shape_name(35, 1), Err(35));
        assert_eq!(shape_name(35, 2), Ok("dnd-ask"));
        assert_eq!(shape_name(36, 2), Ok("all-resize"));
        assert_eq!(shape_name(0, 2), Err(0));
        assert_eq!(shape_name(37, 2), Err(37));
        assert_eq!(shape_name(u32::MAX, 2), Err(u32::MAX));
    }
}
