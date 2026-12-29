//! The messages of `wayland`.
//!
//! Written by `crates/yuna-wayland-generator` from the protocol's official description: change the
//! generator, never this file.
//
// The description, whose words are repeated here:
//
// Copyright © 2008-2011 Kristian Høgsberg
// Copyright © 2010-2011 Intel Corporation
// Copyright © 2012-2013 Collabora, Ltd.
//
// Permission is hereby granted, free of charge, to any person
// obtaining a copy of this software and associated documentation files
// (the "Software"), to deal in the Software without restriction,
// including without limitation the rights to use, copy, modify, merge,
// publish, distribute, sublicense, and/or sell copies of the Software,
// and to permit persons to whom the Software is furnished to do so,
// subject to the following conditions:
//
// The above copyright notice and this permission notice (including the
// next paragraph) shall be included in all copies or substantial
// portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
// EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
// MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
// NONINFRINGEMENT.  IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS
// BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN
// ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
// CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

use crate::wire;

/// Every interface of the protocol, in its order.
pub static INTERFACES: [wire::Interface; 23] = [
    wire::Interface {
        name: "wl_display",
        version: 1,
        requests: &[
            wire::Message::new(
                "sync",
                1,
                &[wire::Kind::new_object(&INTERFACES[wl_callback::PLACE])],
            ),
            wire::Message::new(
                "get_registry",
                1,
                &[wire::Kind::new_object(&INTERFACES[wl_registry::PLACE])],
            ),
        ],
        events: &[
            wire::Message::new(
                "error",
                1,
                &[
                    wire::Kind::Object {
                        nullable: false,
                        interface: None,
                    },
                    wire::Kind::Uint,
                    wire::Kind::Text { nullable: false },
                ],
            ),
            wire::Message::new("delete_id", 1, &[wire::Kind::Uint]),
        ],
    },
    wire::Interface {
        name: "wl_registry",
        version: 1,
        requests: &[wire::Message::new(
            "bind",
            1,
            &[
                wire::Kind::Uint,
                wire::Kind::Text { nullable: false },
                wire::Kind::Uint,
                wire::Kind::NewObject { interface: None },
            ],
        )],
        events: &[
            wire::Message::new(
                "global",
                1,
                &[
                    wire::Kind::Uint,
                    wire::Kind::Text { nullable: false },
                    wire::Kind::Uint,
                ],
            ),
            wire::Message::new("global_remove", 1, &[wire::Kind::Uint]),
        ],
    },
    wire::Interface {
        name: "wl_callback",
        version: 1,
        requests: &[],
        events: &[wire::Message::destructor("done", 1, &[wire::Kind::Uint])],
    },
    wire::Interface {
        name: "wl_compositor",
        version: 7,
        requests: &[
            wire::Message::new(
                "create_surface",
                1,
                &[wire::Kind::new_object(&INTERFACES[wl_surface::PLACE])],
            ),
            wire::Message::new(
                "create_region",
                1,
                &[wire::Kind::new_object(&INTERFACES[wl_region::PLACE])],
            ),
            wire::Message::destructor("release", 7, &[]),
        ],
        events: &[],
    },
    wire::Interface {
        name: "wl_shm_pool",
        version: 3,
        requests: &[
            wire::Message::new(
                "create_buffer",
                1,
                &[
                    wire::Kind::new_object(&INTERFACES[wl_buffer::PLACE]),
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Uint,
                ],
            ),
            wire::Message::destructor("destroy", 1, &[]),
            wire::Message::new("resize", 1, &[wire::Kind::Int]),
        ],
        events: &[],
    },
    wire::Interface {
        name: "wl_shm",
        version: 3,
        requests: &[
            wire::Message::new(
                "create_pool",
                1,
                &[
                    wire::Kind::new_object(&INTERFACES[wl_shm_pool::PLACE]),
                    wire::Kind::Descriptor,
                    wire::Kind::Int,
                ],
            ),
            wire::Message::destructor("release", 2, &[]),
        ],
        events: &[wire::Message::new("format", 1, &[wire::Kind::Uint])],
    },
    wire::Interface {
        name: "wl_buffer",
        version: 1,
        requests: &[wire::Message::destructor("destroy", 1, &[])],
        events: &[wire::Message::new("release", 1, &[])],
    },
    wire::Interface {
        name: "wl_data_offer",
        version: 4,
        requests: &[
            wire::Message::new(
                "accept",
                1,
                &[wire::Kind::Uint, wire::Kind::Text { nullable: true }],
            ),
            wire::Message::new(
                "receive",
                1,
                &[wire::Kind::Text { nullable: false }, wire::Kind::Descriptor],
            ),
            wire::Message::destructor("destroy", 1, &[]),
            wire::Message::new("finish", 3, &[]),
            wire::Message::new("set_actions", 3, &[wire::Kind::Uint, wire::Kind::Uint]),
        ],
        events: &[
            wire::Message::new("offer", 1, &[wire::Kind::Text { nullable: false }]),
            wire::Message::new("source_actions", 3, &[wire::Kind::Uint]),
            wire::Message::new("action", 3, &[wire::Kind::Uint]),
        ],
    },
    wire::Interface {
        name: "wl_data_source",
        version: 4,
        requests: &[
            wire::Message::new("offer", 1, &[wire::Kind::Text { nullable: false }]),
            wire::Message::destructor("destroy", 1, &[]),
            wire::Message::new("set_actions", 3, &[wire::Kind::Uint]),
        ],
        events: &[
            wire::Message::new("target", 1, &[wire::Kind::Text { nullable: true }]),
            wire::Message::new(
                "send",
                1,
                &[wire::Kind::Text { nullable: false }, wire::Kind::Descriptor],
            ),
            wire::Message::new("cancelled", 1, &[]),
            wire::Message::new("dnd_drop_performed", 3, &[]),
            wire::Message::new("dnd_finished", 3, &[]),
            wire::Message::new("action", 3, &[wire::Kind::Uint]),
        ],
    },
    wire::Interface {
        name: "wl_data_device",
        version: 4,
        requests: &[
            wire::Message::new(
                "start_drag",
                1,
                &[
                    wire::Kind::object_or_none(&INTERFACES[wl_data_source::PLACE]),
                    wire::Kind::object(&INTERFACES[wl_surface::PLACE]),
                    wire::Kind::object_or_none(&INTERFACES[wl_surface::PLACE]),
                    wire::Kind::Uint,
                ],
            ),
            wire::Message::new(
                "set_selection",
                1,
                &[
                    wire::Kind::object_or_none(&INTERFACES[wl_data_source::PLACE]),
                    wire::Kind::Uint,
                ],
            ),
            wire::Message::destructor("release", 2, &[]),
        ],
        events: &[
            wire::Message::new(
                "data_offer",
                1,
                &[wire::Kind::new_object(&INTERFACES[wl_data_offer::PLACE])],
            ),
            wire::Message::new(
                "enter",
                1,
                &[
                    wire::Kind::Uint,
                    wire::Kind::object(&INTERFACES[wl_surface::PLACE]),
                    wire::Kind::Fixed,
                    wire::Kind::Fixed,
                    wire::Kind::object_or_none(&INTERFACES[wl_data_offer::PLACE]),
                ],
            ),
            wire::Message::new("leave", 1, &[]),
            wire::Message::new(
                "motion",
                1,
                &[wire::Kind::Uint, wire::Kind::Fixed, wire::Kind::Fixed],
            ),
            wire::Message::new("drop", 1, &[]),
            wire::Message::new(
                "selection",
                1,
                &[wire::Kind::object_or_none(
                    &INTERFACES[wl_data_offer::PLACE],
                )],
            ),
        ],
    },
    wire::Interface {
        name: "wl_data_device_manager",
        version: 4,
        requests: &[
            wire::Message::new(
                "create_data_source",
                1,
                &[wire::Kind::new_object(&INTERFACES[wl_data_source::PLACE])],
            ),
            wire::Message::new(
                "get_data_device",
                1,
                &[
                    wire::Kind::new_object(&INTERFACES[wl_data_device::PLACE]),
                    wire::Kind::object(&INTERFACES[wl_seat::PLACE]),
                ],
            ),
            wire::Message::destructor("release", 4, &[]),
        ],
        events: &[],
    },
    wire::Interface {
        name: "wl_shell",
        version: 1,
        requests: &[wire::Message::new(
            "get_shell_surface",
            1,
            &[
                wire::Kind::new_object(&INTERFACES[wl_shell_surface::PLACE]),
                wire::Kind::object(&INTERFACES[wl_surface::PLACE]),
            ],
        )],
        events: &[],
    },
    wire::Interface {
        name: "wl_shell_surface",
        version: 1,
        requests: &[
            wire::Message::new("pong", 1, &[wire::Kind::Uint]),
            wire::Message::new(
                "move",
                1,
                &[
                    wire::Kind::object(&INTERFACES[wl_seat::PLACE]),
                    wire::Kind::Uint,
                ],
            ),
            wire::Message::new(
                "resize",
                1,
                &[
                    wire::Kind::object(&INTERFACES[wl_seat::PLACE]),
                    wire::Kind::Uint,
                    wire::Kind::Uint,
                ],
            ),
            wire::Message::new("set_toplevel", 1, &[]),
            wire::Message::new(
                "set_transient",
                1,
                &[
                    wire::Kind::object(&INTERFACES[wl_surface::PLACE]),
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Uint,
                ],
            ),
            wire::Message::new(
                "set_fullscreen",
                1,
                &[
                    wire::Kind::Uint,
                    wire::Kind::Uint,
                    wire::Kind::object_or_none(&INTERFACES[wl_output::PLACE]),
                ],
            ),
            wire::Message::new(
                "set_popup",
                1,
                &[
                    wire::Kind::object(&INTERFACES[wl_seat::PLACE]),
                    wire::Kind::Uint,
                    wire::Kind::object(&INTERFACES[wl_surface::PLACE]),
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Uint,
                ],
            ),
            wire::Message::new(
                "set_maximized",
                1,
                &[wire::Kind::object_or_none(&INTERFACES[wl_output::PLACE])],
            ),
            wire::Message::new("set_title", 1, &[wire::Kind::Text { nullable: false }]),
            wire::Message::new("set_class", 1, &[wire::Kind::Text { nullable: false }]),
        ],
        events: &[
            wire::Message::new("ping", 1, &[wire::Kind::Uint]),
            wire::Message::new(
                "configure",
                1,
                &[wire::Kind::Uint, wire::Kind::Int, wire::Kind::Int],
            ),
            wire::Message::new("popup_done", 1, &[]),
        ],
    },
    wire::Interface {
        name: "wl_surface",
        version: 7,
        requests: &[
            wire::Message::destructor("destroy", 1, &[]),
            wire::Message::new(
                "attach",
                1,
                &[
                    wire::Kind::object_or_none(&INTERFACES[wl_buffer::PLACE]),
                    wire::Kind::Int,
                    wire::Kind::Int,
                ],
            ),
            wire::Message::new(
                "damage",
                1,
                &[
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                ],
            ),
            wire::Message::new(
                "frame",
                1,
                &[wire::Kind::new_object(&INTERFACES[wl_callback::PLACE])],
            ),
            wire::Message::new(
                "set_opaque_region",
                1,
                &[wire::Kind::object_or_none(&INTERFACES[wl_region::PLACE])],
            ),
            wire::Message::new(
                "set_input_region",
                1,
                &[wire::Kind::object_or_none(&INTERFACES[wl_region::PLACE])],
            ),
            wire::Message::new("commit", 1, &[]),
            wire::Message::new("set_buffer_transform", 2, &[wire::Kind::Int]),
            wire::Message::new("set_buffer_scale", 3, &[wire::Kind::Int]),
            wire::Message::new(
                "damage_buffer",
                4,
                &[
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                ],
            ),
            wire::Message::new("offset", 5, &[wire::Kind::Int, wire::Kind::Int]),
            wire::Message::new(
                "get_release",
                7,
                &[wire::Kind::new_object(&INTERFACES[wl_callback::PLACE])],
            ),
        ],
        events: &[
            wire::Message::new(
                "enter",
                1,
                &[wire::Kind::object(&INTERFACES[wl_output::PLACE])],
            ),
            wire::Message::new(
                "leave",
                1,
                &[wire::Kind::object(&INTERFACES[wl_output::PLACE])],
            ),
            wire::Message::new("preferred_buffer_scale", 6, &[wire::Kind::Int]),
            wire::Message::new("preferred_buffer_transform", 6, &[wire::Kind::Uint]),
        ],
    },
    wire::Interface {
        name: "wl_seat",
        version: 11,
        requests: &[
            wire::Message::new(
                "get_pointer",
                1,
                &[wire::Kind::new_object(&INTERFACES[wl_pointer::PLACE])],
            ),
            wire::Message::new(
                "get_keyboard",
                1,
                &[wire::Kind::new_object(&INTERFACES[wl_keyboard::PLACE])],
            ),
            wire::Message::new(
                "get_touch",
                1,
                &[wire::Kind::new_object(&INTERFACES[wl_touch::PLACE])],
            ),
            wire::Message::destructor("release", 5, &[]),
        ],
        events: &[
            wire::Message::new("capabilities", 1, &[wire::Kind::Uint]),
            wire::Message::new("name", 2, &[wire::Kind::Text { nullable: false }]),
        ],
    },
    wire::Interface {
        name: "wl_pointer",
        version: 11,
        requests: &[
            wire::Message::new(
                "set_cursor",
                1,
                &[
                    wire::Kind::Uint,
                    wire::Kind::object_or_none(&INTERFACES[wl_surface::PLACE]),
                    wire::Kind::Int,
                    wire::Kind::Int,
                ],
            ),
            wire::Message::destructor("release", 3, &[]),
        ],
        events: &[
            wire::Message::new(
                "enter",
                1,
                &[
                    wire::Kind::Uint,
                    wire::Kind::object(&INTERFACES[wl_surface::PLACE]),
                    wire::Kind::Fixed,
                    wire::Kind::Fixed,
                ],
            ),
            wire::Message::new(
                "leave",
                1,
                &[
                    wire::Kind::Uint,
                    wire::Kind::object(&INTERFACES[wl_surface::PLACE]),
                ],
            ),
            wire::Message::new(
                "motion",
                1,
                &[wire::Kind::Uint, wire::Kind::Fixed, wire::Kind::Fixed],
            ),
            wire::Message::new(
                "button",
                1,
                &[
                    wire::Kind::Uint,
                    wire::Kind::Uint,
                    wire::Kind::Uint,
                    wire::Kind::Uint,
                ],
            ),
            wire::Message::new(
                "axis",
                1,
                &[wire::Kind::Uint, wire::Kind::Uint, wire::Kind::Fixed],
            ),
            wire::Message::new("frame", 5, &[]),
            wire::Message::new("axis_source", 5, &[wire::Kind::Uint]),
            wire::Message::new("axis_stop", 5, &[wire::Kind::Uint, wire::Kind::Uint]),
            wire::Message::new("axis_discrete", 5, &[wire::Kind::Uint, wire::Kind::Int]),
            wire::Message::new("axis_value120", 8, &[wire::Kind::Uint, wire::Kind::Int]),
            wire::Message::new(
                "axis_relative_direction",
                9,
                &[wire::Kind::Uint, wire::Kind::Uint],
            ),
            wire::Message::new("warp", 11, &[wire::Kind::Fixed, wire::Kind::Fixed]),
        ],
    },
    wire::Interface {
        name: "wl_keyboard",
        version: 11,
        requests: &[wire::Message::destructor("release", 3, &[])],
        events: &[
            wire::Message::new(
                "keymap",
                1,
                &[wire::Kind::Uint, wire::Kind::Descriptor, wire::Kind::Uint],
            ),
            wire::Message::new(
                "enter",
                1,
                &[
                    wire::Kind::Uint,
                    wire::Kind::object(&INTERFACES[wl_surface::PLACE]),
                    wire::Kind::Array,
                ],
            ),
            wire::Message::new(
                "leave",
                1,
                &[
                    wire::Kind::Uint,
                    wire::Kind::object(&INTERFACES[wl_surface::PLACE]),
                ],
            ),
            wire::Message::new(
                "key",
                1,
                &[
                    wire::Kind::Uint,
                    wire::Kind::Uint,
                    wire::Kind::Uint,
                    wire::Kind::Uint,
                ],
            ),
            wire::Message::new(
                "modifiers",
                1,
                &[
                    wire::Kind::Uint,
                    wire::Kind::Uint,
                    wire::Kind::Uint,
                    wire::Kind::Uint,
                    wire::Kind::Uint,
                ],
            ),
            wire::Message::new("repeat_info", 4, &[wire::Kind::Int, wire::Kind::Int]),
        ],
    },
    wire::Interface {
        name: "wl_touch",
        version: 11,
        requests: &[wire::Message::destructor("release", 3, &[])],
        events: &[
            wire::Message::new(
                "down",
                1,
                &[
                    wire::Kind::Uint,
                    wire::Kind::Uint,
                    wire::Kind::object(&INTERFACES[wl_surface::PLACE]),
                    wire::Kind::Int,
                    wire::Kind::Fixed,
                    wire::Kind::Fixed,
                ],
            ),
            wire::Message::new(
                "up",
                1,
                &[wire::Kind::Uint, wire::Kind::Uint, wire::Kind::Int],
            ),
            wire::Message::new(
                "motion",
                1,
                &[
                    wire::Kind::Uint,
                    wire::Kind::Int,
                    wire::Kind::Fixed,
                    wire::Kind::Fixed,
                ],
            ),
            wire::Message::new("frame", 1, &[]),
            wire::Message::new("cancel", 1, &[]),
            wire::Message::new(
                "shape",
                6,
                &[wire::Kind::Int, wire::Kind::Fixed, wire::Kind::Fixed],
            ),
            wire::Message::new("orientation", 6, &[wire::Kind::Int, wire::Kind::Fixed]),
        ],
    },
    wire::Interface {
        name: "wl_output",
        version: 4,
        requests: &[wire::Message::destructor("release", 3, &[])],
        events: &[
            wire::Message::new(
                "geometry",
                1,
                &[
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Text { nullable: false },
                    wire::Kind::Text { nullable: false },
                    wire::Kind::Int,
                ],
            ),
            wire::Message::new(
                "mode",
                1,
                &[
                    wire::Kind::Uint,
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                ],
            ),
            wire::Message::new("done", 2, &[]),
            wire::Message::new("scale", 2, &[wire::Kind::Int]),
            wire::Message::new("name", 4, &[wire::Kind::Text { nullable: false }]),
            wire::Message::new("description", 4, &[wire::Kind::Text { nullable: false }]),
        ],
    },
    wire::Interface {
        name: "wl_region",
        version: 7,
        requests: &[
            wire::Message::destructor("destroy", 1, &[]),
            wire::Message::new(
                "add",
                1,
                &[
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                ],
            ),
            wire::Message::new(
                "subtract",
                1,
                &[
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                    wire::Kind::Int,
                ],
            ),
        ],
        events: &[],
    },
    wire::Interface {
        name: "wl_subcompositor",
        version: 1,
        requests: &[
            wire::Message::destructor("destroy", 1, &[]),
            wire::Message::new(
                "get_subsurface",
                1,
                &[
                    wire::Kind::new_object(&INTERFACES[wl_subsurface::PLACE]),
                    wire::Kind::object(&INTERFACES[wl_surface::PLACE]),
                    wire::Kind::object(&INTERFACES[wl_surface::PLACE]),
                ],
            ),
        ],
        events: &[],
    },
    wire::Interface {
        name: "wl_subsurface",
        version: 1,
        requests: &[
            wire::Message::destructor("destroy", 1, &[]),
            wire::Message::new("set_position", 1, &[wire::Kind::Int, wire::Kind::Int]),
            wire::Message::new(
                "place_above",
                1,
                &[wire::Kind::object(&INTERFACES[wl_surface::PLACE])],
            ),
            wire::Message::new(
                "place_below",
                1,
                &[wire::Kind::object(&INTERFACES[wl_surface::PLACE])],
            ),
            wire::Message::new("set_sync", 1, &[]),
            wire::Message::new("set_desync", 1, &[]),
        ],
        events: &[],
    },
    wire::Interface {
        name: "wl_fixes",
        version: 2,
        requests: &[
            wire::Message::destructor("destroy", 1, &[]),
            wire::Message::new(
                "destroy_registry",
                1,
                &[wire::Kind::object(&INTERFACES[wl_registry::PLACE])],
            ),
            wire::Message::new(
                "ack_global_remove",
                2,
                &[
                    wire::Kind::object(&INTERFACES[wl_registry::PLACE]),
                    wire::Kind::Uint,
                ],
            ),
        ],
        events: &[],
    },
];

