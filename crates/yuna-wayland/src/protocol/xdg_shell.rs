//! The messages of `xdg_shell`.
//!
//! Written by `crates/yuna-wayland-generator` from the protocol's official description: change the
//! generator, never this file.
//
// The description, whose words are repeated here:
//
// Copyright © 2008-2013 Kristian Høgsberg
// Copyright © 2013      Rafael Antognolli
// Copyright © 2013      Jasper St. Pierre
// Copyright © 2010-2013 Intel Corporation
// Copyright © 2015-2017 Samsung Electronics Co., Ltd
// Copyright © 2015-2017 Red Hat Inc.
//
// Permission is hereby granted, free of charge, to any person obtaining a
// copy of this software and associated documentation files (the "Software"),
// to deal in the Software without restriction, including without limitation
// the rights to use, copy, modify, merge, publish, distribute, sublicense,
// and/or sell copies of the Software, and to permit persons to whom the
// Software is furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice (including the next
// paragraph) shall be included in all copies or substantial portions of the
// Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.  IN NO EVENT SHALL
// THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
// FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
// DEALINGS IN THE SOFTWARE.

use crate::wire;

/// Every interface of the protocol, in its order.
pub static INTERFACES: [wire::Interface; 5] = [
    wire::Interface {
        name: "xdg_wm_base",
        version: 7,
        requests: &[
            wire::Message::destructor("destroy", 1, &[]),
            wire::Message::new(
                "create_positioner",
                1,
                &[wire::Kind::new_object(&INTERFACES[xdg_positioner::PLACE])],
            ),
            wire::Message::new(
                "get_xdg_surface",
                1,
                &[
                    wire::Kind::new_object(&INTERFACES[xdg_surface::PLACE]),
                    wire::Kind::object(
                        &super::wayland::INTERFACES[super::wayland::wl_surface::PLACE],
                    ),
                ],
            ),
            wire::Message::new("pong", 1, &[wire::Kind::Uint]),
        ],
        events: &[wire::Message::new("ping", 1, &[wire::Kind::Uint])],
    },
    wire::Interface {
        name: "xdg_positioner",
        version: 7,
        requests: &[
            wire::Message::destructor("destroy", 1, &[]),
            wire::Message::new("set_size", 1, &[wire::Kind::Int, wire::Kind::Int]),
            wire::Message::new(
                "set_anchor_rect",
                1,
                &[
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                ],
            ),
            wire::Message::new("set_anchor", 1, &[wire::Kind::Uint]),
            wire::Message::new("set_gravity", 1, &[wire::Kind::Uint]),
            wire::Message::new("set_constraint_adjustment", 1, &[wire::Kind::Uint]),
            wire::Message::new("set_offset", 1, &[wire::Kind::Int, wire::Kind::Int]),
            wire::Message::new("set_reactive", 3, &[]),
            wire::Message::new("set_parent_size", 3, &[wire::Kind::Int, wire::Kind::Int]),
            wire::Message::new("set_parent_configure", 3, &[wire::Kind::Uint]),
        ],
        events: &[],
    },
    wire::Interface {
        name: "xdg_surface",
        version: 7,
        requests: &[
            wire::Message::destructor("destroy", 1, &[]),
            wire::Message::new(
                "get_toplevel",
                1,
                &[wire::Kind::new_object(&INTERFACES[xdg_toplevel::PLACE])],
            ),
            wire::Message::new(
                "get_popup",
                1,
                &[
                    wire::Kind::new_object(&INTERFACES[xdg_popup::PLACE]),
                    wire::Kind::object_or_none(&INTERFACES[xdg_surface::PLACE]),
                    wire::Kind::object(&INTERFACES[xdg_positioner::PLACE]),
                ],
            ),
            wire::Message::new(
                "set_window_geometry",
                1,
                &[
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                ],
            ),
            wire::Message::new("ack_configure", 1, &[wire::Kind::Uint]),
        ],
        events: &[wire::Message::new("configure", 1, &[wire::Kind::Uint])],
    },
    wire::Interface {
        name: "xdg_toplevel",
        version: 7,
        requests: &[
            wire::Message::destructor("destroy", 1, &[]),
            wire::Message::new(
                "set_parent",
                1,
                &[wire::Kind::object_or_none(&INTERFACES[xdg_toplevel::PLACE])],
            ),
            wire::Message::new("set_title", 1, &[wire::Kind::Text { nullable: false }]),
            wire::Message::new("set_app_id", 1, &[wire::Kind::Text { nullable: false }]),
            wire::Message::new(
                "show_window_menu",
                1,
                &[
                    wire::Kind::object(&super::wayland::INTERFACES[super::wayland::wl_seat::PLACE]),
                    wire::Kind::Uint,
                    wire::Kind::Int,
                    wire::Kind::Int,
                ],
            ),
            wire::Message::new(
                "move",
                1,
                &[
                    wire::Kind::object(&super::wayland::INTERFACES[super::wayland::wl_seat::PLACE]),
                    wire::Kind::Uint,
                ],
            ),
            wire::Message::new(
                "resize",
                1,
                &[
                    wire::Kind::object(&super::wayland::INTERFACES[super::wayland::wl_seat::PLACE]),
                    wire::Kind::Uint,
                    wire::Kind::Uint,
                ],
            ),
            wire::Message::new("set_max_size", 1, &[wire::Kind::Int, wire::Kind::Int]),
            wire::Message::new("set_min_size", 1, &[wire::Kind::Int, wire::Kind::Int]),
            wire::Message::new("set_maximized", 1, &[]),
            wire::Message::new("unset_maximized", 1, &[]),
            wire::Message::new(
                "set_fullscreen",
                1,
                &[wire::Kind::object_or_none(
                    &super::wayland::INTERFACES[super::wayland::wl_output::PLACE],
                )],
            ),
            wire::Message::new("unset_fullscreen", 1, &[]),
            wire::Message::new("set_minimized", 1, &[]),
        ],
        events: &[
            wire::Message::new(
                "configure",
                1,
                &[wire::Kind::Int, wire::Kind::Int, wire::Kind::Array],
            ),
            wire::Message::new("close", 1, &[]),
            wire::Message::new("configure_bounds", 4, &[wire::Kind::Int, wire::Kind::Int]),
            wire::Message::new("wm_capabilities", 5, &[wire::Kind::Array]),
        ],
    },
    wire::Interface {
        name: "xdg_popup",
        version: 7,
        requests: &[
            wire::Message::destructor("destroy", 1, &[]),
            wire::Message::new(
                "grab",
                1,
                &[
                    wire::Kind::object(&super::wayland::INTERFACES[super::wayland::wl_seat::PLACE]),
                    wire::Kind::Uint,
                ],
            ),
            wire::Message::new(
                "reposition",
                3,
                &[
                    wire::Kind::object(&INTERFACES[xdg_positioner::PLACE]),
                    wire::Kind::Uint,
                ],
            ),
        ],
        events: &[
            wire::Message::new(
                "configure",
                1,
                &[
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                ],
            ),
            wire::Message::new("popup_done", 1, &[]),
            wire::Message::new("repositioned", 3, &[wire::Kind::Uint]),
        ],
    },
];

