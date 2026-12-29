//! What a client sends to Yuna's own Wayland wire, any bytes in any pieces, with descriptors: another client is
//! served all along.
#![no_main]

#[path = "../../crates/yuna-wayland/tests/wire/client.rs"]
#[allow(dead_code, reason = "shared with the wire's tests")]
mod client;
#[path = "../../crates/yuna-wayland/tests/wire/compositor.rs"]
#[allow(dead_code, reason = "shared with the wire's tests")]
mod compositor;
#[path = "../../crates/yuna-wayland/tests/wire/fuzzed.rs"]
mod fuzzed;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| fuzzed::replay(bytes));
