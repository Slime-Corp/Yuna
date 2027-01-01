//! The kernel's displays: Yuna's own calls to DRM and KMS, without libdrm
//! ([the rule](../../../docs/rules/independence.md)).
//!
//! DRM is the part of the kernel that a graphics card's driver answers through; KMS, the part of DRM that
//! drives monitors. This crate is level 2 of the crate map.
//!
//! - [`Kernel`]: the calls, in Yuna's own types. Nothing else of Yuna knows their numbers.
//! - [`Card`]: the real side, on the file of a display device.
//! - [`Monitor`]: which monitor is plugged in, from its EDID.
//! - [`uapi`]: the kernel's structures and numbers, as its headers give them; `references/kms` compares each
//!   with those headers and with libdrm.
//!
//! # What it promises
//!
//! - **Atomic only**: a change of the display is one [`Request`], taken whole or refused whole. A driver that
//!   cannot is refused by [`Kernel::ask_for_atomic`].
//! - **No call is made unasked**: nothing here has a thread, a timer or a memory of the last state.
//! - **What the kernel gives is bounded**: an array that grows at each call is given up after some tries.
//!
//! It never opens a device: whoever holds the session does, and gives its file.

mod card;
mod edid;
mod kernel;
pub mod uapi;

pub use card::Card;
pub use edid::Monitor;
pub use kernel::{
    BlobId, BufferHandle, Commit, Connection, Connector, ConnectorId, CrtcId, Crtcs, EncoderId,
    Event, Framebuffer, FramebufferId, Kernel, Object, Plane, PlaneId, PlaneLayout, Property,
    PropertyId, Request, Resources, connector_name,
};
