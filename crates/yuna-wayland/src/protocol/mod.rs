//! The protocols that Yuna speaks, as types: their interfaces, requests, events and enumerations.
//!
//! `crates/yuna-wayland-generator` writes each from its official description. An object is an
//! [`ObjectId`](crate::wire::ObjectId), whatever its interface; a number of an enumeration stays a number, which its type's
//! `from_wire` reads, since a client may send any.

pub mod wayland;
pub mod xdg_shell;