/// `xdg_wm_base`: create desktop-style surfaces
pub mod xdg_wm_base {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 0;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `xdg_wm_base`.
    #[derive(Debug)]
    pub enum Request {
        /// destroy xdg_wm_base
        ///
        /// It ends its object.
        Destroy,
        /// create a positioner object
        CreatePositioner {
            /// Its `id`.
            ///
            /// A new [`xdg_positioner`](super::xdg_positioner).
            id: wire::ObjectId,
        },
        /// create a shell surface from a surface
        GetXdgSurface {
            /// Its `id`.
            ///
            /// A new [`xdg_surface`](super::xdg_surface).
            id: wire::ObjectId,
            /// Its `surface`.
            ///
            /// A [`wl_surface`](super::super::wayland::wl_surface).
            surface: wire::ObjectId,
        },
        /// respond to a ping event
        Pong {
            /// serial of the ping event
            serial: u32,
        },
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::Destroy,
                1 => Self::CreatePositioner {
                    id: values.new_object()?,
                },
                2 => Self::GetXdgSurface {
                    id: values.new_object()?,
                    surface: values.object()?,
                },
                3 => Self::Pong {
                    serial: values.uint()?,
                },
                _ => return None,
            })
        }
    }

    /// What a `xdg_wm_base` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event {
        /// check if the client is alive
        Ping {
            /// pass this to the pong request
            serial: u32,
        },
    }

    impl wire::TypedEvent for Event {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::Ping { serial } => send_as(0, &[wire::Argument::Uint(serial)]),
            }
        }
    }

    /// `error`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Error {
        /// given wl_surface has another role
        Role = 0,
        /// xdg_wm_base was destroyed before children
        DefunctSurfaces = 1,
        /// the client tried to map or destroy a non-topmost popup
        NotTheTopmostPopup = 2,
        /// the client specified an invalid popup parent surface
        InvalidPopupParent = 3,
        /// the client provided an invalid surface state
        InvalidSurfaceState = 4,
        /// the client provided an invalid positioner
        InvalidPositioner = 5,
        /// the client didn’t respond to a ping event in time
        Unresponsive = 6,
    }

    impl Error {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::Role,
                (1, _) => Self::DefunctSurfaces,
                (2, _) => Self::NotTheTopmostPopup,
                (3, _) => Self::InvalidPopupParent,
                (4, _) => Self::InvalidSurfaceState,
                (5, _) => Self::InvalidPositioner,
                (6, _) => Self::Unresponsive,
                _ => return Err(raw),
            })
        }
    }
}

