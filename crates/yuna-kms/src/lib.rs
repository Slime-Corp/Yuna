//! The kernel's displays: Yuna's own calls to DRM and KMS, without libdrm
//! ([the rule](../../../docs/rules/independence.md)).
//!
//! DRM is the part of the kernel that a graphics card's driver answers through; KMS, the part of DRM that
//! drives monitors. This crate is level 2 of the crate map.
//!
//! - [`Kernel`]: the calls, in Yuna's own types. Nothing else of Yuna knows their numbers.
//! - [`Card`]: the real side, on the file of a display device.
//! - [`Display`]: the backend of the monitors, behind the contract of `yuna-output`
//!   ([the rules](../../../docs/rules/driving-monitors.md)).
//! - [`CardBuffers`]: the buffers that a real card shows, by libgbm.
//! - [`UdevHotplugs`]: what tells that a monitor was plugged in or out, by libudev.
//! - [`played`]: the kernel's side played, for the tests.
//! - [`Monitor`]: which monitor is plugged in, from its EDID.
//! - [`uapi`]: the kernel's structures and numbers, as its headers give them; `references/kms` compares each
//!   with those headers and with libdrm.
//!
//! # What it promises
//!
//! - **Atomic only**: a change of the display is one [`Request`], taken whole or refused whole. A driver that
//!   cannot is refused by [`Kernel::ask_for_atomic`].
//! - **No call is made unasked**: nothing here has a thread nor a timer. [`Kernel`] remembers nothing; [`Display`], what it drives.
//! - **What the kernel gives is bounded**: an array that grows at each call is given up after some tries.
//!
//! It never opens a display: whoever holds the session does, and gives its file. libgbm and libudev are loaded when
//! [`CardBuffers`] and [`UdevHotplugs`] are made, never before.

mod buffers;
mod card;
mod display;
mod edid;
mod hotplugs;
mod kernel;
mod library;
pub mod played;
/// What Yuna wrote of the headers of libgbm and libudev, by library; `references/kms` compares each with them.
#[doc(hidden)]
pub mod libraries {
    pub use crate::buffers::{GBM_FUNCTIONS, GBM_NUMBERS};
    pub use crate::hotplugs::UDEV_FUNCTIONS;
    pub use crate::library::Function;
}
pub mod uapi;

pub use buffers::CardBuffers;
pub use card::Card;
pub use display::{Buffer, Buffers, Display};
pub use edid::Monitor;
pub use hotplugs::{Hotplugs, UdevHotplugs};
pub use kernel::{
    BlobId, BufferHandle, Commit, Connection, Connector, ConnectorId, CrtcId, Crtcs, EncoderId,
    Event, Framebuffer, FramebufferId, Kernel, Object, Plane, PlaneId, PlaneLayout, Property,
    PropertyId, Request, Resources, connector_name,
};
