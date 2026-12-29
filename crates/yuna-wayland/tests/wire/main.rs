//! The wire's stories: a client that writes its own bytes, and a compositor that notes what it is told.
//!
//! The answers that libwayland gives to the same bytes are compared in `references/wayland`.

mod bounds;
mod cases;
mod client;
mod compositor;
mod fault_list;
mod faults;
mod fixes;
mod fuzzed;
mod handler;
mod trace;
#[allow(
    dead_code,
    reason = "shared with `references/wayland`, which uses the rest"
)]
mod typed;
