//! Writes Yuna's code of a Wayland protocol from the protocol's official description, an XML file.
//!
//! [`Protocol::read`] reads a description and refuses one that it does not understand whole, [`check_references`]
//! checks what several say of one another, and [`write()`] gives the Rust code. The program writes the files of
//! `crates/yuna-wayland/src/protocol/`, and this crate's tests refuse that they differ from the descriptions.
//!
//! A tool: no program of Yuna's holds it.

mod model;
mod names;
mod official;
mod read;
mod references;
mod write;

pub use model::{Argument, Entry, Enumeration, Interface, Kind, Message, Protocol};
pub use official::{OFFICIAL, Official, format, generate};
pub use references::check_references;
pub use write::{Unwritable, write, write_test};
