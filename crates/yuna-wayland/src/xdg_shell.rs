//! `xdg-shell` (version 7): requests, events, errors and the small dispatch trait implemented by the
//! core.

use crate::{NewObject, ObjectHandle, ObjectId, ProtocolError, Serial};

/// The version of `xdg_wm_base` Yuna offers.
pub const VERSION: u32 = 7;

/// The Wayland surface role name of a window.
pub const TOPLEVEL_ROLE: &str = "xdg_toplevel";

/// The Wayland surface role name of a popup.
pub const POPUP_ROLE: &str = "xdg_popup";

/// The `xdg_toplevel` version whose configures may say `suspended`.
pub const SUSPENDED_SINCE: u32 = 6;

/// Marker type for a newly created `xdg_positioner`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PositionerInterface;

/// Marker type for a newly created `xdg_surface`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XdgSurfaceInterface;

/// Marker type for a newly created `xdg_toplevel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToplevelInterface;

/// Marker type for a newly created `xdg_popup`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PopupInterface;

/// Protocol errors on `xdg_wm_base`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum WmBaseError {
    /// The `wl_surface` has another role, or an `xdg_surface` already.
    Role = 0,
    /// The `xdg_wm_base` was destroyed before the `xdg_surface`s made from it.
    DefunctSurfaces = 1,
    /// A popup was destroyed, or asked a grab, that was not the topmost.
    NotTheTopmostPopup = 2,
    /// The `wl_surface` has a buffer attached or committed.
    InvalidSurfaceState = 4,
    /// The positioner has no size or no anchor rectangle.
    InvalidPositioner = 5,
}

impl WmBaseError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Protocol errors on `xdg_surface`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum XdgSurfaceError {
    /// It has no role object, or a popup without a parent was committed.
    NotConstructed = 1,
    /// It has a role object already.
    AlreadyConstructed = 2,
    /// It has a buffer before its client acknowledged a configure.
    UnconfiguredBuffer = 3,
    /// The serial acknowledged is of no configure sent, or of one acknowledged already.
    InvalidSerial = 4,
    /// The window geometry has no area.
    InvalidSize = 5,
    /// It was destroyed before its role object.
    DefunctRoleObject = 6,
}