/// `xdg_positioner`: child surface positioner
pub mod xdg_positioner {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 1;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `xdg_positioner`.
    #[derive(Debug)]
    pub enum Request {
        /// destroy the xdg_positioner object
        ///
        /// It ends its object.
        Destroy,
        /// set the size of the to-be positioned rectangle
        SetSize {
            /// width of positioned rectangle
            width: i32,
            /// height of positioned rectangle
            height: i32,
        },
        /// set the anchor rectangle within the parent surface
        SetAnchorRect {
            /// x position of anchor rectangle
            x: i32,
            /// y position of anchor rectangle
            y: i32,
            /// width of anchor rectangle
            width: i32,
            /// height of anchor rectangle
            height: i32,
        },
        /// set anchor rectangle anchor
        SetAnchor {
            /// anchor point
            ///
            /// One of [`xdg_positioner.anchor`](super::xdg_positioner::Anchor).
            anchor: u32,
        },
        /// set child surface gravity
        SetGravity {
            /// gravity direction
            ///
            /// One of [`xdg_positioner.gravity`](super::xdg_positioner::Gravity).
            gravity: u32,
        },
        /// set the adjustment to be done when constrained
        SetConstraintAdjustment {
            /// bit mask of constraint adjustments
            ///
            /// One of [`xdg_positioner.constraint_adjustment`](super::xdg_positioner::ConstraintAdjustment).
            constraint_adjustment: u32,
        },
        /// set surface position offset
        SetOffset {
            /// surface position x offset
            x: i32,
            /// surface position y offset
            y: i32,
        },
        /// continuously reconstrain the surface
        ///
        /// Since version 3.
        SetReactive,
        /// set parent size
        ///
        /// Since version 3.
        SetParentSize {
            /// future window geometry width of parent
            parent_width: i32,
            /// future window geometry height of parent
            parent_height: i32,
        },
        /// set parent configure this is a response to
        ///
        /// Since version 3.
        SetParentConfigure {
            /// serial of parent configure event
            serial: u32,
        },
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::Destroy,
                1 => Self::SetSize {
                    width: values.int()?,
                    height: values.int()?,
                },
                2 => Self::SetAnchorRect {
                    x: values.int()?,
                    y: values.int()?,
                    width: values.int()?,
                    height: values.int()?,
                },
                3 => Self::SetAnchor {
                    anchor: values.uint()?,
                },
                4 => Self::SetGravity {
                    gravity: values.uint()?,
                },
                5 => Self::SetConstraintAdjustment {
                    constraint_adjustment: values.uint()?,
                },
                6 => Self::SetOffset {
                    x: values.int()?,
                    y: values.int()?,
                },
                7 => Self::SetReactive,
                8 => Self::SetParentSize {
                    parent_width: values.int()?,
                    parent_height: values.int()?,
                },
                9 => Self::SetParentConfigure {
                    serial: values.uint()?,
                },
                _ => return None,
            })
        }
    }

    /// `error`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Error {
        /// invalid input provided
        InvalidInput = 0,
    }

    impl Error {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::InvalidInput,
                _ => return Err(raw),
            })
        }
    }

    /// `anchor`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Anchor {
        /// `none`.
        None = 0,
        /// `top`.
        Top = 1,
        /// `bottom`.
        Bottom = 2,
        /// `left`.
        Left = 3,
        /// `right`.
        Right = 4,
        /// `top_left`.
        TopLeft = 5,
        /// `bottom_left`.
        BottomLeft = 6,
        /// `top_right`.
        TopRight = 7,
        /// `bottom_right`.
        BottomRight = 8,
    }

    impl Anchor {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::None,
                (1, _) => Self::Top,
                (2, _) => Self::Bottom,
                (3, _) => Self::Left,
                (4, _) => Self::Right,
                (5, _) => Self::TopLeft,
                (6, _) => Self::BottomLeft,
                (7, _) => Self::TopRight,
                (8, _) => Self::BottomRight,
                _ => return Err(raw),
            })
        }
    }

    /// `gravity`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Gravity {
        /// `none`.
        None = 0,
        /// `top`.
        Top = 1,
        /// `bottom`.
        Bottom = 2,
        /// `left`.
        Left = 3,
        /// `right`.
        Right = 4,
        /// `top_left`.
        TopLeft = 5,
        /// `bottom_left`.
        BottomLeft = 6,
        /// `top_right`.
        TopRight = 7,
        /// `bottom_right`.
        BottomRight = 8,
    }

    impl Gravity {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::None,
                (1, _) => Self::Top,
                (2, _) => Self::Bottom,
                (3, _) => Self::Left,
                (4, _) => Self::Right,
                (5, _) => Self::TopLeft,
                (6, _) => Self::BottomLeft,
                (7, _) => Self::TopRight,
                (8, _) => Self::BottomRight,
                _ => return Err(raw),
            })
        }
    }

    /// constraint adjustments
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct ConstraintAdjustment(u32);

    impl ConstraintAdjustment {
        /// don't move the child surface when constrained
        pub const NONE: Self = Self(0);
        /// move along the x axis until unconstrained
        pub const SLIDE_X: Self = Self(1);
        /// move along the y axis until unconstrained
        pub const SLIDE_Y: Self = Self(2);
        /// invert the anchor and gravity on the x axis
        pub const FLIP_X: Self = Self(4);
        /// invert the anchor and gravity on the y axis
        pub const FLIP_Y: Self = Self(8);
        /// horizontally resize the surface
        pub const RESIZE_X: Self = Self(16);
        /// vertically resize the surface
        pub const RESIZE_Y: Self = Self(32);

        /// The meanings of `raw` for an object of this version. `raw` itself if a part of it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            if wire::is_known(raw, version, &[(1, 0x3f)]) {
                Ok(Self(raw))
            } else {
                Err(raw)
            }
        }

        /// The number that goes on the wire.
        pub const fn to_wire(self) -> u32 {
            self.0
        }

        /// Whether every meaning of `other` is among these.
        pub const fn contains(self, other: Self) -> bool {
            self.0 & other.0 == other.0
        }

        /// These meanings and those of `other`.
        pub const fn with(self, other: Self) -> Self {
            Self(self.0 | other.0)
        }
    }
}

