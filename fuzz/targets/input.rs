//! Steps of several devices, windows, popups and drags on the rules of a seat alone
//! (`crates/yuna-seat`), with programs that stop reading and without. The steps, and what must hold
//! after each, are its property tests' (`crates/yuna-seat/tests/common`).
#![no_main]

/// The tests' own module, where it is.
#[path = "../../crates/yuna-seat/tests/common/mod.rs"]
#[allow(
    dead_code,
    reason = "the tests read how far the steps reach; a target does not"
)]
mod common;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    let (steps, _) = bytes.as_chunks();
    common::frozen_or_not(steps);
});
