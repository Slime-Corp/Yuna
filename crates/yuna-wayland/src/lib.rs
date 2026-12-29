//! Yuna's side of Wayland, the server's.
//!
//! Two parts, until the second takes the place of the library under the first
//! ([the plan](../../../docs/plan/m2.25-waylands-wire.md)): the types, the traits and the adaptor over
//! `wayland-server` that Yuna's protocol modules use; and Yuna's own side of the connection, which no
//! program uses yet ([the rule](../../../docs/rules/independence.md)):
//!
//! - [`wire`]: the messages of each client, read and written, with its objects, its descriptors and
//!   its buffers;
//! - [`protocol`]: the protocols that it speaks, written from their official descriptions;
//! - [`listening`]: the socket where clients come.
//!
//! Yuna's server-side Wayland types, per-protocol dispatch traits, and the single adaptor over
//! `wayland-server`.
//!
//! # What it promises
//!
//! - **Protocol modules name only this crate's types**: [`ClientId`], [`ObjectId`],
//!   [`ObjectHandle`], [`NewObject`], [`Serial`], [`ProtocolError`], and each protocol's requests,
//!   events, errors and value types. None names `wayland-server`, `wayland-protocols` or Smithay.
//! - **One small trait per protocol module**: each protocol defines its own trait (such as
//!   [`layer_shell::LayerShellDispatch`]) that the core implements, so no single trait becomes a
//!   shared `State`.
//! - **State lives in Yuna's store, by handle**: the adaptor attaches no state to `wayland-server`
//!   objects.
//! - **One adaptor**: `wayland_rs` is the only module that names `Dispatch`, `GlobalDispatch`,
//!   `New`, `DataInit` and `Resource`. When M2.25 switches to Yuna's own wire, only this crate
//!   changes underneath the protocol modules.
//!
//! # What it never does
//!
//! - Never holds compositor state or applies changes itself: it translates wire requests into
//!   typed requests, calls the core's trait, and sends the events or protocol errors the core asks
//!   for.
//! - Never uses `unsafe` code.

pub mod layer_shell;
pub mod listening;
pub mod protocol;
mod types;
mod wayland_rs;
pub mod wire;

pub use types::{ClientId, NewObject, ObjectHandle, ObjectId, ProtocolError, Serial};
pub use wayland_rs::{Display, LayerShellGlobal, create_layer_shell_global};

/// What each protocol's `delegate_…!` expands to; not part of the public interface, and no file of
/// `yuna` may name it (`scripts/crate-map.py`).
#[doc(hidden)]
pub mod __wayland_rs {
    pub use crate::wayland_rs::Adaptor;
    pub use wayland_protocols_wlr::layer_shell::v1::server::{
        zwlr_layer_shell_v1::ZwlrLayerShellV1, zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
    };
    pub use wayland_server::backend::ClientId as BackendClientId;
    pub use wayland_server::{
        Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
    };
}