/// `wl_display`: core global object
pub mod wl_display {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 0;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_display`.
    #[derive(Debug)]
    pub enum Request {
        /// asynchronous roundtrip
        Sync {
            /// callback object for the sync request
            ///
            /// A new [`wl_callback`](super::wl_callback).
            callback: wire::ObjectId,
        },
        /// get global registry object
        GetRegistry {
            /// global registry object
            ///
            /// A new [`wl_registry`](super::wl_registry).
            registry: wire::ObjectId,
        },
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::Sync {
                    callback: values.new_object()?,
                },
                1 => Self::GetRegistry {
                    registry: values.new_object()?,
                },
                _ => return None,
            })
        }
    }

    /// What a `wl_display` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event<'a> {
        /// fatal error event
        Error {
            /// object where the error occurred
            object_id: wire::ObjectId,
            /// error code
            code: u32,
            /// error description
            message: &'a [u8],
        },
        /// acknowledge object ID deletion
        DeleteId {
            /// deleted object ID
            id: u32,
        },
    }

    impl wire::TypedEvent for Event<'_> {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::Error {
                    object_id,
                    code,
                    message,
                } => send_as(
                    0,
                    &[
                        wire::Argument::Object(Some(object_id)),
                        wire::Argument::Uint(code),
                        wire::Argument::Text(Some(message)),
                    ],
                ),
                Self::DeleteId { id } => send_as(1, &[wire::Argument::Uint(id)]),
            }
        }
    }

    /// global error values
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Error {
        /// server couldn't find object
        InvalidObject = 0,
        /// method doesn't exist on the specified interface or malformed request
        InvalidMethod = 1,
        /// server is out of memory
        NoMemory = 2,
        /// implementation error in compositor
        Implementation = 3,
    }

    impl Error {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::InvalidObject,
                (1, _) => Self::InvalidMethod,
                (2, _) => Self::NoMemory,
                (3, _) => Self::Implementation,
                _ => return Err(raw),
            })
        }
    }
}

/// `wl_registry`: global registry object
pub mod wl_registry {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 1;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a `wl_registry` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event<'a> {
        /// announce global object
        Global {
            /// numeric name of the global object
            name: u32,
            /// interface implemented by the object
            interface: &'a [u8],
            /// interface version
            version: u32,
        },
        /// announce removal of global object
        GlobalRemove {
            /// numeric name of the global object
            name: u32,
        },
    }

    impl wire::TypedEvent for Event<'_> {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::Global {
                    name,
                    interface,
                    version,
                } => send_as(
                    0,
                    &[
                        wire::Argument::Uint(name),
                        wire::Argument::Text(Some(interface)),
                        wire::Argument::Uint(version),
                    ],
                ),
                Self::GlobalRemove { name } => send_as(1, &[wire::Argument::Uint(name)]),
            }
        }
    }
}

/// `wl_callback`: callback object
pub mod wl_callback {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 2;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a `wl_callback` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event {
        /// done event
        ///
        /// It ends its object.
        Done {
            /// request-specific data for the callback
            callback_data: u32,
        },
    }

    impl wire::TypedEvent for Event {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::Done { callback_data } => send_as(0, &[wire::Argument::Uint(callback_data)]),
            }
        }
    }
}

/// `wl_compositor`: the compositor singleton
pub mod wl_compositor {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 3;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_compositor`.
    #[derive(Debug)]
    pub enum Request {
        /// create new surface
        CreateSurface {
            /// the new surface
            ///
            /// A new [`wl_surface`](super::wl_surface).
            id: wire::ObjectId,
        },
        /// create new region
        CreateRegion {
            /// the new region
            ///
            /// A new [`wl_region`](super::wl_region).
            id: wire::ObjectId,
        },
        /// destroy wl_compositor
        ///
        /// It ends its object. Since version 7.
        Release,
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::CreateSurface {
                    id: values.new_object()?,
                },
                1 => Self::CreateRegion {
                    id: values.new_object()?,
                },
                2 => Self::Release,
                _ => return None,
            })
        }
    }
}

