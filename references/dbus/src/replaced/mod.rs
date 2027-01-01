//! The client of D-Bus that Yuna had until M2.29, `crates/yuna-mcp/src/dbus`, as it was, from which `uwui-dbus` was
//! written. Kept to compare the two: no program of Yuna's holds it.

#![allow(missing_docs, reason = "kept as it was")]

pub mod connection;
pub mod message;
pub mod names;

pub use connection::{Connection, ConnectionError};
pub use message::{Body, Kind, MAX_MESSAGE, Message, MessageError};
