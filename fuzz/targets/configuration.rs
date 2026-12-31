//! A configuration file, any bytes: settings that a session can start from, or an error at its place.
#![no_main]

#[path = "../../crates/yuna-config/tests/common/fuzzed.rs"]
#[allow(dead_code, reason = "shared with yuna-config's tests")]
mod fuzzed;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| fuzzed::replay(bytes));
