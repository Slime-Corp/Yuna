//! `wlr-layer-shell-unstable-v1` (version 5): requests, events, errors, value types and the small
//! dispatch trait implemented by the core.

use crate::{NewObject, ObjectHandle, ObjectId, ProtocolError, Serial};

/// The version of `zwlr_layer_shell_v1` Yuna offers.
pub const VERSION: u32 = 5;

/// The Wayland surface role name assigned to layer surfaces.
pub const SURFACE_ROLE: &str = "zwlr_layer_surface_v1";

/// Marker type for a newly created `zwlr_layer_surface_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerSurfaceInterface;

/// The z-order layer a layer surface belongs to, ordered bottom to top.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u32)]
pub enum Layer {
    /// Below everything else (wallpapers).
    Background = 0,
    /// Above background, below regular windows.
    Bottom = 1,
    /// Above regular windows, below fullscreen windows and overlay.
    Top = 2,
    /// Above everything else (launchers, OSDs, lock-like overlays).
    Overlay = 3,
}

impl Layer {
    /// All layers from bottom to top.
    pub const BOTTOM_TO_TOP: [Layer; 4] =
        [Layer::Background, Layer::Bottom, Layer::Top, Layer::Overlay];

    /// Parses a wire `uint` into a [`Layer`]; returns the raw value on an unknown layer.
    pub fn from_wire(raw: u32) -> Result<Layer, u32> {
        match raw {
            0 => Ok(Layer::Background),
            1 => Ok(Layer::Bottom),
            2 => Ok(Layer::Top),
            3 => Ok(Layer::Overlay),
            other => Err(other),
        }
    }
}

/// Bitfield of output edges a layer surface is anchored to (`zwlr_layer_surface_v1.anchor`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Anchor(u32);

impl Anchor {
    /// Anchored to no edge (centred on the output).
    pub const NONE: Anchor = Anchor(0);
    /// Anchored to the top edge.
    pub const TOP: Anchor = Anchor(1);
    /// Anchored to the bottom edge.
    pub const BOTTOM: Anchor = Anchor(2);
    /// Anchored to the left edge.
    pub const LEFT: Anchor = Anchor(4);
    /// Anchored to the right edge.
    pub const RIGHT: Anchor = Anchor(8);
    /// All four valid edge bits.
    const ALL_BITS: u32 = 1 | 2 | 4 | 8;

    /// Parses a wire bitfield; returns the raw value when unknown bits are set.
    pub fn from_wire(raw: u32) -> Result<Anchor, u32> {
        if raw & !Self::ALL_BITS != 0 {
            Err(raw)
        } else {
            Ok(Anchor(raw))
        }
    }

    /// Raw bitfield value.
    pub fn bits(self) -> u32 {
        self.0
    }

    /// Whether no edge is anchored.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Whether every bit in `other` is set in `self`.
    pub fn contains(self, other: Anchor) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Union of two anchor sets.
    pub const fn union(self, other: Anchor) -> Anchor {
        Anchor(self.0 | other.0)
    }

    /// Whether anchored to both left and right edges.
    pub fn anchored_horizontally(self) -> bool {
        self.contains(Anchor::LEFT.union(Anchor::RIGHT))
    }

    /// Whether anchored to both top and bottom edges.
    pub fn anchored_vertically(self) -> bool {
        self.contains(Anchor::TOP.union(Anchor::BOTTOM))
    }

    /// Whether `self` names exactly one edge (`TOP`, `BOTTOM`, `LEFT` or `RIGHT`).
    pub fn is_single_edge(self) -> bool {
        matches!(
            self,
            Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT
        )
    }
}

/// Margins from anchored edges, in logical units (`zwlr_layer_surface_v1.set_margin`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Margin {
    /// Distance from the top anchor edge.
    pub top: i32,
    /// Distance from the right anchor edge.
    pub right: i32,
    /// Distance from the bottom anchor edge.
    pub bottom: i32,
    /// Distance from the left anchor edge.
    pub left: i32,
}

/// How a layer surface accepts keyboard focus (`zwlr_layer_surface_v1.keyboard_interactivity`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u32)]
pub enum KeyboardInteractivity {
    /// Never receives keyboard focus.
    #[default]
    None = 0,
    /// Takes exclusive keyboard focus when mapped on the `top` or `overlay` layer.
    Exclusive = 1,
    /// Takes keyboard focus when clicked, and yields it on clicking elsewhere (version 4+).
    OnDemand = 2,
}

impl KeyboardInteractivity {
    /// Parses a wire `uint` for an object bound at `version`; returns the raw value when unknown or
    /// unavailable at `version`.
    pub fn from_wire(raw: u32, version: u32) -> Result<KeyboardInteractivity, u32> {
        match raw {
            0 => Ok(KeyboardInteractivity::None),
            1 => Ok(KeyboardInteractivity::Exclusive),
            2 if version >= 4 => Ok(KeyboardInteractivity::OnDemand),
            other => Err(other),
        }
    }
}

