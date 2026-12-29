//! Yuna's own server side of Wayland's protocol, which no program of Yuna's uses yet: it is written
//! beside the library that it is to replace, and takes its place once it has proved itself
//! ([the rule](../../../docs/rules/independence.md), [the plan](../../../docs/plan/m2.25-waylands-wire.md)).
//!
//! - [`wire`]: the messages of each client, read and written, with its objects, its descriptors and
//!   its buffers.

pub mod wire;