/// `xdg_surface`: desktop user interface surface base interface
pub mod xdg_surface {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 2;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `xdg_surface`.
    #[derive(Debug)]
    pub enum Request {
        /// destroy the xdg_surface
        ///
        /// It ends its object.
        Destroy,
        /// assign the xdg_toplevel surface role
        GetToplevel {
            /// Its `id`.
            ///
            /// A new [`xdg_toplevel`](super::xdg_toplevel).
            id: wire::ObjectId,
        },
        /// assign the xdg_popup surface role
        GetPopup {
            /// Its `id`.
            ///
            /// A new [`xdg_popup`](super::xdg_popup).
            id: wire::ObjectId,
            /// parent surface for this popup
            ///
            /// A [`xdg_surface`](super::xdg_surface).
            parent: Option<wire::ObjectId>,
            /// positioner for this popup
            ///
            /// A [`xdg_positioner`](super::xdg_positioner).
            positioner: wire::ObjectId,
        },
        /// set the new window geometry
        SetWindowGeometry {
            /// x coordinate of the top-left corner of the window inside this surface
            x: i32,
            /// y coordinate of the top-left corner of the window inside this surface
            y: i32,
            /// width of the window
            width: i32,
            /// height of the window
            height: i32,
        },
        /// ack a configure event
        AckConfigure {
            /// the serial from the configure event
            serial: u32,
        },
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::Destroy,
                1 => Self::GetToplevel {
                    id: values.new_object()?,
                },
                2 => Self::GetPopup {
                    id: values.new_object()?,
                    parent: values.object_or_none()?,
                    positioner: values.object()?,
                },
                3 => Self::SetWindowGeometry {
                    x: values.int()?,
                    y: values.int()?,
                    width: values.int()?,
                    height: values.int()?,
                },
                4 => Self::AckConfigure {
                    serial: values.uint()?,
                },
                _ => return None,
            })
        }
    }

    /// What a `xdg_surface` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event {
        /// suggest a surface change
        Configure {
            /// serial of the configure event
            serial: u32,
        },
    }

    impl wire::TypedEvent for Event {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::Configure { serial } => send_as(0, &[wire::Argument::Uint(serial)]),
            }
        }
    }

    /// `error`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Error {
        /// Surface was not fully constructed
        NotConstructed = 1,
        /// Surface was already constructed
        AlreadyConstructed = 2,
        /// Attaching a buffer to an unconfigured surface
        UnconfiguredBuffer = 3,
        /// Invalid serial number when acking a configure event
        InvalidSerial = 4,
        /// Width or height was zero or negative
        InvalidSize = 5,
        /// Surface was destroyed before its role object
        DefunctRoleObject = 6,
    }

    impl Error {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (1, _) => Self::NotConstructed,
                (2, _) => Self::AlreadyConstructed,
                (3, _) => Self::UnconfiguredBuffer,
                (4, _) => Self::InvalidSerial,
                (5, _) => Self::InvalidSize,
                (6, _) => Self::DefunctRoleObject,
                _ => return Err(raw),
            })
        }
    }
}