/// Protocol errors on `zwlr_layer_shell_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ShellError {
    /// The `wl_surface` already has another role.
    Role = 0,
    /// The `layer` argument is not a valid layer.
    InvalidLayer = 1,
    /// The `wl_surface` already has a buffer attached or committed.
    AlreadyConstructed = 2,
}

impl ShellError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Protocol errors on `zwlr_layer_surface_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum SurfaceError {
    /// The surface state at commit is invalid (for example, a buffer attached before initial
    /// configure).
    InvalidSurfaceState = 0,
    /// Size is 0 on an axis without opposite anchors.
    InvalidSize = 1,
    /// Anchor bitfield holds unknown bits.
    InvalidAnchor = 2,
    /// Keyboard interactivity value is invalid for the bound version.
    InvalidKeyboardInteractivity = 3,
    /// Exclusive edge is not a single edge or is not among the surface's anchors.
    InvalidExclusiveEdge = 4,
}

impl SurfaceError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Requests on `zwlr_layer_shell_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellRequest {
    /// Create a layer surface for `surface` on `output` (or the active output if `None`).
    GetLayerSurface {
        /// The newly created `zwlr_layer_surface_v1`.
        id: NewObject<LayerSurfaceInterface>,
        /// The `wl_surface` taking the layer-surface role.
        surface: ObjectId,
        /// The requested `wl_output`, or `None` to let the compositor choose.
        output: Option<ObjectId>,
        /// Raw wire layer value, validated by the protocol module.
        layer: u32,
        /// Client-provided purpose string.
        namespace: String,
    },
    /// Client destroys its `zwlr_layer_shell_v1` global handle (version 3+).
    Destroy,
}

/// Requests on `zwlr_layer_surface_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SurfaceRequest {
    /// Set desired logical size (`0` lets the compositor assign that axis when anchored on both
    /// opposite edges).
    SetSize {
        /// Desired width in logical units.
        width: u32,
        /// Desired height in logical units.
        height: u32,
    },
    /// Set the anchor bitfield (raw wire value, validated by the module).
    SetAnchor {
        /// Raw wire anchor bitfield.
        anchor: u32,
    },
    /// Set the exclusive zone (`> 0` reserves space, `0` avoids reserved space, `-1` ignores it).
    SetExclusiveZone {
        /// Exclusive zone in logical units.
        zone: i32,
    },
    /// Set margins from anchored edges, in logical units.
    SetMargin {
        /// Top margin.
        top: i32,
        /// Right margin.
        right: i32,
        /// Bottom margin.
        bottom: i32,
        /// Left margin.
        left: i32,
    },
    /// Set keyboard interactivity (raw wire value, validated by the module).
    SetKeyboardInteractivity {
        /// Raw wire interactivity enum value.
        interactivity: u32,
    },
    /// Attach an `xdg_popup` to this layer surface (out of scope in M2.21; comes with M2.13).
    GetPopup {
        /// The `xdg_popup` object id.
        popup: ObjectId,
    },
    /// Acknowledge a `configure` event by serial.
    AckConfigure {
        /// The serial from `configure`.
        serial: Serial,
    },
    /// Client destroys the `zwlr_layer_surface_v1`.
    Destroy,
    /// Change the surface's layer (version 2+, raw wire value).
    SetLayer {
        /// Raw wire layer value.
        layer: u32,
    },
    /// Set the edge to apply a positive exclusive zone to (version 5+, raw wire value).
    SetExclusiveEdge {
        /// Raw wire edge bitfield (`0` to clear, or one edge bit).
        edge: u32,
    },
}

/// Events sent by the compositor on `zwlr_layer_surface_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceEvent {
    /// Suggests a size (in logical units; `0` means the client decides) with a configure serial.
    Configure {
        /// Serial the client acknowledges with `ack_configure`.
        serial: Serial,
        /// Suggested width in logical units.
        width: u32,
        /// Suggested height in logical units.
        height: u32,
    },
    /// Tells the client the surface will no longer be shown and should be destroyed.
    Closed,
}

/// Small dispatch trait for `wlr-layer-shell-unstable-v1`, implemented by the core.
///
/// Each request is validated by the protocol module and its resulting changes are applied before
/// the trait method returns, so that a `wl_display.sync` following the request observes them.
pub trait LayerShellDispatch {
    /// Handles a request on a `zwlr_layer_shell_v1` global instance.
    fn layer_shell_request(&mut self, object: &ObjectHandle, request: ShellRequest);

    /// Handles a request on a `zwlr_layer_surface_v1` object.
    fn layer_surface_request(&mut self, object: &ObjectHandle, request: SurfaceRequest);

    /// Called when a `zwlr_layer_surface_v1` object is destroyed (by request or client disconnect).
    fn layer_surface_destroyed(&mut self, object: &ObjectId);
}