/// `wl_shm_pool`: a shared memory pool
pub mod wl_shm_pool {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 4;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_shm_pool`.
    #[derive(Debug)]
    pub enum Request {
        /// create a buffer from the pool
        CreateBuffer {
            /// buffer to create
            ///
            /// A new [`wl_buffer`](super::wl_buffer).
            id: wire::ObjectId,
            /// buffer byte offset within the pool
            offset: i32,
            /// buffer width, in pixels
            width: i32,
            /// buffer height, in pixels
            height: i32,
            /// number of bytes from the beginning of one row to the beginning of the next row
            stride: i32,
            /// buffer pixel format
            ///
            /// One of [`wl_shm.format`](super::wl_shm::Format).
            format: u32,
        },
        /// destroy the pool
        ///
        /// It ends its object.
        Destroy,
        /// change the size of the pool mapping
        Resize {
            /// new size of the pool, in bytes
            size: i32,
        },
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::CreateBuffer {
                    id: values.new_object()?,
                    offset: values.int()?,
                    width: values.int()?,
                    height: values.int()?,
                    stride: values.int()?,
                    format: values.uint()?,
                },
                1 => Self::Destroy,
                2 => Self::Resize {
                    size: values.int()?,
                },
                _ => return None,
            })
        }
    }

    /// wl_shm_pool error values
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Error {
        /// buffer format is not known
        InvalidFormat = 0,
        /// invalid size or stride during buffer creation
        InvalidStride = 1,
    }

    impl Error {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::InvalidFormat,
                (1, _) => Self::InvalidStride,
                _ => return Err(raw),
            })
        }
    }
}

/// `wl_shm`: shared memory support
pub mod wl_shm {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 5;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_shm`.
    #[derive(Debug)]
    pub enum Request {
        /// create a shm pool
        CreatePool {
            /// pool to create
            ///
            /// A new [`wl_shm_pool`](super::wl_shm_pool).
            id: wire::ObjectId,
            /// file descriptor for the pool
            fd: std::os::fd::OwnedFd,
            /// pool size, in bytes
            size: i32,
        },
        /// release the shm object
        ///
        /// It ends its object. Since version 2.
        Release,
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::CreatePool {
                    id: values.new_object()?,
                    fd: values.descriptor()?,
                    size: values.int()?,
                },
                1 => Self::Release,
                _ => return None,
            })
        }
    }

    /// What a `wl_shm` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event {
        /// pixel format description
        Format {
            /// buffer pixel format
            ///
            /// One of [`wl_shm.format`](super::wl_shm::Format).
            format: u32,
        },
    }

    impl wire::TypedEvent for Event {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::Format { format } => send_as(0, &[wire::Argument::Uint(format)]),
            }
        }
    }

    /// wl_shm error values
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Error {
        /// buffer format is not known
        ///
        /// Advised against since version 3.
        InvalidFormat = 0,
        /// invalid size or stride during pool creation
        InvalidStride = 1,
        /// mmapping the file descriptor failed
        InvalidFd = 2,
    }

    impl Error {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::InvalidFormat,
                (1, _) => Self::InvalidStride,
                (2, _) => Self::InvalidFd,
                _ => return Err(raw),
            })
        }
    }

    /// pixel formats
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Format {
        /// 32-bit ARGB format, \[31:0\] A:R:G:B 8:8:8:8 little endian
        Argb8888 = 0,
        /// 32-bit RGB format, \[31:0\] x:R:G:B 8:8:8:8 little endian
        Xrgb8888 = 1,
        /// 8-bit color index format, \[7:0\] C
        C8 = 538982467,
        /// 8-bit RGB format, \[7:0\] R:G:B 3:3:2
        Rgb332 = 943867730,
        /// 8-bit BGR format, \[7:0\] B:G:R 2:3:3
        Bgr233 = 944916290,
        /// 16-bit xRGB format, \[15:0\] x:R:G:B 4:4:4:4 little endian
        Xrgb4444 = 842093144,
        /// 16-bit xBGR format, \[15:0\] x:B:G:R 4:4:4:4 little endian
        Xbgr4444 = 842089048,
        /// 16-bit RGBx format, \[15:0\] R:G:B:x 4:4:4:4 little endian
        Rgbx4444 = 842094674,
        /// 16-bit BGRx format, \[15:0\] B:G:R:x 4:4:4:4 little endian
        Bgrx4444 = 842094658,
        /// 16-bit ARGB format, \[15:0\] A:R:G:B 4:4:4:4 little endian
        Argb4444 = 842093121,
        /// 16-bit ABGR format, \[15:0\] A:B:G:R 4:4:4:4 little endian
        Abgr4444 = 842089025,
        /// 16-bit RGBA format, \[15:0\] R:G:B:A 4:4:4:4 little endian
        Rgba4444 = 842088786,
        /// 16-bit BGRA format, \[15:0\] B:G:R:A 4:4:4:4 little endian
        Bgra4444 = 842088770,
        /// 16-bit xRGB format, \[15:0\] x:R:G:B 1:5:5:5 little endian
        Xrgb1555 = 892424792,
        /// 16-bit xBGR 1555 format, \[15:0\] x:B:G:R 1:5:5:5 little endian
        Xbgr1555 = 892420696,
        /// 16-bit RGBx 5551 format, \[15:0\] R:G:B:x 5:5:5:1 little endian
        Rgbx5551 = 892426322,
        /// 16-bit BGRx 5551 format, \[15:0\] B:G:R:x 5:5:5:1 little endian
        Bgrx5551 = 892426306,
        /// 16-bit ARGB 1555 format, \[15:0\] A:R:G:B 1:5:5:5 little endian
        Argb1555 = 892424769,
        /// 16-bit ABGR 1555 format, \[15:0\] A:B:G:R 1:5:5:5 little endian
        Abgr1555 = 892420673,
        /// 16-bit RGBA 5551 format, \[15:0\] R:G:B:A 5:5:5:1 little endian
        Rgba5551 = 892420434,
        /// 16-bit BGRA 5551 format, \[15:0\] B:G:R:A 5:5:5:1 little endian
        Bgra5551 = 892420418,
        /// 16-bit RGB 565 format, \[15:0\] R:G:B 5:6:5 little endian
        Rgb565 = 909199186,
        /// 16-bit BGR 565 format, \[15:0\] B:G:R 5:6:5 little endian
        Bgr565 = 909199170,
        /// 24-bit RGB format, \[23:0\] R:G:B little endian
        Rgb888 = 875710290,
        /// 24-bit BGR format, \[23:0\] B:G:R little endian
        Bgr888 = 875710274,
        /// 32-bit xBGR format, \[31:0\] x:B:G:R 8:8:8:8 little endian
        Xbgr8888 = 875709016,
        /// 32-bit RGBx format, \[31:0\] R:G:B:x 8:8:8:8 little endian
        Rgbx8888 = 875714642,
        /// 32-bit BGRx format, \[31:0\] B:G:R:x 8:8:8:8 little endian
        Bgrx8888 = 875714626,
        /// 32-bit ABGR format, \[31:0\] A:B:G:R 8:8:8:8 little endian
        Abgr8888 = 875708993,
        /// 32-bit RGBA format, \[31:0\] R:G:B:A 8:8:8:8 little endian
        Rgba8888 = 875708754,
        /// 32-bit BGRA format, \[31:0\] B:G:R:A 8:8:8:8 little endian
        Bgra8888 = 875708738,
        /// 32-bit xRGB format, \[31:0\] x:R:G:B 2:10:10:10 little endian
        Xrgb2101010 = 808669784,
        /// 32-bit xBGR format, \[31:0\] x:B:G:R 2:10:10:10 little endian
        Xbgr2101010 = 808665688,
        /// 32-bit RGBx format, \[31:0\] R:G:B:x 10:10:10:2 little endian
        Rgbx1010102 = 808671314,
        /// 32-bit BGRx format, \[31:0\] B:G:R:x 10:10:10:2 little endian
        Bgrx1010102 = 808671298,
        /// 32-bit ARGB format, \[31:0\] A:R:G:B 2:10:10:10 little endian
        Argb2101010 = 808669761,
        /// 32-bit ABGR format, \[31:0\] A:B:G:R 2:10:10:10 little endian
        Abgr2101010 = 808665665,
        /// 32-bit RGBA format, \[31:0\] R:G:B:A 10:10:10:2 little endian
        Rgba1010102 = 808665426,
        /// 32-bit BGRA format, \[31:0\] B:G:R:A 10:10:10:2 little endian
        Bgra1010102 = 808665410,
        /// packed YCbCr format, \[31:0\] Cr0:Y1:Cb0:Y0 8:8:8:8 little endian
        Yuyv = 1448695129,
        /// packed YCbCr format, \[31:0\] Cb0:Y1:Cr0:Y0 8:8:8:8 little endian
        Yvyu = 1431918169,
        /// packed YCbCr format, \[31:0\] Y1:Cr0:Y0:Cb0 8:8:8:8 little endian
        Uyvy = 1498831189,
        /// packed YCbCr format, \[31:0\] Y1:Cb0:Y0:Cr0 8:8:8:8 little endian
        Vyuy = 1498765654,
        /// packed AYCbCr format, \[31:0\] A:Y:Cb:Cr 8:8:8:8 little endian
        Ayuv = 1448433985,
        /// 2 plane YCbCr Cr:Cb format, 2x2 subsampled Cr:Cb plane
        Nv12 = 842094158,
        /// 2 plane YCbCr Cb:Cr format, 2x2 subsampled Cb:Cr plane
        Nv21 = 825382478,
        /// 2 plane YCbCr Cr:Cb format, 2x1 subsampled Cr:Cb plane
        Nv16 = 909203022,
        /// 2 plane YCbCr Cb:Cr format, 2x1 subsampled Cb:Cr plane
        Nv61 = 825644622,
        /// 3 plane YCbCr format, 4x4 subsampled Cb (1) and Cr (2) planes
        Yuv410 = 961959257,
        /// 3 plane YCbCr format, 4x4 subsampled Cr (1) and Cb (2) planes
        Yvu410 = 961893977,
        /// 3 plane YCbCr format, 4x1 subsampled Cb (1) and Cr (2) planes
        Yuv411 = 825316697,
        /// 3 plane YCbCr format, 4x1 subsampled Cr (1) and Cb (2) planes
        Yvu411 = 825316953,
        /// 3 plane YCbCr format, 2x2 subsampled Cb (1) and Cr (2) planes
        Yuv420 = 842093913,
        /// 3 plane YCbCr format, 2x2 subsampled Cr (1) and Cb (2) planes
        Yvu420 = 842094169,
        /// 3 plane YCbCr format, 2x1 subsampled Cb (1) and Cr (2) planes
        Yuv422 = 909202777,
        /// 3 plane YCbCr format, 2x1 subsampled Cr (1) and Cb (2) planes
        Yvu422 = 909203033,
        /// 3 plane YCbCr format, non-subsampled Cb (1) and Cr (2) planes
        Yuv444 = 875713881,
        /// 3 plane YCbCr format, non-subsampled Cr (1) and Cb (2) planes
        Yvu444 = 875714137,
        /// \[7:0\] R
        R8 = 538982482,
        /// \[15:0\] R little endian
        R16 = 540422482,
        /// \[15:0\] R:G 8:8 little endian
        Rg88 = 943212370,
        /// \[15:0\] G:R 8:8 little endian
        Gr88 = 943215175,
        /// \[31:0\] R:G 16:16 little endian
        Rg1616 = 842221394,
        /// \[31:0\] G:R 16:16 little endian
        Gr1616 = 842224199,
        /// \[63:0\] x:R:G:B 16:16:16:16 little endian
        Xrgb16161616f = 1211388504,
        /// \[63:0\] x:B:G:R 16:16:16:16 little endian
        Xbgr16161616f = 1211384408,
        /// \[63:0\] A:R:G:B 16:16:16:16 little endian
        Argb16161616f = 1211388481,
        /// \[63:0\] A:B:G:R 16:16:16:16 little endian
        Abgr16161616f = 1211384385,
        /// \[31:0\] X:Y:Cb:Cr 8:8:8:8 little endian
        Xyuv8888 = 1448434008,
        /// \[23:0\] Cr:Cb:Y 8:8:8 little endian
        Vuy888 = 875713878,
        /// Y followed by U then V, 10:10:10. Non-linear modifier only
        Vuy101010 = 808670550,
        /// \[63:0\] Cr0:0:Y1:0:Cb0:0:Y0:0 10:6:10:6:10:6:10:6 little endian per 2 Y pixels
        Y210 = 808530521,
        /// \[63:0\] Cr0:0:Y1:0:Cb0:0:Y0:0 12:4:12:4:12:4:12:4 little endian per 2 Y pixels
        Y212 = 842084953,
        /// \[63:0\] Cr0:Y1:Cb0:Y0 16:16:16:16 little endian per 2 Y pixels
        Y216 = 909193817,
        /// \[31:0\] A:Cr:Y:Cb 2:10:10:10 little endian
        Y410 = 808531033,
        /// \[63:0\] A:0:Cr:0:Y:0:Cb:0 12:4:12:4:12:4:12:4 little endian
        Y412 = 842085465,
        /// \[63:0\] A:Cr:Y:Cb 16:16:16:16 little endian
        Y416 = 909194329,
        /// \[31:0\] X:Cr:Y:Cb 2:10:10:10 little endian
        Xvyu2101010 = 808670808,
        /// \[63:0\] X:0:Cr:0:Y:0:Cb:0 12:4:12:4:12:4:12:4 little endian
        Xvyu1216161616 = 909334104,
        /// \[63:0\] X:Cr:Y:Cb 16:16:16:16 little endian
        Xvyu16161616 = 942954072,
        /// \[63:0\] A3:A2:Y3:0:Cr0:0:Y2:0:A1:A0:Y1:0:Cb0:0:Y0:0 1:1:8:2:8:2:8:2:1:1:8:2:8:2:8:2 little endian
        Y0l0 = 810299481,
        /// \[63:0\] X3:X2:Y3:0:Cr0:0:Y2:0:X1:X0:Y1:0:Cb0:0:Y0:0 1:1:8:2:8:2:8:2:1:1:8:2:8:2:8:2 little endian
        X0l0 = 810299480,
        /// \[63:0\] A3:A2:Y3:Cr0:Y2:A1:A0:Y1:Cb0:Y0 1:1:10:10:10:1:1:10:10:10 little endian
        Y0l2 = 843853913,
        /// \[63:0\] X3:X2:Y3:Cr0:Y2:X1:X0:Y1:Cb0:Y0 1:1:10:10:10:1:1:10:10:10 little endian
        X0l2 = 843853912,
        /// `yuv420_8bit`.
        Yuv4208bit = 942691673,
        /// `yuv420_10bit`.
        Yuv42010bit = 808539481,
        /// `xrgb8888_a8`.
        Xrgb8888A8 = 943805016,
        /// `xbgr8888_a8`.
        Xbgr8888A8 = 943800920,
        /// `rgbx8888_a8`.
        Rgbx8888A8 = 943806546,
        /// `bgrx8888_a8`.
        Bgrx8888A8 = 943806530,
        /// `rgb888_a8`.
        Rgb888A8 = 943798354,
        /// `bgr888_a8`.
        Bgr888A8 = 943798338,
        /// `rgb565_a8`.
        Rgb565A8 = 943797586,
        /// `bgr565_a8`.
        Bgr565A8 = 943797570,
        /// non-subsampled Cr:Cb plane
        Nv24 = 875714126,
        /// non-subsampled Cb:Cr plane
        Nv42 = 842290766,
        /// 2x1 subsampled Cr:Cb plane, 10 bit per channel
        P210 = 808530512,
        /// 2x2 subsampled Cr:Cb plane 10 bits per channel
        P010 = 808530000,
        /// 2x2 subsampled Cr:Cb plane 12 bits per channel
        P012 = 842084432,
        /// 2x2 subsampled Cr:Cb plane 16 bits per channel
        P016 = 909193296,
        /// \[63:0\] A:x:B:x:G:x:R:x 10:6:10:6:10:6:10:6 little endian
        Axbxgxrx106106106106 = 808534593,
        /// 2x2 subsampled Cr:Cb plane
        Nv15 = 892425806,
        /// `q410`.
        Q410 = 808531025,
        /// `q401`.
        Q401 = 825242705,
        /// \[63:0\] x:R:G:B 16:16:16:16 little endian
        Xrgb16161616 = 942953048,
        /// \[63:0\] x:B:G:R 16:16:16:16 little endian
        Xbgr16161616 = 942948952,
        /// \[63:0\] A:R:G:B 16:16:16:16 little endian
        Argb16161616 = 942953025,
        /// \[63:0\] A:B:G:R 16:16:16:16 little endian
        Abgr16161616 = 942948929,
        /// \[7:0\] C0:C1:C2:C3:C4:C5:C6:C7 1:1:1:1:1:1:1:1 eight pixels/byte
        C1 = 538980675,
        /// \[7:0\] C0:C1:C2:C3 2:2:2:2 four pixels/byte
        C2 = 538980931,
        /// \[7:0\] C0:C1 4:4 two pixels/byte
        C4 = 538981443,
        /// \[7:0\] D0:D1:D2:D3:D4:D5:D6:D7 1:1:1:1:1:1:1:1 eight pixels/byte
        D1 = 538980676,
        /// \[7:0\] D0:D1:D2:D3 2:2:2:2 four pixels/byte
        D2 = 538980932,
        /// \[7:0\] D0:D1 4:4 two pixels/byte
        D4 = 538981444,
        /// \[7:0\] D
        D8 = 538982468,
        /// \[7:0\] R0:R1:R2:R3:R4:R5:R6:R7 1:1:1:1:1:1:1:1 eight pixels/byte
        R1 = 538980690,
        /// \[7:0\] R0:R1:R2:R3 2:2:2:2 four pixels/byte
        R2 = 538980946,
        /// \[7:0\] R0:R1 4:4 two pixels/byte
        R4 = 538981458,
        /// \[15:0\] x:R 6:10 little endian
        R10 = 540029266,
        /// \[15:0\] x:R 4:12 little endian
        R12 = 540160338,
        /// \[31:0\] A:Cr:Cb:Y 8:8:8:8 little endian
        Avuy8888 = 1498764865,
        /// \[31:0\] X:Cr:Cb:Y 8:8:8:8 little endian
        Xvuy8888 = 1498764888,
        /// 2x2 subsampled Cr:Cb plane 10 bits per channel packed
        P030 = 808661072,
        /// \[47:0\] R:G:B 16:16:16 little endian
        Rgb161616 = 942950226,
        /// \[47:0\] B:G:R 16:16:16 little endian
        Bgr161616 = 942950210,
        /// \[15:0\] R 16 little endian
        R16f = 1210064978,
        /// \[31:0\] G:R 16:16 little endian
        Gr1616f = 1210077767,
        /// \[47:0\] B:G:R 16:16:16 little endian
        Bgr161616f = 1213351746,
        /// \[31:0\] R 32 little endian
        R32f = 1176510546,
        /// \[63:0\] G:R 32:32 little endian
        Gr3232f = 1176523335,
        /// \[95:0\] B:G:R 32:32:32 little endian
        Bgr323232f = 1179797314,
        /// \[127:0\] A:B:G:R 32:32:32:32 little endian
        Abgr32323232f = 1178092097,
        /// 2x1 subsampled Cr:Cb plane
        Nv20 = 808605262,
        /// non-subsampled Cr:Cb plane
        Nv30 = 808670798,
        /// 2x2 subsampled Cb (1) and Cr (2) planes 10 bits per channel
        S010 = 808530003,
        /// 2x1 subsampled Cb (1) and Cr (2) planes 10 bits per channel
        S210 = 808530515,
        /// non-subsampled Cb (1) and Cr (2) planes 10 bits per channel
        S410 = 808531027,
        /// 2x2 subsampled Cb (1) and Cr (2) planes 12 bits per channel
        S012 = 842084435,
        /// 2x1 subsampled Cb (1) and Cr (2) planes 12 bits per channel
        S212 = 842084947,
        /// non-subsampled Cb (1) and Cr (2) planes 12 bits per channel
        S412 = 842085459,
        /// 2x2 subsampled Cb (1) and Cr (2) planes 16 bits per channel
        S016 = 909193299,
        /// 2x1 subsampled Cb (1) and Cr (2) planes 16 bits per channel
        S216 = 909193811,
        /// non-subsampled Cb (1) and Cr (2) planes 16 bits per channel
        S416 = 909194323,
        /// \[31:0\] x:Cr:Cb:Y 2:10:10:10 little endian
        Xvuy2101010 = 808671576,
        /// 2x1 subsampled Cr:Cb plane 10 bits per channel packed
        P230 = 808661584,
        /// `t430`.
        T430 = 808662100,
        /// 8-bit Y-only
        Y8 = 1497715271,
        /// \[31:0\] x:Y2:Y1:Y0 2:10:10:10 little endian
        Xyyy2101010 = 876695641,
    }

    impl Format {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::Argb8888,
                (1, _) => Self::Xrgb8888,
                (538982467, _) => Self::C8,
                (943867730, _) => Self::Rgb332,
                (944916290, _) => Self::Bgr233,
                (842093144, _) => Self::Xrgb4444,
                (842089048, _) => Self::Xbgr4444,
                (842094674, _) => Self::Rgbx4444,
                (842094658, _) => Self::Bgrx4444,
                (842093121, _) => Self::Argb4444,
                (842089025, _) => Self::Abgr4444,
                (842088786, _) => Self::Rgba4444,
                (842088770, _) => Self::Bgra4444,
                (892424792, _) => Self::Xrgb1555,
                (892420696, _) => Self::Xbgr1555,
                (892426322, _) => Self::Rgbx5551,
                (892426306, _) => Self::Bgrx5551,
                (892424769, _) => Self::Argb1555,
                (892420673, _) => Self::Abgr1555,
                (892420434, _) => Self::Rgba5551,
                (892420418, _) => Self::Bgra5551,
                (909199186, _) => Self::Rgb565,
                (909199170, _) => Self::Bgr565,
                (875710290, _) => Self::Rgb888,
                (875710274, _) => Self::Bgr888,
                (875709016, _) => Self::Xbgr8888,
                (875714642, _) => Self::Rgbx8888,
                (875714626, _) => Self::Bgrx8888,
                (875708993, _) => Self::Abgr8888,
                (875708754, _) => Self::Rgba8888,
                (875708738, _) => Self::Bgra8888,
                (808669784, _) => Self::Xrgb2101010,
                (808665688, _) => Self::Xbgr2101010,
                (808671314, _) => Self::Rgbx1010102,
                (808671298, _) => Self::Bgrx1010102,
                (808669761, _) => Self::Argb2101010,
                (808665665, _) => Self::Abgr2101010,
                (808665426, _) => Self::Rgba1010102,
                (808665410, _) => Self::Bgra1010102,
                (1448695129, _) => Self::Yuyv,
                (1431918169, _) => Self::Yvyu,
                (1498831189, _) => Self::Uyvy,
                (1498765654, _) => Self::Vyuy,
                (1448433985, _) => Self::Ayuv,
                (842094158, _) => Self::Nv12,
                (825382478, _) => Self::Nv21,
                (909203022, _) => Self::Nv16,
                (825644622, _) => Self::Nv61,
                (961959257, _) => Self::Yuv410,
                (961893977, _) => Self::Yvu410,
                (825316697, _) => Self::Yuv411,
                (825316953, _) => Self::Yvu411,
                (842093913, _) => Self::Yuv420,
                (842094169, _) => Self::Yvu420,
                (909202777, _) => Self::Yuv422,
                (909203033, _) => Self::Yvu422,
                (875713881, _) => Self::Yuv444,
                (875714137, _) => Self::Yvu444,
                (538982482, _) => Self::R8,
                (540422482, _) => Self::R16,
                (943212370, _) => Self::Rg88,
                (943215175, _) => Self::Gr88,
                (842221394, _) => Self::Rg1616,
                (842224199, _) => Self::Gr1616,
                (1211388504, _) => Self::Xrgb16161616f,
                (1211384408, _) => Self::Xbgr16161616f,
                (1211388481, _) => Self::Argb16161616f,
                (1211384385, _) => Self::Abgr16161616f,
                (1448434008, _) => Self::Xyuv8888,
                (875713878, _) => Self::Vuy888,
                (808670550, _) => Self::Vuy101010,
                (808530521, _) => Self::Y210,
                (842084953, _) => Self::Y212,
                (909193817, _) => Self::Y216,
                (808531033, _) => Self::Y410,
                (842085465, _) => Self::Y412,
                (909194329, _) => Self::Y416,
                (808670808, _) => Self::Xvyu2101010,
                (909334104, _) => Self::Xvyu1216161616,
                (942954072, _) => Self::Xvyu16161616,
                (810299481, _) => Self::Y0l0,
                (810299480, _) => Self::X0l0,
                (843853913, _) => Self::Y0l2,
                (843853912, _) => Self::X0l2,
                (942691673, _) => Self::Yuv4208bit,
                (808539481, _) => Self::Yuv42010bit,
                (943805016, _) => Self::Xrgb8888A8,
                (943800920, _) => Self::Xbgr8888A8,
                (943806546, _) => Self::Rgbx8888A8,
                (943806530, _) => Self::Bgrx8888A8,
                (943798354, _) => Self::Rgb888A8,
                (943798338, _) => Self::Bgr888A8,
                (943797586, _) => Self::Rgb565A8,
                (943797570, _) => Self::Bgr565A8,
                (875714126, _) => Self::Nv24,
                (842290766, _) => Self::Nv42,
                (808530512, _) => Self::P210,
                (808530000, _) => Self::P010,
                (842084432, _) => Self::P012,
                (909193296, _) => Self::P016,
                (808534593, _) => Self::Axbxgxrx106106106106,
                (892425806, _) => Self::Nv15,
                (808531025, _) => Self::Q410,
                (825242705, _) => Self::Q401,
                (942953048, _) => Self::Xrgb16161616,
                (942948952, _) => Self::Xbgr16161616,
                (942953025, _) => Self::Argb16161616,
                (942948929, _) => Self::Abgr16161616,
                (538980675, _) => Self::C1,
                (538980931, _) => Self::C2,
                (538981443, _) => Self::C4,
                (538980676, _) => Self::D1,
                (538980932, _) => Self::D2,
                (538981444, _) => Self::D4,
                (538982468, _) => Self::D8,
                (538980690, _) => Self::R1,
                (538980946, _) => Self::R2,
                (538981458, _) => Self::R4,
                (540029266, _) => Self::R10,
                (540160338, _) => Self::R12,
                (1498764865, _) => Self::Avuy8888,
                (1498764888, _) => Self::Xvuy8888,
                (808661072, _) => Self::P030,
                (942950226, _) => Self::Rgb161616,
                (942950210, _) => Self::Bgr161616,
                (1210064978, _) => Self::R16f,
                (1210077767, _) => Self::Gr1616f,
                (1213351746, _) => Self::Bgr161616f,
                (1176510546, _) => Self::R32f,
                (1176523335, _) => Self::Gr3232f,
                (1179797314, _) => Self::Bgr323232f,
                (1178092097, _) => Self::Abgr32323232f,
                (808605262, _) => Self::Nv20,
                (808670798, _) => Self::Nv30,
                (808530003, _) => Self::S010,
                (808530515, _) => Self::S210,
                (808531027, _) => Self::S410,
                (842084435, _) => Self::S012,
                (842084947, _) => Self::S212,
                (842085459, _) => Self::S412,
                (909193299, _) => Self::S016,
                (909193811, _) => Self::S216,
                (909194323, _) => Self::S416,
                (808671576, _) => Self::Xvuy2101010,
                (808661584, _) => Self::P230,
                (808662100, _) => Self::T430,
                (1497715271, _) => Self::Y8,
                (876695641, _) => Self::Xyyy2101010,
                _ => return Err(raw),
            })
        }
    }
}