/// `xdg_toplevel`: toplevel surface
pub mod xdg_toplevel {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 3;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `xdg_toplevel`.
    #[derive(Debug)]
    pub enum Request<'a> {
        /// destroy the xdg_toplevel
        ///
        /// It ends its object.
        Destroy,
        /// set the parent of this surface
        SetParent {
            /// parent surface for this surface
            ///
            /// A [`xdg_toplevel`](super::xdg_toplevel).
            parent: Option<wire::ObjectId>,
        },
        /// set surface title
        SetTitle {
            /// title of the surface
            title: &'a [u8],
        },
        /// set application ID
        SetAppId {
            /// application identifier surface belongs to
            app_id: &'a [u8],
        },
        /// show the window menu
        ShowWindowMenu {
            /// the wl_seat of the user event
            ///
            /// A [`wl_seat`](super::super::wayland::wl_seat).
            seat: wire::ObjectId,
            /// the serial of the user event
            serial: u32,
            /// the x position to pop up the window menu at
            x: i32,
            /// the y position to pop up the window menu at
            y: i32,
        },
        /// start an interactive move
        Move {
            /// the wl_seat of the user event
            ///
            /// A [`wl_seat`](super::super::wayland::wl_seat).
            seat: wire::ObjectId,
            /// the serial of the user event
            serial: u32,
        },
        /// start an interactive resize
        Resize {
            /// the wl_seat of the user event
            ///
            /// A [`wl_seat`](super::super::wayland::wl_seat).
            seat: wire::ObjectId,
            /// the serial of the user event
            serial: u32,
            /// which edge or corner is being dragged
            ///
            /// One of [`xdg_toplevel.resize_edge`](super::xdg_toplevel::ResizeEdge).
            edges: u32,
        },
        /// set the maximum size
        SetMaxSize {
            /// maximum width of the window
            width: i32,
            /// maximum height of the window
            height: i32,
        },
        /// set the minimum size
        SetMinSize {
            /// minimum width of the window
            width: i32,
            /// minimum height of the window
            height: i32,
        },
        /// maximize the window
        SetMaximized,
        /// unmaximize the window
        UnsetMaximized,
        /// set the window as fullscreen on an output
        SetFullscreen {
            /// preferred output to place surface on
            ///
            /// A [`wl_output`](super::super::wayland::wl_output).
            output: Option<wire::ObjectId>,
        },
        /// unset the window as fullscreen
        UnsetFullscreen,
        /// set the window as minimized
        SetMinimized,
    }

    impl<'a> wire::TypedRequest<'a> for Request<'a> {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::Destroy,
                1 => Self::SetParent {
                    parent: values.object_or_none()?,
                },
                2 => Self::SetTitle {
                    title: values.text()?,
                },
                3 => Self::SetAppId {
                    app_id: values.text()?,
                },
                4 => Self::ShowWindowMenu {
                    seat: values.object()?,
                    serial: values.uint()?,
                    x: values.int()?,
                    y: values.int()?,
                },
                5 => Self::Move {
                    seat: values.object()?,
                    serial: values.uint()?,
                },
                6 => Self::Resize {
                    seat: values.object()?,
                    serial: values.uint()?,
                    edges: values.uint()?,
                },
                7 => Self::SetMaxSize {
                    width: values.int()?,
                    height: values.int()?,
                },
                8 => Self::SetMinSize {
                    width: values.int()?,
                    height: values.int()?,
                },
                9 => Self::SetMaximized,
                10 => Self::UnsetMaximized,
                11 => Self::SetFullscreen {
                    output: values.object_or_none()?,
                },
                12 => Self::UnsetFullscreen,
                13 => Self::SetMinimized,
                _ => return None,
            })
        }
    }

    /// What a `xdg_toplevel` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event<'a> {
        /// suggest a surface change
        Configure {
            /// suggested width of window
            width: i32,
            /// suggested height of window
            height: i32,
            /// suggested states of the window
            states: &'a [u8],
        },
        /// surface wants to be closed
        Close,
        /// recommended window geometry bounds
        ///
        /// Since version 4.
        ConfigureBounds {
            /// suggested maximum width of surface
            width: i32,
            /// suggested maximum height of surface
            height: i32,
        },
        /// compositor capabilities
        ///
        /// Since version 5.
        WmCapabilities {
            /// array of 32-bit capabilities
            capabilities: &'a [u8],
        },
    }

    impl wire::TypedEvent for Event<'_> {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::Configure {
                    width,
                    height,
                    states,
                } => send_as(
                    0,
                    &[
                        wire::Argument::Int(width),
                        wire::Argument::Int(height),
                        wire::Argument::Array(states),
                    ],
                ),
                Self::Close => send_as(1, &[]),
                Self::ConfigureBounds { width, height } => send_as(
                    2,
                    &[wire::Argument::Int(width), wire::Argument::Int(height)],
                ),
                Self::WmCapabilities { capabilities } => {
                    send_as(3, &[wire::Argument::Array(capabilities)])
                }
            }
        }
    }

    /// `error`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Error {
        /// provided value is not a valid variant of the resize_edge enum
        InvalidResizeEdge = 0,
        /// invalid parent toplevel
        InvalidParent = 1,
        /// client provided an invalid min or max size
        InvalidSize = 2,
    }

    impl Error {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::InvalidResizeEdge,
                (1, _) => Self::InvalidParent,
                (2, _) => Self::InvalidSize,
                _ => return Err(raw),
            })
        }
    }

    /// edge values for resizing
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum ResizeEdge {
        /// `none`.
        None = 0,
        /// `top`.
        Top = 1,
        /// `bottom`.
        Bottom = 2,
        /// `left`.
        Left = 4,
        /// `top_left`.
        TopLeft = 5,
        /// `bottom_left`.
        BottomLeft = 6,
        /// `right`.
        Right = 8,
        /// `top_right`.
        TopRight = 9,
        /// `bottom_right`.
        BottomRight = 10,
    }

    impl ResizeEdge {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::None,
                (1, _) => Self::Top,
                (2, _) => Self::Bottom,
                (4, _) => Self::Left,
                (5, _) => Self::TopLeft,
                (6, _) => Self::BottomLeft,
                (8, _) => Self::Right,
                (9, _) => Self::TopRight,
                (10, _) => Self::BottomRight,
                _ => return Err(raw),
            })
        }
    }

    /// types of state on the surface
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum State {
        /// the surface is maximized
        Maximized = 1,
        /// the surface is fullscreen
        Fullscreen = 2,
        /// the surface is being resized
        Resizing = 3,
        /// the surface is now activated
        Activated = 4,
        /// the surface’s left edge is tiled
        ///
        /// Since version 2.
        TiledLeft = 5,
        /// the surface’s right edge is tiled
        ///
        /// Since version 2.
        TiledRight = 6,
        /// the surface’s top edge is tiled
        ///
        /// Since version 2.
        TiledTop = 7,
        /// the surface’s bottom edge is tiled
        ///
        /// Since version 2.
        TiledBottom = 8,
        /// surface repaint is suspended
        ///
        /// Since version 6.
        Suspended = 9,
        /// the surface’s left edge is constrained
        ///
        /// Since version 7.
        ConstrainedLeft = 10,
        /// the surface’s right edge is constrained
        ///
        /// Since version 7.
        ConstrainedRight = 11,
        /// the surface’s top edge is constrained
        ///
        /// Since version 7.
        ConstrainedTop = 12,
        /// the surface’s bottom edge is constrained
        ///
        /// Since version 7.
        ConstrainedBottom = 13,
    }

    impl State {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (1, _) => Self::Maximized,
                (2, _) => Self::Fullscreen,
                (3, _) => Self::Resizing,
                (4, _) => Self::Activated,
                (5, 2..) => Self::TiledLeft,
                (6, 2..) => Self::TiledRight,
                (7, 2..) => Self::TiledTop,
                (8, 2..) => Self::TiledBottom,
                (9, 6..) => Self::Suspended,
                (10, 7..) => Self::ConstrainedLeft,
                (11, 7..) => Self::ConstrainedRight,
                (12, 7..) => Self::ConstrainedTop,
                (13, 7..) => Self::ConstrainedBottom,
                _ => return Err(raw),
            })
        }
    }

    /// `wm_capabilities`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum WmCapabilities {
        /// show_window_menu is available
        WindowMenu = 1,
        /// set_maximized and unset_maximized are available
        Maximize = 2,
        /// set_fullscreen and unset_fullscreen are available
        Fullscreen = 3,
        /// set_minimized is available
        Minimize = 4,
    }

    impl WmCapabilities {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (1, _) => Self::WindowMenu,
                (2, _) => Self::Maximize,
                (3, _) => Self::Fullscreen,
                (4, _) => Self::Minimize,
                _ => return Err(raw),
            })
        }
    }
}

