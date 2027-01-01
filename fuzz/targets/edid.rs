//! What a monitor tells of itself, any bytes: an identity in a line of text, or none.
#![no_main]

#[path = "../../crates/yuna-kms/tests/edid/fuzzed.rs"]
mod fuzzed;
#[path = "../../crates/yuna-kms/tests/edid/made.rs"]
#[allow(dead_code, reason = "shared with the tests of the EDID")]
mod made;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| fuzzed::replay(bytes));
