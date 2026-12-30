//! `virtual-keyboard-unstable-v1` and `wlr-virtual-pointer-unstable-v1`: requests, errors and the
//! small dispatch traits implemented by the core. A client drives the seat's input through them;
//! neither has an event.

use std::os::fd::OwnedFd;

use crate::{NewObject, ObjectHandle, ObjectId, ProtocolError};

/// The version of `zwp_virtual_keyboard_manager_v1` Yuna offers.
pub const VIRTUAL_KEYBOARD_VERSION: u32 = 1;

/// The version of `zwlr_virtual_pointer_manager_v1` Yuna offers.
pub const VIRTUAL_POINTER_VERSION: u32 = 2;

/// Marker type for a newly created `zwp_virtual_keyboard_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VirtualKeyboardInterface;

/// Marker type for a newly created `zwlr_virtual_pointer_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VirtualPointerInterface;

/// Protocol errors on `zwp_virtual_keyboard_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum VirtualKeyboardError {
    /// A key or modifiers before any keymap.
    NoKeymap = 0,
}

impl VirtualKeyboardError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Protocol errors on `zwlr_virtual_pointer_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum VirtualPointerError {
    /// An axis that `wl_pointer.axis` does not name.
    InvalidAxis = 0,
    /// A source that `wl_pointer.axis_source` does not name.
    InvalidAxisSource = 1,
}

impl VirtualPointerError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Requests on `zwp_virtual_keyboard_manager_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VirtualKeyboardManagerRequest {
    /// Create a virtual keyboard on the seat.
    Create {
        /// The new object.
        id: NewObject<VirtualKeyboardInterface>,
    },
}

/// Requests on `zwp_virtual_keyboard_v1`, its destruction apart
/// ([`VirtualKeyboardDispatch::virtual_keyboard_destroyed`]).
#[derive(Debug)]
pub enum VirtualKeyboardRequest {
    /// The keymap its keys are read with from now on.
    Keymap {
        /// Raw wire value of `wl_keyboard.keymap_format`, validated by the module: 0 is none, 1 is
        /// XKB's text.
        format: u32,
        /// The file that holds it.
        file: OwnedFd,
        /// How many of its bytes.
        size: u32,
    },
    /// A key pressed or released.
    Key {
        /// The key, as Linux numbers it.
        key: u32,
        /// Whether it is pressed.
        pressed: bool,
    },
    /// The modifiers and the group in effect.
    Modifiers {
        /// The modifiers held.
        depressed: u32,
        /// Those that the next key uses up.
        latched: u32,
        /// Those locked.
        locked: u32,
        /// The group.
        group: u32,
    },
}

/// Requests on `zwlr_virtual_pointer_manager_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VirtualPointerManagerRequest {
    /// Create a virtual pointer on the seat.
    Create {
        /// The new object.
        id: NewObject<VirtualPointerInterface>,
        /// The output that its absolute motions span; all of the seat's by default.
        output: Option<ObjectId>,
    },
}

/// Requests on `zwlr_virtual_pointer_v1`, its destruction apart
/// ([`VirtualPointerDispatch::virtual_pointer_destroyed`]). Axes and sources are raw wire values,
/// validated by the module.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VirtualPointerRequest {
    /// Moves by this much, in logical units.
    Motion {
        /// To the right.
        dx: f64,
        /// Down.
        dy: f64,
    },
    /// Moves to this fraction of what its absolute motions span.
    MotionAbsolute {
        /// From the left edge, in `x_extent`ths of the width.
        x: u32,
        /// From the top edge, in `y_extent`ths of the height.
        y: u32,
        /// The width, in the client's own units.
        x_extent: u32,
        /// The height, in the client's own units.
        y_extent: u32,
    },
    /// A button pressed or released.
    Button {
        /// The button, as Linux numbers it.
        button: u32,
        /// Whether it is pressed.
        pressed: bool,
    },
    /// Scrolls this far.
    Axis {
        /// Which way.
        axis: u32,
        /// How far.
        value: f64,
    },
    /// The events before it belong together.
    Frame,
    /// What scrolls.
    AxisSource {
        /// The source.
        source: u32,
    },
    /// The scroll ended.
    AxisStop {
        /// Which way.
        axis: u32,
    },
    /// A wheel turned by whole steps.
    AxisDiscrete {
        /// Which way.
        axis: u32,
        /// How far.
        value: f64,
        /// How many steps.
        steps: i32,
    },
}

/// Small dispatch trait for `virtual-keyboard-unstable-v1`, implemented by the core.
pub trait VirtualKeyboardDispatch {
    /// Handles a request on the manager.
    fn virtual_keyboard_manager_request(
        &mut self,
        object: &ObjectHandle,
        request: VirtualKeyboardManagerRequest,
    );

    /// Handles a request on a virtual keyboard.
    fn virtual_keyboard_request(&mut self, object: &ObjectHandle, request: VirtualKeyboardRequest);

    /// Called when a virtual keyboard is destroyed, by its request or as its client goes.
    fn virtual_keyboard_destroyed(&mut self, object: &ObjectId);
}

/// Small dispatch trait for `wlr-virtual-pointer-unstable-v1`, implemented by the core.
pub trait VirtualPointerDispatch {
    /// Handles a request on the manager, its destruction apart, which changes nothing.
    fn virtual_pointer_manager_request(
        &mut self,
        object: &ObjectHandle,
        request: VirtualPointerManagerRequest,
    );

    /// Handles a request on a virtual pointer.
    fn virtual_pointer_request(&mut self, object: &ObjectHandle, request: VirtualPointerRequest);

    /// Called when a virtual pointer is destroyed, by its request or as its client goes.
    fn virtual_pointer_destroyed(&mut self, object: &ObjectId);
}