/// `wl_buffer`: content for a wl_surface
pub mod wl_buffer {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 6;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_buffer`.
    #[derive(Debug)]
    pub enum Request {
        /// destroy a buffer
        ///
        /// It ends its object.
        Destroy,
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, _: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::Destroy,
                _ => return None,
            })
        }
    }

    /// What a `wl_buffer` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event {
        /// compositor releases buffer
        Release,
    }

    impl wire::TypedEvent for Event {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::Release => send_as(0, &[]),
            }
        }
    }
}

/// `wl_data_offer`: offer to transfer data
pub mod wl_data_offer {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 7;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_data_offer`.
    #[derive(Debug)]
    pub enum Request<'a> {
        /// accept one of the offered mime types
        Accept {
            /// serial number of the accept request
            serial: u32,
            /// mime type accepted by the client
            mime_type: Option<&'a [u8]>,
        },
        /// request that the data is transferred
        Receive {
            /// mime type desired by receiver
            mime_type: &'a [u8],
            /// file descriptor for data transfer
            fd: std::os::fd::OwnedFd,
        },
        /// destroy data offer
        ///
        /// It ends its object.
        Destroy,
        /// the offer will no longer be used
        ///
        /// Since version 3.
        Finish,
        /// set the available/preferred drag-and-drop actions
        ///
        /// Since version 3.
        SetActions {
            /// actions supported by the destination client
            ///
            /// One of [`wl_data_device_manager.dnd_action`](super::wl_data_device_manager::DndAction).
            dnd_actions: u32,
            /// action preferred by the destination client
            ///
            /// One of [`wl_data_device_manager.dnd_action`](super::wl_data_device_manager::DndAction).
            preferred_action: u32,
        },
    }

    impl<'a> wire::TypedRequest<'a> for Request<'a> {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::Accept {
                    serial: values.uint()?,
                    mime_type: values.text_or_none()?,
                },
                1 => Self::Receive {
                    mime_type: values.text()?,
                    fd: values.descriptor()?,
                },
                2 => Self::Destroy,
                3 => Self::Finish,
                4 => Self::SetActions {
                    dnd_actions: values.uint()?,
                    preferred_action: values.uint()?,
                },
                _ => return None,
            })
        }
    }

    /// What a `wl_data_offer` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event<'a> {
        /// advertise offered mime type
        Offer {
            /// offered mime type
            mime_type: &'a [u8],
        },
        /// notify the source-side available actions
        ///
        /// Since version 3.
        SourceActions {
            /// actions offered by the data source
            ///
            /// One of [`wl_data_device_manager.dnd_action`](super::wl_data_device_manager::DndAction).
            source_actions: u32,
        },
        /// notify the selected action
        ///
        /// Since version 3.
        Action {
            /// action selected by the compositor
            ///
            /// One of [`wl_data_device_manager.dnd_action`](super::wl_data_device_manager::DndAction).
            dnd_action: u32,
        },
    }

    impl wire::TypedEvent for Event<'_> {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::Offer { mime_type } => send_as(0, &[wire::Argument::Text(Some(mime_type))]),
                Self::SourceActions { source_actions } => {
                    send_as(1, &[wire::Argument::Uint(source_actions)])
                }
                Self::Action { dnd_action } => send_as(2, &[wire::Argument::Uint(dnd_action)]),
            }
        }
    }

    /// `error`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Error {
        /// finish request was called untimely
        InvalidFinish = 0,
        /// action mask contains invalid values
        InvalidActionMask = 1,
        /// action argument has an invalid value
        InvalidAction = 2,
        /// offer doesn't accept this request
        InvalidOffer = 3,
    }

    impl Error {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::InvalidFinish,
                (1, _) => Self::InvalidActionMask,
                (2, _) => Self::InvalidAction,
                (3, _) => Self::InvalidOffer,
                _ => return Err(raw),
            })
        }
    }
}