/// `xdg_popup`: short-lived, popup surfaces for menus
pub mod xdg_popup {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 4;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `xdg_popup`.
    #[derive(Debug)]
    pub enum Request {
        /// remove xdg_popup interface
        ///
        /// It ends its object.
        Destroy,
        /// make the popup take an explicit grab
        Grab {
            /// the wl_seat of the user event
            ///
            /// A [`wl_seat`](super::super::wayland::wl_seat).
            seat: wire::ObjectId,
            /// the serial of the user event
            serial: u32,
        },
        /// recalculate the popup's location
        ///
        /// Since version 3.
        Reposition {
            /// Its `positioner`.
            ///
            /// A [`xdg_positioner`](super::xdg_positioner).
            positioner: wire::ObjectId,
            /// reposition request token
            token: u32,
        },
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::Destroy,
                1 => Self::Grab {
                    seat: values.object()?,
                    serial: values.uint()?,
                },
                2 => Self::Reposition {
                    positioner: values.object()?,
                    token: values.uint()?,
                },
                _ => return None,
            })
        }
    }

    /// What a `xdg_popup` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event {
        /// configure the popup surface
        Configure {
            /// x position relative to parent surface window geometry
            x: i32,
            /// y position relative to parent surface window geometry
            y: i32,
            /// window geometry width
            width: i32,
            /// window geometry height
            height: i32,
        },
        /// popup interaction is done
        PopupDone,
        /// signal the completion of a repositioned request
        ///
        /// Since version 3.
        Repositioned {
            /// reposition request token
            token: u32,
        },
    }

    impl wire::TypedEvent for Event {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::Configure {
                    x,
                    y,
                    width,
                    height,
                } => send_as(
                    0,
                    &[
                        wire::Argument::Int(x),
                        wire::Argument::Int(y),
                        wire::Argument::Int(width),
                        wire::Argument::Int(height),
                    ],
                ),
                Self::PopupDone => send_as(1, &[]),
                Self::Repositioned { token } => send_as(2, &[wire::Argument::Uint(token)]),
            }
        }
    }

    /// `error`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Error {
        /// tried to grab after being mapped
        InvalidGrab = 0,
    }

    impl Error {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::InvalidGrab,
                _ => return Err(raw),
            })
        }
    }
}
