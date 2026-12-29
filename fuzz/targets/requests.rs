//! What a client asks of an object of every interface that Yuna's own Wayland wire knows, any arguments, each request
//! read as its type: another client is served all along.
#![no_main]

#[path = "../../crates/yuna-wayland/tests/wire/client.rs"]
#[allow(dead_code, reason = "shared with the wire's tests")]
mod client;
#[path = "../../crates/yuna-wayland/tests/wire/compositor.rs"]
#[allow(dead_code, reason = "shared with the wire's tests")]
mod compositor;
#[path = "../../crates/yuna-wayland/tests/wire/fuzzed.rs"]
#[allow(dead_code, reason = "shared with the target `wire`")]
mod fuzzed;
#[path = "../../crates/yuna-wayland/tests/wire/typed.rs"]
#[allow(dead_code, reason = "shared with the wire's tests")]
mod typed;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    fuzzed::replay_requests(bytes);
});