/// `wl_data_source`: offer to transfer data
pub mod wl_data_source {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 8;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_data_source`.
    #[derive(Debug)]
    pub enum Request<'a> {
        /// add an offered mime type
        Offer {
            /// mime type offered by the data source
            mime_type: &'a [u8],
        },
        /// destroy the data source
        ///
        /// It ends its object.
        Destroy,
        /// set the available drag-and-drop actions
        ///
        /// Since version 3.
        SetActions {
            /// actions supported by the data source
            ///
            /// One of [`wl_data_device_manager.dnd_action`](super::wl_data_device_manager::DndAction).
            dnd_actions: u32,
        },
    }

    impl<'a> wire::TypedRequest<'a> for Request<'a> {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::Offer {
                    mime_type: values.text()?,
                },
                1 => Self::Destroy,
                2 => Self::SetActions {
                    dnd_actions: values.uint()?,
                },
                _ => return None,
            })
        }
    }

    /// What a `wl_data_source` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event<'a> {
        /// a target accepts an offered mime type
        Target {
            /// mime type accepted by the target
            mime_type: Option<&'a [u8]>,
        },
        /// send the data
        Send {
            /// mime type for the data
            mime_type: &'a [u8],
            /// file descriptor for the data
            fd: std::os::fd::BorrowedFd<'a>,
        },
        /// selection was cancelled
        Cancelled,
        /// the drag-and-drop operation physically finished
        ///
        /// Since version 3.
        DndDropPerformed,
        /// the drag-and-drop operation concluded
        ///
        /// Since version 3.
        DndFinished,
        /// notify the selected action
        ///
        /// Since version 3.
        Action {
            /// action selected by the compositor
            ///
            /// One of [`wl_data_device_manager.dnd_action`](super::wl_data_device_manager::DndAction).
            dnd_action: u32,
        },
    }

    impl wire::TypedEvent for Event<'_> {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::Target { mime_type } => send_as(0, &[wire::Argument::Text(mime_type)]),
                Self::Send { mime_type, fd } => send_as(
                    1,
                    &[
                        wire::Argument::Text(Some(mime_type)),
                        wire::Argument::Descriptor(fd),
                    ],
                ),
                Self::Cancelled => send_as(2, &[]),
                Self::DndDropPerformed => send_as(3, &[]),
                Self::DndFinished => send_as(4, &[]),
                Self::Action { dnd_action } => send_as(5, &[wire::Argument::Uint(dnd_action)]),
            }
        }
    }

    /// `error`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Error {
        /// action mask contains invalid values
        InvalidActionMask = 0,
        /// source doesn't accept this request
        InvalidSource = 1,
    }

    impl Error {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::InvalidActionMask,
                (1, _) => Self::InvalidSource,
                _ => return Err(raw),
            })
        }
    }
}

/// `wl_data_device`: data transfer device
pub mod wl_data_device {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 9;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_data_device`.
    #[derive(Debug)]
    pub enum Request {
        /// start drag-and-drop operation
        StartDrag {
            /// data source for the eventual transfer
            ///
            /// A [`wl_data_source`](super::wl_data_source).
            source: Option<wire::ObjectId>,
            /// surface where the drag originates
            ///
            /// A [`wl_surface`](super::wl_surface).
            origin: wire::ObjectId,
            /// drag-and-drop icon surface
            ///
            /// A [`wl_surface`](super::wl_surface).
            icon: Option<wire::ObjectId>,
            /// serial number of the implicit grab on the origin
            serial: u32,
        },
        /// copy data to the selection
        SetSelection {
            /// data source for the selection
            ///
            /// A [`wl_data_source`](super::wl_data_source).
            source: Option<wire::ObjectId>,
            /// serial number of the event that triggered this request
            serial: u32,
        },
        /// destroy data device
        ///
        /// It ends its object. Since version 2.
        Release,
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::StartDrag {
                    source: values.object_or_none()?,
                    origin: values.object()?,
                    icon: values.object_or_none()?,
                    serial: values.uint()?,
                },
                1 => Self::SetSelection {
                    source: values.object_or_none()?,
                    serial: values.uint()?,
                },
                2 => Self::Release,
                _ => return None,
            })
        }
    }

    /// What a `wl_data_device` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event {
        /// introduce a new wl_data_offer
        DataOffer {
            /// the new data_offer object
            ///
            /// A new [`wl_data_offer`](super::wl_data_offer).
            id: wire::ObjectId,
        },
        /// initiate drag-and-drop session
        Enter {
            /// serial number of the enter event
            serial: u32,
            /// client surface entered
            ///
            /// A [`wl_surface`](super::wl_surface).
            surface: wire::ObjectId,
            /// surface-local x coordinate
            x: wire::Fixed,
            /// surface-local y coordinate
            y: wire::Fixed,
            /// source data_offer object
            ///
            /// A [`wl_data_offer`](super::wl_data_offer).
            id: Option<wire::ObjectId>,
        },
        /// end drag-and-drop session
        Leave,
        /// drag-and-drop session motion
        Motion {
            /// timestamp with millisecond granularity
            time: u32,
            /// surface-local x coordinate
            x: wire::Fixed,
            /// surface-local y coordinate
            y: wire::Fixed,
        },
        /// end drag-and-drop session successfully
        Drop,
        /// advertise new selection
        Selection {
            /// selection data_offer object
            ///
            /// A [`wl_data_offer`](super::wl_data_offer).
            id: Option<wire::ObjectId>,
        },
    }

    impl wire::TypedEvent for Event {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::DataOffer { id } => send_as(0, &[wire::Argument::NewObject(id)]),
                Self::Enter {
                    serial,
                    surface,
                    x,
                    y,
                    id,
                } => send_as(
                    1,
                    &[
                        wire::Argument::Uint(serial),
                        wire::Argument::Object(Some(surface)),
                        wire::Argument::Fixed(x),
                        wire::Argument::Fixed(y),
                        wire::Argument::Object(id),
                    ],
                ),
                Self::Leave => send_as(2, &[]),
                Self::Motion { time, x, y } => send_as(
                    3,
                    &[
                        wire::Argument::Uint(time),
                        wire::Argument::Fixed(x),
                        wire::Argument::Fixed(y),
                    ],
                ),
                Self::Drop => send_as(4, &[]),
                Self::Selection { id } => send_as(5, &[wire::Argument::Object(id)]),
            }
        }
    }

    /// `error`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Error {
        /// given wl_surface has another role
        Role = 0,
        /// source has already been used
        UsedSource = 1,
    }

    impl Error {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::Role,
                (1, _) => Self::UsedSource,
                _ => return Err(raw),
            })
        }
    }
}

/// `wl_data_device_manager`: data transfer interface
pub mod wl_data_device_manager {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 10;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_data_device_manager`.
    #[derive(Debug)]
    pub enum Request {
        /// create a new data source
        CreateDataSource {
            /// data source to create
            ///
            /// A new [`wl_data_source`](super::wl_data_source).
            id: wire::ObjectId,
        },
        /// create a new data device
        GetDataDevice {
            /// data device to create
            ///
            /// A new [`wl_data_device`](super::wl_data_device).
            id: wire::ObjectId,
            /// seat associated with the data device
            ///
            /// A [`wl_seat`](super::wl_seat).
            seat: wire::ObjectId,
        },
        /// destroy wl_data_device_manager
        ///
        /// It ends its object. Since version 4.
        Release,
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::CreateDataSource {
                    id: values.new_object()?,
                },
                1 => Self::GetDataDevice {
                    id: values.new_object()?,
                    seat: values.object()?,
                },
                2 => Self::Release,
                _ => return None,
            })
        }
    }

    /// drag and drop actions
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct DndAction(u32);

    impl DndAction {
        /// no action
        pub const NONE: Self = Self(0);
        /// copy action
        pub const COPY: Self = Self(1);
        /// move action
        pub const MOVE: Self = Self(2);
        /// ask action
        pub const ASK: Self = Self(4);

        /// The meanings of `raw` for an object of this version. `raw` itself if a part of it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            if wire::is_known(raw, version, &[(1, 0x7)]) {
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

/// `wl_shell`: create desktop-style surfaces
pub mod wl_shell {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 11;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_shell`.
    #[derive(Debug)]
    pub enum Request {
        /// create a shell surface from a surface
        GetShellSurface {
            /// shell surface to create
            ///
            /// A new [`wl_shell_surface`](super::wl_shell_surface).
            id: wire::ObjectId,
            /// surface to be given the shell surface role
            ///
            /// A [`wl_surface`](super::wl_surface).
            surface: wire::ObjectId,
        },
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::GetShellSurface {
                    id: values.new_object()?,
                    surface: values.object()?,
                },
                _ => return None,
            })
        }
    }

    /// `error`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Error {
        /// given wl_surface has another role
        Role = 0,
    }

    impl Error {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::Role,
                _ => return Err(raw),
            })
        }
    }
}