impl XdgSurfaceError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Protocol errors on `xdg_toplevel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ToplevelError {
    /// The edge a resize was asked from is none that the protocol names.
    InvalidResizeEdge = 0,
    /// The parent is the window itself, or one that has it above.
    InvalidParent = 1,
    /// A minimum or maximum size is negative.
    InvalidSize = 2,
}

impl ToplevelError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Protocol errors on `xdg_popup`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum PopupError {
    /// The popup asked a grab once it showed.
    InvalidGrab = 0,
}

impl PopupError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Protocol errors on `xdg_positioner`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum PositionerError {
    /// A size, an anchor or a gravity out of what the protocol allows.
    InvalidInput = 0,
}

impl PositionerError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Requests on `xdg_wm_base`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WmBaseRequest {
    /// The client destroys its handle of the global.
    Destroy,
    /// Create a positioner.
    CreatePositioner {
        /// The newly created `xdg_positioner`.
        id: NewObject<PositionerInterface>,
    },
    /// Create the `xdg_surface` of a surface.
    GetXdgSurface {
        /// The newly created `xdg_surface`.
        id: NewObject<XdgSurfaceInterface>,
        /// Its `wl_surface`.
        surface: ObjectId,
    },
}

/// Requests on `xdg_positioner`, but `set_parent_size` and `set_parent_configure`: they say what the parent
/// is about to be, and the core knows it already, having asked it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PositionerRequest {
    /// The client destroys the positioner.
    Destroy,
    /// The popup's size.
    SetSize {
        /// In logical units.
        width: i32,
        /// In logical units.
        height: i32,
    },
    /// The rectangle of its parent's window geometry that the popup is anchored to.
    SetAnchorRect {
        /// From the geometry's left.
        x: i32,
        /// From its top.
        y: i32,
        /// In logical units.
        width: i32,
        /// In logical units.
        height: i32,
    },
    /// Where on that rectangle, by its number in the protocol.
    SetAnchor {
        /// `xdg_positioner.anchor`.
        anchor: u32,
    },
    /// Which way the popup goes from there, by its number in the protocol.
    SetGravity {
        /// `xdg_positioner.gravity`.
        gravity: u32,
    },
    /// What may be done to a popup that does not fit.
    SetConstraintAdjustment {
        /// The bits of `xdg_positioner.constraint_adjustment`.
        adjustment: u32,
    },
    /// How far the popup is put from its anchor.
    SetOffset {
        /// To the right.
        x: i32,
        /// Down.
        y: i32,
    },
    /// The popup is placed again as what decides its place changes.
    SetReactive,
}

/// Requests on `xdg_surface`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XdgSurfaceRequest {
    /// The client destroys the `xdg_surface`.
    Destroy,
    /// Make the surface a window.
    GetToplevel {
        /// The newly created `xdg_toplevel`.
        id: NewObject<ToplevelInterface>,
    },
    /// Make the surface a popup.
    GetPopup {
        /// The newly created `xdg_popup`.
        id: NewObject<PopupInterface>,
        /// The `xdg_surface` it opens from; none when another protocol gives it.
        parent: Option<ObjectId>,
        /// The `xdg_positioner` that places it.
        positioner: ObjectId,
    },
    /// The part of the surface that is the window.
    SetWindowGeometry {
        /// From the surface's left.
        x: i32,
        /// From its top.
        y: i32,
        /// In logical units.
        width: i32,
        /// In logical units.
        height: i32,
    },
    /// Acknowledge a configure by its serial.
    AckConfigure {
        /// The serial from `configure`.
        serial: Serial,
    },
}

/// Requests on `xdg_toplevel`, but the interactive ones, which Yuna does not serve yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToplevelRequest {
    /// The client destroys the window.
    Destroy,
    /// The window it belongs to.
    SetParent {
        /// Another `xdg_toplevel`; none for no parent.
        parent: Option<ObjectId>,
    },
    /// Its title.
    SetTitle {
        /// The title.
        title: String,
    },
    /// Its application's id.
    SetAppId {
        /// The id.
        app_id: String,
    },
    /// An interactive resize, whose edge alone is read.
    Resize {
        /// The bits of `xdg_toplevel.resize_edge`.
        edges: u32,
    },
    /// Its largest size; 0 on an axis for none.
    SetMaxSize {
        /// In logical units.
        width: i32,
        /// In logical units.
        height: i32,
    },
    /// Its smallest size; 0 on an axis for none.
    SetMinSize {
        /// In logical units.
        width: i32,
        /// In logical units.
        height: i32,
    },
    /// Maximise it, or not any more.
    SetMaximised(bool),
    /// Show it fullscreen, or not any more. The output that its client may name is not read.
    SetFullscreen(bool),
    /// Minimise it.
    SetMinimised,
}

/// Requests on `xdg_popup`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PopupRequest {
    /// The client destroys the popup.
    Destroy,
    /// Take an explicit grab. The seat named is the only one.
    Grab {
        /// The serial of the input that opens it.
        serial: Serial,
    },
    /// Place it again.
    Reposition {
        /// The `xdg_positioner` that places it.
        positioner: ObjectId,
        /// What the client reads the answer by.
        token: u32,
    },
}

/// The states of a window that its configure tells, but those that every window of Yuna's has: tiled on
/// its four edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ToplevelStates {
    /// It covers its output.
    pub fullscreen: bool,
    /// It is the window its seat works in.
    pub activated: bool,
    /// Nothing shows it. Said from [`SUSPENDED_SINCE`] on.
    pub suspended: bool,
}

/// The events that configure a window, the last its `xdg_surface.configure`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToplevelConfigure {
    /// Its `xdg_toplevel`.
    pub toplevel: ObjectId,
    /// Its `xdg_surface`.
    pub xdg_surface: ObjectId,
    /// The `zxdg_toplevel_decoration_v1` told, first, that the server decorates it; none when nothing is
    /// to tell it.
    pub decoration: Option<ObjectId>,
    /// Whether it is the first since the window was made or unmapped: it says the bounds, none, and what
    /// the window manager does.
    pub is_first: bool,
    /// The serial that the client acknowledges.
    pub serial: Serial,
    /// The size of its window geometry; 0 on an axis for what its client chooses.
    pub size: (i32, i32),
    /// Its states.
    pub states: ToplevelStates,
}

/// The events that configure a popup, the last its `xdg_surface.configure`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopupConfigure {
    /// Its `xdg_popup`.
    pub popup: ObjectId,
    /// Its `xdg_surface`.
    pub xdg_surface: ObjectId,
    /// The token of the `reposition` it answers.
    pub repositioned: Option<u32>,
    /// The serial that the client acknowledges.
    pub serial: Serial,
    /// Its corner, from its parent's window geometry.
    pub at: (i32, i32),
    /// Its size.
    pub size: (i32, i32),
}

/// Small dispatch trait for `xdg-shell`, implemented by the core.
///
/// Each request is validated by the protocol module and its resulting changes are applied before
/// the trait method returns, so that a `wl_display.sync` following the request observes them.
pub trait XdgShellDispatch {
    /// Handles a request on an `xdg_wm_base`.
    fn wm_base_request(&mut self, object: &ObjectHandle, request: WmBaseRequest);

    /// Handles a request on an `xdg_positioner`.
    fn positioner_request(&mut self, object: &ObjectHandle, request: PositionerRequest);

    /// Handles a request on an `xdg_surface`.
    fn xdg_surface_request(&mut self, object: &ObjectHandle, request: XdgSurfaceRequest);

    /// Handles a request on an `xdg_toplevel`.
    fn toplevel_request(&mut self, object: &ObjectHandle, request: ToplevelRequest);

    /// Handles a request on an `xdg_popup`.
    fn popup_request(&mut self, object: &ObjectHandle, request: PopupRequest);

    /// Called when an `xdg_positioner` is destroyed, by request or as its client left.
    fn positioner_destroyed(&mut self, object: &ObjectId);

    /// Called when an `xdg_surface` is destroyed, by request or as its client left.
    fn xdg_surface_destroyed(&mut self, object: &ObjectId);

    /// Called when an `xdg_toplevel` is destroyed, by request or as its client left.
    fn toplevel_destroyed(&mut self, object: &ObjectId);

    /// Called when an `xdg_popup` is destroyed, by request or as its client left.
    fn popup_destroyed(&mut self, object: &ObjectId);
}