/// `wl_shell_surface`: desktop-style metadata interface
pub mod wl_shell_surface {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 12;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_shell_surface`.
    #[derive(Debug)]
    pub enum Request<'a> {
        /// respond to a ping event
        Pong {
            /// serial number of the ping event
            serial: u32,
        },
        /// start an interactive move
        Move {
            /// seat whose pointer is used
            ///
            /// A [`wl_seat`](super::wl_seat).
            seat: wire::ObjectId,
            /// serial number of the implicit grab on the pointer
            serial: u32,
        },
        /// start an interactive resize
        Resize {
            /// seat whose pointer is used
            ///
            /// A [`wl_seat`](super::wl_seat).
            seat: wire::ObjectId,
            /// serial number of the implicit grab on the pointer
            serial: u32,
            /// which edge or corner is being dragged
            ///
            /// One of [`wl_shell_surface.resize`](super::wl_shell_surface::Resize).
            edges: u32,
        },
        /// make the surface a toplevel surface
        SetToplevel,
        /// make the surface a transient surface
        SetTransient {
            /// parent surface
            ///
            /// A [`wl_surface`](super::wl_surface).
            parent: wire::ObjectId,
            /// surface-local x coordinate
            x: i32,
            /// surface-local y coordinate
            y: i32,
            /// transient surface behavior
            ///
            /// One of [`wl_shell_surface.transient`](super::wl_shell_surface::Transient).
            flags: u32,
        },
        /// make the surface a fullscreen surface
        SetFullscreen {
            /// method for resolving size conflict
            ///
            /// One of [`wl_shell_surface.fullscreen_method`](super::wl_shell_surface::FullscreenMethod).
            method: u32,
            /// framerate in mHz
            framerate: u32,
            /// output on which the surface is to be fullscreen
            ///
            /// A [`wl_output`](super::wl_output).
            output: Option<wire::ObjectId>,
        },
        /// make the surface a popup surface
        SetPopup {
            /// seat whose pointer is used
            ///
            /// A [`wl_seat`](super::wl_seat).
            seat: wire::ObjectId,
            /// serial number of the implicit grab on the pointer
            serial: u32,
            /// parent surface
            ///
            /// A [`wl_surface`](super::wl_surface).
            parent: wire::ObjectId,
            /// surface-local x coordinate
            x: i32,
            /// surface-local y coordinate
            y: i32,
            /// transient surface behavior
            ///
            /// One of [`wl_shell_surface.transient`](super::wl_shell_surface::Transient).
            flags: u32,
        },
        /// make the surface a maximized surface
        SetMaximized {
            /// output on which the surface is to be maximized
            ///
            /// A [`wl_output`](super::wl_output).
            output: Option<wire::ObjectId>,
        },
        /// set surface title
        SetTitle {
            /// surface title
            title: &'a [u8],
        },
        /// set surface class
        SetClass {
            /// surface class
            class_: &'a [u8],
        },
    }

    impl<'a> wire::TypedRequest<'a> for Request<'a> {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::Pong {
                    serial: values.uint()?,
                },
                1 => Self::Move {
                    seat: values.object()?,
                    serial: values.uint()?,
                },
                2 => Self::Resize {
                    seat: values.object()?,
                    serial: values.uint()?,
                    edges: values.uint()?,
                },
                3 => Self::SetToplevel,
                4 => Self::SetTransient {
                    parent: values.object()?,
                    x: values.int()?,
                    y: values.int()?,
                    flags: values.uint()?,
                },
                5 => Self::SetFullscreen {
                    method: values.uint()?,
                    framerate: values.uint()?,
                    output: values.object_or_none()?,
                },
                6 => Self::SetPopup {
                    seat: values.object()?,
                    serial: values.uint()?,
                    parent: values.object()?,
                    x: values.int()?,
                    y: values.int()?,
                    flags: values.uint()?,
                },
                7 => Self::SetMaximized {
                    output: values.object_or_none()?,
                },
                8 => Self::SetTitle {
                    title: values.text()?,
                },
                9 => Self::SetClass {
                    class_: values.text()?,
                },
                _ => return None,
            })
        }
    }

    /// What a `wl_shell_surface` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event {
        /// ping client
        Ping {
            /// serial number of the ping
            serial: u32,
        },
        /// suggest resize
        Configure {
            /// how the surface was resized
            ///
            /// One of [`wl_shell_surface.resize`](super::wl_shell_surface::Resize).
            edges: u32,
            /// new width of the surface
            width: i32,
            /// new height of the surface
            height: i32,
        },
        /// popup interaction is done
        PopupDone,
    }

    impl wire::TypedEvent for Event {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::Ping { serial } => send_as(0, &[wire::Argument::Uint(serial)]),
                Self::Configure {
                    edges,
                    width,
                    height,
                } => send_as(
                    1,
                    &[
                        wire::Argument::Uint(edges),
                        wire::Argument::Int(width),
                        wire::Argument::Int(height),
                    ],
                ),
                Self::PopupDone => send_as(2, &[]),
            }
        }
    }

    /// edge values for resizing
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct Resize(u32);

    impl Resize {
        /// no edge
        pub const NONE: Self = Self(0);
        /// top edge
        pub const TOP: Self = Self(1);
        /// bottom edge
        pub const BOTTOM: Self = Self(2);
        /// left edge
        pub const LEFT: Self = Self(4);
        /// top and left edges
        pub const TOP_LEFT: Self = Self(5);
        /// bottom and left edges
        pub const BOTTOM_LEFT: Self = Self(6);
        /// right edge
        pub const RIGHT: Self = Self(8);
        /// top and right edges
        pub const TOP_RIGHT: Self = Self(9);
        /// bottom and right edges
        pub const BOTTOM_RIGHT: Self = Self(10);

        /// The meanings of `raw` for an object of this version. `raw` itself if a part of it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            if wire::is_known(raw, version, &[(1, 0xf)]) {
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

    /// details of transient behaviour
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct Transient(u32);

    impl Transient {
        /// do not set keyboard focus
        pub const INACTIVE: Self = Self(1);

        /// The meanings of `raw` for an object of this version. `raw` itself if a part of it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            if wire::is_known(raw, version, &[(1, 0x1)]) {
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

    /// different method to set the surface fullscreen
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum FullscreenMethod {
        /// no preference, apply default policy
        Default = 0,
        /// scale, preserve the surface's aspect ratio and center on output
        Scale = 1,
        /// switch output mode to the smallest mode that can fit the surface, add black borders to compensate size mismatch
        Driver = 2,
        /// no upscaling, center on output and add black borders to compensate size mismatch
        Fill = 3,
    }

    impl FullscreenMethod {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::Default,
                (1, _) => Self::Scale,
                (2, _) => Self::Driver,
                (3, _) => Self::Fill,
                _ => return Err(raw),
            })
        }
    }
}

/// `wl_surface`: an onscreen surface
pub mod wl_surface {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 13;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_surface`.
    #[derive(Debug)]
    pub enum Request {
        /// delete surface
        ///
        /// It ends its object.
        Destroy,
        /// set the surface contents
        Attach {
            /// buffer of surface contents
            ///
            /// A [`wl_buffer`](super::wl_buffer).
            buffer: Option<wire::ObjectId>,
            /// surface-local x coordinate
            x: i32,
            /// surface-local y coordinate
            y: i32,
        },
        /// mark part of the surface damaged
        Damage {
            /// surface-local x coordinate
            x: i32,
            /// surface-local y coordinate
            y: i32,
            /// width of damage rectangle
            width: i32,
            /// height of damage rectangle
            height: i32,
        },
        /// request a frame throttling hint
        Frame {
            /// callback object for the frame request
            ///
            /// A new [`wl_callback`](super::wl_callback).
            callback: wire::ObjectId,
        },
        /// set opaque region
        SetOpaqueRegion {
            /// opaque region of the surface
            ///
            /// A [`wl_region`](super::wl_region).
            region: Option<wire::ObjectId>,
        },
        /// set input region
        SetInputRegion {
            /// input region of the surface
            ///
            /// A [`wl_region`](super::wl_region).
            region: Option<wire::ObjectId>,
        },
        /// commit pending surface state
        Commit,
        /// sets the buffer transformation
        ///
        /// Since version 2.
        SetBufferTransform {
            /// transform for interpreting buffer contents
            ///
            /// One of [`wl_output.transform`](super::wl_output::Transform).
            transform: i32,
        },
        /// sets the buffer scaling factor
        ///
        /// Since version 3.
        SetBufferScale {
            /// scale for interpreting buffer contents
            scale: i32,
        },
        /// mark part of the surface damaged using buffer coordinates
        ///
        /// Since version 4.
        DamageBuffer {
            /// buffer-local x coordinate
            x: i32,
            /// buffer-local y coordinate
            y: i32,
            /// width of damage rectangle
            width: i32,
            /// height of damage rectangle
            height: i32,
        },
        /// set the surface contents offset
        ///
        /// Since version 5.
        Offset {
            /// surface-local x coordinate
            x: i32,
            /// surface-local y coordinate
            y: i32,
        },
        /// get a release callback
        ///
        /// Since version 7.
        GetRelease {
            /// callback object for the release
            ///
            /// A new [`wl_callback`](super::wl_callback).
            callback: wire::ObjectId,
        },
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::Destroy,
                1 => Self::Attach {
                    buffer: values.object_or_none()?,
                    x: values.int()?,
                    y: values.int()?,
                },
                2 => Self::Damage {
                    x: values.int()?,
                    y: values.int()?,
                    width: values.int()?,
                    height: values.int()?,
                },
                3 => Self::Frame {
                    callback: values.new_object()?,
                },
                4 => Self::SetOpaqueRegion {
                    region: values.object_or_none()?,
                },
                5 => Self::SetInputRegion {
                    region: values.object_or_none()?,
                },
                6 => Self::Commit,
                7 => Self::SetBufferTransform {
                    transform: values.int()?,
                },
                8 => Self::SetBufferScale {
                    scale: values.int()?,
                },
                9 => Self::DamageBuffer {
                    x: values.int()?,
                    y: values.int()?,
                    width: values.int()?,
                    height: values.int()?,
                },
                10 => Self::Offset {
                    x: values.int()?,
                    y: values.int()?,
                },
                11 => Self::GetRelease {
                    callback: values.new_object()?,
                },
                _ => return None,
            })
        }
    }

    /// What a `wl_surface` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event {
        /// surface enters an output
        Enter {
            /// output entered by the surface
            ///
            /// A [`wl_output`](super::wl_output).
            output: wire::ObjectId,
        },
        /// surface leaves an output
        Leave {
            /// output left by the surface
            ///
            /// A [`wl_output`](super::wl_output).
            output: wire::ObjectId,
        },
        /// preferred buffer scale for the surface
        ///
        /// Since version 6.
        PreferredBufferScale {
            /// preferred scaling factor
            factor: i32,
        },
        /// preferred buffer transform for the surface
        ///
        /// Since version 6.
        PreferredBufferTransform {
            /// preferred transform
            ///
            /// One of [`wl_output.transform`](super::wl_output::Transform).
            transform: u32,
        },
    }

    impl wire::TypedEvent for Event {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::Enter { output } => send_as(0, &[wire::Argument::Object(Some(output))]),
                Self::Leave { output } => send_as(1, &[wire::Argument::Object(Some(output))]),
                Self::PreferredBufferScale { factor } => send_as(2, &[wire::Argument::Int(factor)]),
                Self::PreferredBufferTransform { transform } => {
                    send_as(3, &[wire::Argument::Uint(transform)])
                }
            }
        }
    }

    /// wl_surface error values
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Error {
        /// buffer scale value is invalid
        InvalidScale = 0,
        /// buffer transform value is invalid
        InvalidTransform = 1,
        /// buffer size is invalid
        InvalidSize = 2,
        /// buffer offset is invalid
        InvalidOffset = 3,
        /// surface was destroyed before its role object
        DefunctRoleObject = 4,
        /// no buffer was attached
        NoBuffer = 5,
    }

    impl Error {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::InvalidScale,
                (1, _) => Self::InvalidTransform,
                (2, _) => Self::InvalidSize,
                (3, _) => Self::InvalidOffset,
                (4, _) => Self::DefunctRoleObject,
                (5, _) => Self::NoBuffer,
                _ => return Err(raw),
            })
        }
    }
}

/// `wl_seat`: group of input devices
pub mod wl_seat {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 14;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_seat`.
    #[derive(Debug)]
    pub enum Request {
        /// return pointer object
        GetPointer {
            /// seat pointer
            ///
            /// A new [`wl_pointer`](super::wl_pointer).
            id: wire::ObjectId,
        },
        /// return keyboard object
        GetKeyboard {
            /// seat keyboard
            ///
            /// A new [`wl_keyboard`](super::wl_keyboard).
            id: wire::ObjectId,
        },
        /// return touch object
        GetTouch {
            /// seat touch interface
            ///
            /// A new [`wl_touch`](super::wl_touch).
            id: wire::ObjectId,
        },
        /// release the seat object
        ///
        /// It ends its object. Since version 5.
        Release,
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::GetPointer {
                    id: values.new_object()?,
                },
                1 => Self::GetKeyboard {
                    id: values.new_object()?,
                },
                2 => Self::GetTouch {
                    id: values.new_object()?,
                },
                3 => Self::Release,
                _ => return None,
            })
        }
    }

    /// What a `wl_seat` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event<'a> {
        /// seat capabilities changed
        Capabilities {
            /// capabilities of the seat
            ///
            /// One of [`wl_seat.capability`](super::wl_seat::Capability).
            capabilities: u32,
        },
        /// unique identifier for this seat
        ///
        /// Since version 2.
        Name {
            /// seat identifier
            name: &'a [u8],
        },
    }

    impl wire::TypedEvent for Event<'_> {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::Capabilities { capabilities } => {
                    send_as(0, &[wire::Argument::Uint(capabilities)])
                }
                Self::Name { name } => send_as(1, &[wire::Argument::Text(Some(name))]),
            }
        }
    }

    /// seat capability bitmask
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct Capability(u32);

    impl Capability {
        /// the seat has pointer devices
        pub const POINTER: Self = Self(1);
        /// the seat has one or more keyboards
        pub const KEYBOARD: Self = Self(2);
        /// the seat has touch devices
        pub const TOUCH: Self = Self(4);

        /// The meanings of `raw` for an object of this version. `raw` itself if a part of it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            if wire::is_known(raw, version, &[(1, 0x7)]) {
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

    /// wl_seat error values
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Error {
        /// get_pointer, get_keyboard or get_touch called on seat without the matching capability
        MissingCapability = 0,
    }

    impl Error {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::MissingCapability,
                _ => return Err(raw),
            })
        }
    }
}

/// `wl_pointer`: pointer input device
pub mod wl_pointer {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 15;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_pointer`.
    #[derive(Debug)]
    pub enum Request {
        /// set the pointer surface
        SetCursor {
            /// serial number of the enter event
            serial: u32,
            /// pointer surface
            ///
            /// A [`wl_surface`](super::wl_surface).
            surface: Option<wire::ObjectId>,
            /// surface-local x coordinate
            hotspot_x: i32,
            /// surface-local y coordinate
            hotspot_y: i32,
        },
        /// release the pointer object
        ///
        /// It ends its object. Since version 3.
        Release,
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::SetCursor {
                    serial: values.uint()?,
                    surface: values.object_or_none()?,
                    hotspot_x: values.int()?,
                    hotspot_y: values.int()?,
                },
                1 => Self::Release,
                _ => return None,
            })
        }
    }

    /// What a `wl_pointer` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event {
        /// enter event
        Enter {
            /// serial number of the enter event
            serial: u32,
            /// surface entered by the pointer
            ///
            /// A [`wl_surface`](super::wl_surface).
            surface: wire::ObjectId,
            /// surface-local x coordinate
            surface_x: wire::Fixed,
            /// surface-local y coordinate
            surface_y: wire::Fixed,
        },
        /// leave event
        Leave {
            /// serial number of the leave event
            serial: u32,
            /// surface left by the pointer
            ///
            /// A [`wl_surface`](super::wl_surface).
            surface: wire::ObjectId,
        },
        /// pointer motion event
        Motion {
            /// timestamp with millisecond granularity
            time: u32,
            /// surface-local x coordinate
            surface_x: wire::Fixed,
            /// surface-local y coordinate
            surface_y: wire::Fixed,
        },
        /// pointer button event
        Button {
            /// serial number of the button event
            serial: u32,
            /// timestamp with millisecond granularity
            time: u32,
            /// button that produced the event
            button: u32,
            /// physical state of the button
            ///
            /// One of [`wl_pointer.button_state`](super::wl_pointer::ButtonState).
            state: u32,
        },
        /// axis event
        Axis {
            /// timestamp with millisecond granularity
            time: u32,
            /// axis type
            ///
            /// One of [`wl_pointer.axis`](super::wl_pointer::Axis).
            axis: u32,
            /// length of vector in surface-local coordinate space
            value: wire::Fixed,
        },
        /// end of a pointer event sequence
        ///
        /// Since version 5.
        Frame,
        /// axis source event
        ///
        /// Since version 5.
        AxisSource {
            /// source of the axis event
            ///
            /// One of [`wl_pointer.axis_source`](super::wl_pointer::AxisSource).
            axis_source: u32,
        },
        /// axis stop event
        ///
        /// Since version 5.
        AxisStop {
            /// timestamp with millisecond granularity
            time: u32,
            /// the axis stopped with this event
            ///
            /// One of [`wl_pointer.axis`](super::wl_pointer::Axis).
            axis: u32,
        },
        /// axis click event
        ///
        /// Since version 5. Advised against since version 8.
        AxisDiscrete {
            /// axis type
            ///
            /// One of [`wl_pointer.axis`](super::wl_pointer::Axis).
            axis: u32,
            /// number of steps
            discrete: i32,
        },
        /// axis high-resolution scroll event
        ///
        /// Since version 8.
        AxisValue120 {
            /// axis type
            ///
            /// One of [`wl_pointer.axis`](super::wl_pointer::Axis).
            axis: u32,
            /// scroll distance as fraction of 120
            value120: i32,
        },
        /// axis relative physical direction event
        ///
        /// Since version 9.
        AxisRelativeDirection {
            /// axis type
            ///
            /// One of [`wl_pointer.axis`](super::wl_pointer::Axis).
            axis: u32,
            /// physical direction relative to axis motion
            ///
            /// One of [`wl_pointer.axis_relative_direction`](super::wl_pointer::AxisRelativeDirection).
            direction: u32,
        },
        /// pointer warp event
        ///
        /// Since version 11.
        Warp {
            /// surface-local x coordinate
            surface_x: wire::Fixed,
            /// surface-local y coordinate
            surface_y: wire::Fixed,
        },
    }

    impl wire::TypedEvent for Event {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::Enter {
                    serial,
                    surface,
                    surface_x,
                    surface_y,
                } => send_as(
                    0,
                    &[
                        wire::Argument::Uint(serial),
                        wire::Argument::Object(Some(surface)),
                        wire::Argument::Fixed(surface_x),
                        wire::Argument::Fixed(surface_y),
                    ],
                ),
                Self::Leave { serial, surface } => send_as(
                    1,
                    &[
                        wire::Argument::Uint(serial),
                        wire::Argument::Object(Some(surface)),
                    ],
                ),
                Self::Motion {
                    time,
                    surface_x,
                    surface_y,
                } => send_as(
                    2,
                    &[
                        wire::Argument::Uint(time),
                        wire::Argument::Fixed(surface_x),
                        wire::Argument::Fixed(surface_y),
                    ],
                ),
                Self::Button {
                    serial,
                    time,
                    button,
                    state,
                } => send_as(
                    3,
                    &[
                        wire::Argument::Uint(serial),
                        wire::Argument::Uint(time),
                        wire::Argument::Uint(button),
                        wire::Argument::Uint(state),
                    ],
                ),
                Self::Axis { time, axis, value } => send_as(
                    4,
                    &[
                        wire::Argument::Uint(time),
                        wire::Argument::Uint(axis),
                        wire::Argument::Fixed(value),
                    ],
                ),
                Self::Frame => send_as(5, &[]),
                Self::AxisSource { axis_source } => {
                    send_as(6, &[wire::Argument::Uint(axis_source)])
                }
                Self::AxisStop { time, axis } => {
                    send_as(7, &[wire::Argument::Uint(time), wire::Argument::Uint(axis)])
                }
                Self::AxisDiscrete { axis, discrete } => send_as(
                    8,
                    &[wire::Argument::Uint(axis), wire::Argument::Int(discrete)],
                ),
                Self::AxisValue120 { axis, value120 } => send_as(
                    9,
                    &[wire::Argument::Uint(axis), wire::Argument::Int(value120)],
                ),
                Self::AxisRelativeDirection { axis, direction } => send_as(
                    10,
                    &[wire::Argument::Uint(axis), wire::Argument::Uint(direction)],
                ),
                Self::Warp {
                    surface_x,
                    surface_y,
                } => send_as(
                    11,
                    &[
                        wire::Argument::Fixed(surface_x),
                        wire::Argument::Fixed(surface_y),
                    ],
                ),
            }
        }
    }

    /// `error`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Error {
        /// given wl_surface has another role
        Role = 0,
    }

    impl Error {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::Role,
                _ => return Err(raw),
            })
        }
    }

    /// physical button state
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum ButtonState {
        /// the button is not pressed
        Released = 0,
        /// the button is pressed
        Pressed = 1,
    }

    impl ButtonState {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::Released,
                (1, _) => Self::Pressed,
                _ => return Err(raw),
            })
        }
    }

    /// axis types
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Axis {
        /// vertical axis
        VerticalScroll = 0,
        /// horizontal axis
        HorizontalScroll = 1,
    }

    impl Axis {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::VerticalScroll,
                (1, _) => Self::HorizontalScroll,
                _ => return Err(raw),
            })
        }
    }

    /// axis source types
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum AxisSource {
        /// a physical wheel rotation
        Wheel = 0,
        /// finger on a touch surface
        Finger = 1,
        /// continuous coordinate space
        Continuous = 2,
        /// a physical wheel tilt
        ///
        /// Since version 6.
        WheelTilt = 3,
    }

    impl AxisSource {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::Wheel,
                (1, _) => Self::Finger,
                (2, _) => Self::Continuous,
                (3, 6..) => Self::WheelTilt,
                _ => return Err(raw),
            })
        }
    }

    /// axis relative direction
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum AxisRelativeDirection {
        /// physical motion matches axis direction
        Identical = 0,
        /// physical motion is the inverse of the axis direction
        Inverted = 1,
    }

    impl AxisRelativeDirection {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::Identical,
                (1, _) => Self::Inverted,
                _ => return Err(raw),
            })
        }
    }
}

/// `wl_keyboard`: keyboard input device
pub mod wl_keyboard {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 16;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_keyboard`.
    #[derive(Debug)]
    pub enum Request {
        /// release the keyboard object
        ///
        /// It ends its object. Since version 3.
        Release,
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, _: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::Release,
                _ => return None,
            })
        }
    }

    /// What a `wl_keyboard` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event<'a> {
        /// keyboard mapping
        Keymap {
            /// keymap format
            ///
            /// One of [`wl_keyboard.keymap_format`](super::wl_keyboard::KeymapFormat).
            format: u32,
            /// keymap file descriptor
            fd: std::os::fd::BorrowedFd<'a>,
            /// keymap size, in bytes
            size: u32,
        },
        /// enter event
        Enter {
            /// serial number of the enter event
            serial: u32,
            /// surface gaining keyboard focus
            ///
            /// A [`wl_surface`](super::wl_surface).
            surface: wire::ObjectId,
            /// the keys currently logically down
            keys: &'a [u8],
        },
        /// leave event
        Leave {
            /// serial number of the leave event
            serial: u32,
            /// surface that lost keyboard focus
            ///
            /// A [`wl_surface`](super::wl_surface).
            surface: wire::ObjectId,
        },
        /// key event
        Key {
            /// serial number of the key event
            serial: u32,
            /// timestamp with millisecond granularity
            time: u32,
            /// key that produced the event
            key: u32,
            /// physical state of the key
            ///
            /// One of [`wl_keyboard.key_state`](super::wl_keyboard::KeyState).
            state: u32,
        },
        /// modifier and group state
        Modifiers {
            /// serial number of the modifiers event
            serial: u32,
            /// depressed modifiers
            mods_depressed: u32,
            /// latched modifiers
            mods_latched: u32,
            /// locked modifiers
            mods_locked: u32,
            /// keyboard layout
            group: u32,
        },
        /// repeat rate and delay
        ///
        /// Since version 4.
        RepeatInfo {
            /// the rate of repeating keys in characters per second
            rate: i32,
            /// delay in milliseconds since key down until repeating starts
            delay: i32,
        },
    }

    impl wire::TypedEvent for Event<'_> {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::Keymap { format, fd, size } => send_as(
                    0,
                    &[
                        wire::Argument::Uint(format),
                        wire::Argument::Descriptor(fd),
                        wire::Argument::Uint(size),
                    ],
                ),
                Self::Enter {
                    serial,
                    surface,
                    keys,
                } => send_as(
                    1,
                    &[
                        wire::Argument::Uint(serial),
                        wire::Argument::Object(Some(surface)),
                        wire::Argument::Array(keys),
                    ],
                ),
                Self::Leave { serial, surface } => send_as(
                    2,
                    &[
                        wire::Argument::Uint(serial),
                        wire::Argument::Object(Some(surface)),
                    ],
                ),
                Self::Key {
                    serial,
                    time,
                    key,
                    state,
                } => send_as(
                    3,
                    &[
                        wire::Argument::Uint(serial),
                        wire::Argument::Uint(time),
                        wire::Argument::Uint(key),
                        wire::Argument::Uint(state),
                    ],
                ),
                Self::Modifiers {
                    serial,
                    mods_depressed,
                    mods_latched,
                    mods_locked,
                    group,
                } => send_as(
                    4,
                    &[
                        wire::Argument::Uint(serial),
                        wire::Argument::Uint(mods_depressed),
                        wire::Argument::Uint(mods_latched),
                        wire::Argument::Uint(mods_locked),
                        wire::Argument::Uint(group),
                    ],
                ),
                Self::RepeatInfo { rate, delay } => {
                    send_as(5, &[wire::Argument::Int(rate), wire::Argument::Int(delay)])
                }
            }
        }
    }

    /// keyboard mapping format
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum KeymapFormat {
        /// no keymap; client must understand how to interpret the raw keycode
        NoKeymap = 0,
        /// libxkbcommon compatible, null-terminated string; to determine the xkb keycode, clients must add 8 to the key event keycode
        XkbV1 = 1,
    }

    impl KeymapFormat {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::NoKeymap,
                (1, _) => Self::XkbV1,
                _ => return Err(raw),
            })
        }
    }

    /// physical key state
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum KeyState {
        /// key is not pressed
        Released = 0,
        /// key is pressed
        Pressed = 1,
        /// key was repeated
        ///
        /// Since version 10.
        Repeated = 2,
    }

    impl KeyState {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::Released,
                (1, _) => Self::Pressed,
                (2, 10..) => Self::Repeated,
                _ => return Err(raw),
            })
        }
    }
}

/// `wl_touch`: touchscreen input device
pub mod wl_touch {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 17;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_touch`.
    #[derive(Debug)]
    pub enum Request {
        /// release the touch object
        ///
        /// It ends its object. Since version 3.
        Release,
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, _: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::Release,
                _ => return None,
            })
        }
    }

    /// What a `wl_touch` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event {
        /// touch down event and beginning of a touch sequence
        Down {
            /// serial number of the touch down event
            serial: u32,
            /// timestamp with millisecond granularity
            time: u32,
            /// surface touched
            ///
            /// A [`wl_surface`](super::wl_surface).
            surface: wire::ObjectId,
            /// the unique ID of this touch point
            id: i32,
            /// surface-local x coordinate
            x: wire::Fixed,
            /// surface-local y coordinate
            y: wire::Fixed,
        },
        /// end of a touch event sequence
        Up {
            /// serial number of the touch up event
            serial: u32,
            /// timestamp with millisecond granularity
            time: u32,
            /// the unique ID of this touch point
            id: i32,
        },
        /// update of touch point coordinates
        Motion {
            /// timestamp with millisecond granularity
            time: u32,
            /// the unique ID of this touch point
            id: i32,
            /// surface-local x coordinate
            x: wire::Fixed,
            /// surface-local y coordinate
            y: wire::Fixed,
        },
        /// end of touch frame event
        Frame,
        /// touch session cancelled
        Cancel,
        /// update shape of touch point
        ///
        /// Since version 6.
        Shape {
            /// the unique ID of this touch point
            id: i32,
            /// length of the major axis in surface-local coordinates
            major: wire::Fixed,
            /// length of the minor axis in surface-local coordinates
            minor: wire::Fixed,
        },
        /// update orientation of touch point
        ///
        /// Since version 6.
        Orientation {
            /// the unique ID of this touch point
            id: i32,
            /// angle between major axis and positive surface y-axis in degrees
            orientation: wire::Fixed,
        },
    }

    impl wire::TypedEvent for Event {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::Down {
                    serial,
                    time,
                    surface,
                    id,
                    x,
                    y,
                } => send_as(
                    0,
                    &[
                        wire::Argument::Uint(serial),
                        wire::Argument::Uint(time),
                        wire::Argument::Object(Some(surface)),
                        wire::Argument::Int(id),
                        wire::Argument::Fixed(x),
                        wire::Argument::Fixed(y),
                    ],
                ),
                Self::Up { serial, time, id } => send_as(
                    1,
                    &[
                        wire::Argument::Uint(serial),
                        wire::Argument::Uint(time),
                        wire::Argument::Int(id),
                    ],
                ),
                Self::Motion { time, id, x, y } => send_as(
                    2,
                    &[
                        wire::Argument::Uint(time),
                        wire::Argument::Int(id),
                        wire::Argument::Fixed(x),
                        wire::Argument::Fixed(y),
                    ],
                ),
                Self::Frame => send_as(3, &[]),
                Self::Cancel => send_as(4, &[]),
                Self::Shape { id, major, minor } => send_as(
                    5,
                    &[
                        wire::Argument::Int(id),
                        wire::Argument::Fixed(major),
                        wire::Argument::Fixed(minor),
                    ],
                ),
                Self::Orientation { id, orientation } => send_as(
                    6,
                    &[wire::Argument::Int(id), wire::Argument::Fixed(orientation)],
                ),
            }
        }
    }
}

/// `wl_output`: compositor output region
pub mod wl_output {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 18;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_output`.
    #[derive(Debug)]
    pub enum Request {
        /// release the output object
        ///
        /// It ends its object. Since version 3.
        Release,
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, _: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::Release,
                _ => return None,
            })
        }
    }

    /// What a `wl_output` tells its client.
    #[derive(Clone, Copy, Debug)]
    pub enum Event<'a> {
        /// properties of the output
        Geometry {
            /// x position within the global compositor space
            x: i32,
            /// y position within the global compositor space
            y: i32,
            /// width in millimeters of the output
            physical_width: i32,
            /// height in millimeters of the output
            physical_height: i32,
            /// subpixel orientation of the output
            ///
            /// One of [`wl_output.subpixel`](super::wl_output::Subpixel).
            subpixel: i32,
            /// textual description of the manufacturer
            make: &'a [u8],
            /// textual description of the model
            model: &'a [u8],
            /// additional transformation applied to buffer contents during presentation
            ///
            /// One of [`wl_output.transform`](super::wl_output::Transform).
            transform: i32,
        },
        /// advertise available modes for the output
        Mode {
            /// bitfield of mode flags
            ///
            /// One of [`wl_output.mode`](super::wl_output::Mode).
            flags: u32,
            /// width of the mode in hardware units
            width: i32,
            /// height of the mode in hardware units
            height: i32,
            /// vertical refresh rate in mHz
            refresh: i32,
        },
        /// sent all information about output
        ///
        /// Since version 2.
        Done,
        /// output scaling properties
        ///
        /// Since version 2.
        Scale {
            /// scaling factor of output
            factor: i32,
        },
        /// name of this output
        ///
        /// Since version 4.
        Name {
            /// output name
            name: &'a [u8],
        },
        /// human-readable description of this output
        ///
        /// Since version 4.
        Description {
            /// output description
            description: &'a [u8],
        },
    }

    impl wire::TypedEvent for Event<'_> {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn write<T>(&self, send_as: impl FnOnce(u16, &[wire::Sent<'_>]) -> T) -> T {
            match *self {
                Self::Geometry {
                    x,
                    y,
                    physical_width,
                    physical_height,
                    subpixel,
                    make,
                    model,
                    transform,
                } => send_as(
                    0,
                    &[
                        wire::Argument::Int(x),
                        wire::Argument::Int(y),
                        wire::Argument::Int(physical_width),
                        wire::Argument::Int(physical_height),
                        wire::Argument::Int(subpixel),
                        wire::Argument::Text(Some(make)),
                        wire::Argument::Text(Some(model)),
                        wire::Argument::Int(transform),
                    ],
                ),
                Self::Mode {
                    flags,
                    width,
                    height,
                    refresh,
                } => send_as(
                    1,
                    &[
                        wire::Argument::Uint(flags),
                        wire::Argument::Int(width),
                        wire::Argument::Int(height),
                        wire::Argument::Int(refresh),
                    ],
                ),
                Self::Done => send_as(2, &[]),
                Self::Scale { factor } => send_as(3, &[wire::Argument::Int(factor)]),
                Self::Name { name } => send_as(4, &[wire::Argument::Text(Some(name))]),
                Self::Description { description } => {
                    send_as(5, &[wire::Argument::Text(Some(description))])
                }
            }
        }
    }

    /// subpixel geometry information
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Subpixel {
        /// unknown geometry
        Unknown = 0,
        /// no geometry
        None = 1,
        /// horizontal RGB
        HorizontalRgb = 2,
        /// horizontal BGR
        HorizontalBgr = 3,
        /// vertical RGB
        VerticalRgb = 4,
        /// vertical BGR
        VerticalBgr = 5,
    }

    impl Subpixel {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::Unknown,
                (1, _) => Self::None,
                (2, _) => Self::HorizontalRgb,
                (3, _) => Self::HorizontalBgr,
                (4, _) => Self::VerticalRgb,
                (5, _) => Self::VerticalBgr,
                _ => return Err(raw),
            })
        }
    }

    /// transformation applied to buffer contents
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Transform {
        /// no transform
        Normal = 0,
        /// 90 degrees counter-clockwise
        _90 = 1,
        /// 180 degrees counter-clockwise
        _180 = 2,
        /// 270 degrees counter-clockwise
        _270 = 3,
        /// 180 degree flip around a vertical axis
        Flipped = 4,
        /// flip and rotate 90 degrees counter-clockwise
        Flipped90 = 5,
        /// flip and rotate 180 degrees counter-clockwise
        Flipped180 = 6,
        /// flip and rotate 270 degrees counter-clockwise
        Flipped270 = 7,
    }

    impl Transform {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::Normal,
                (1, _) => Self::_90,
                (2, _) => Self::_180,
                (3, _) => Self::_270,
                (4, _) => Self::Flipped,
                (5, _) => Self::Flipped90,
                (6, _) => Self::Flipped180,
                (7, _) => Self::Flipped270,
                _ => return Err(raw),
            })
        }
    }

    /// mode information
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct Mode(u32);

    impl Mode {
        /// indicates this is the current mode
        pub const CURRENT: Self = Self(1);
        /// indicates this is the preferred mode
        pub const PREFERRED: Self = Self(2);

        /// The meanings of `raw` for an object of this version. `raw` itself if a part of it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            if wire::is_known(raw, version, &[(1, 0x3)]) {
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

/// `wl_region`: region interface
pub mod wl_region {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 19;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_region`.
    #[derive(Debug)]
    pub enum Request {
        /// destroy region
        ///
        /// It ends its object.
        Destroy,
        /// add rectangle to region
        Add {
            /// region-local x coordinate
            x: i32,
            /// region-local y coordinate
            y: i32,
            /// rectangle width
            width: i32,
            /// rectangle height
            height: i32,
        },
        /// subtract rectangle from region
        Subtract {
            /// region-local x coordinate
            x: i32,
            /// region-local y coordinate
            y: i32,
            /// rectangle width
            width: i32,
            /// rectangle height
            height: i32,
        },
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::Destroy,
                1 => Self::Add {
                    x: values.int()?,
                    y: values.int()?,
                    width: values.int()?,
                    height: values.int()?,
                },
                2 => Self::Subtract {
                    x: values.int()?,
                    y: values.int()?,
                    width: values.int()?,
                    height: values.int()?,
                },
                _ => return None,
            })
        }
    }
}

/// `wl_subcompositor`: sub-surface compositing
pub mod wl_subcompositor {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 20;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_subcompositor`.
    #[derive(Debug)]
    pub enum Request {
        /// unbind from the subcompositor interface
        ///
        /// It ends its object.
        Destroy,
        /// give a surface the role sub-surface
        GetSubsurface {
            /// the new sub-surface object ID
            ///
            /// A new [`wl_subsurface`](super::wl_subsurface).
            id: wire::ObjectId,
            /// the surface to be turned into a sub-surface
            ///
            /// A [`wl_surface`](super::wl_surface).
            surface: wire::ObjectId,
            /// the parent surface
            ///
            /// A [`wl_surface`](super::wl_surface).
            parent: wire::ObjectId,
        },
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::Destroy,
                1 => Self::GetSubsurface {
                    id: values.new_object()?,
                    surface: values.object()?,
                    parent: values.object()?,
                },
                _ => return None,
            })
        }
    }

    /// `error`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Error {
        /// the to-be sub-surface is invalid
        BadSurface = 0,
        /// the to-be sub-surface parent is invalid
        BadParent = 1,
    }

    impl Error {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::BadSurface,
                (1, _) => Self::BadParent,
                _ => return Err(raw),
            })
        }
    }
}

/// `wl_subsurface`: sub-surface interface to a wl_surface
pub mod wl_subsurface {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 21;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_subsurface`.
    #[derive(Debug)]
    pub enum Request {
        /// remove sub-surface interface
        ///
        /// It ends its object.
        Destroy,
        /// reposition the sub-surface
        SetPosition {
            /// x coordinate in the parent surface
            x: i32,
            /// y coordinate in the parent surface
            y: i32,
        },
        /// restack the sub-surface
        PlaceAbove {
            /// the reference surface
            ///
            /// A [`wl_surface`](super::wl_surface).
            sibling: wire::ObjectId,
        },
        /// restack the sub-surface
        PlaceBelow {
            /// the reference surface
            ///
            /// A [`wl_surface`](super::wl_surface).
            sibling: wire::ObjectId,
        },
        /// set sub-surface to synchronized mode
        SetSync,
        /// set sub-surface to desynchronized mode
        SetDesync,
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::Destroy,
                1 => Self::SetPosition {
                    x: values.int()?,
                    y: values.int()?,
                },
                2 => Self::PlaceAbove {
                    sibling: values.object()?,
                },
                3 => Self::PlaceBelow {
                    sibling: values.object()?,
                },
                4 => Self::SetSync,
                5 => Self::SetDesync,
                _ => return None,
            })
        }
    }

    /// `error`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Error {
        /// wl_surface is not a sibling or the parent
        BadSurface = 0,
    }

    impl Error {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::BadSurface,
                _ => return Err(raw),
            })
        }
    }
}

/// `wl_fixes`: wayland protocol fixes
pub mod wl_fixes {
    use super::wire;

    /// Its place among [`INTERFACES`](super::INTERFACES).
    pub(crate) const PLACE: usize = 22;

    /// Its messages, as data.
    pub const INTERFACE: &wire::Interface = &super::INTERFACES[PLACE];

    /// What a client asks of a `wl_fixes`.
    #[derive(Debug)]
    pub enum Request {
        /// destroys this object
        ///
        /// It ends its object.
        Destroy,
        /// destroy a wl_registry
        DestroyRegistry {
            /// the registry to destroy
            ///
            /// A [`wl_registry`](super::wl_registry).
            registry: wire::ObjectId,
        },
        /// acknowledge global removal
        ///
        /// Since version 2.
        AckGlobalRemove {
            /// the registry object
            ///
            /// A [`wl_registry`](super::wl_registry).
            registry: wire::ObjectId,
            /// unique name of the global
            name: u32,
        },
    }

    impl<'a> wire::TypedRequest<'a> for Request {
        const INTERFACE: &'static wire::Interface = INTERFACE;

        fn read(opcode: u16, values: &mut wire::Values<'a>) -> Option<Self> {
            Some(match opcode {
                0 => Self::Destroy,
                1 => Self::DestroyRegistry {
                    registry: values.object()?,
                },
                2 => Self::AckGlobalRemove {
                    registry: values.object()?,
                    name: values.uint()?,
                },
                _ => return None,
            })
        }
    }

    /// wl_fixes error values
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    #[repr(u32)]
    pub enum Error {
        /// unknown global or the global is not removed
        InvalidAckRemove = 0,
    }

    impl Error {
        /// The meaning of `raw` for an object of this version. `raw` itself if it has none there.
        pub const fn from_wire(raw: u32, version: u32) -> Result<Self, u32> {
            Ok(match (raw, version) {
                (0, _) => Self::InvalidAckRemove,
                _ => return Err(raw),
            })
        }
    }
}
