//! Random sequences of all that a seat is told, on a small world of windows, popups and devices
//! (`common/`), which checks after each step that every client is told what follows from what it was
//! told before, and that one that reads knows what is true.
//!
//! Each sequence runs twice, with clients that stop reading at times and with clients that always
//! read: they must end alike, with the same presses at the same places and the same drops.
//!
//! `PROPTEST_CASES` gives the number of sequences, [`CASES`] without it.

mod common;

use std::cell::RefCell;

use common::{Reach, Step};
use proptest::prelude::*;
use proptest::test_runner::{FileFailurePersistence, TestRunner};

/// Enough for each rare step to happen many times, in about a second.
const CASES: u32 = 4_096;

#[test]
fn a_client_that_was_frozen_ends_as_one_that_read_everything() {
    let reach = RefCell::new(Reach::default());
    let mut config = ProptestConfig::with_failure_persistence(FileFailurePersistence::Direct(
        "tests/properties.proptest-regressions",
    ));
    if std::env::var_os("PROPTEST_CASES").is_none() {
        config.cases = CASES;
    }
    let mut runner = TestRunner::new(config);
    let sequences = prop::collection::vec(any::<Step>(), 0..150);
    let ran = runner.run(&sequences, |steps| {
        reach.borrow_mut().add(common::frozen_or_not(&steps));
        Ok(())
    });
    if let Err(failure) = ran {
        panic!("{failure}");
    }
    // Random steps that never grab nor drag would pass too.
    let Reach {
        grabs,
        nested_grabs,
        borrowed,
        dismissals,
        drags,
        drops,
        enters_again,
        ends,
        withheld,
        pinches,
        cancels,
        touches_that_dismiss,
    } = reach.into_inner();
    println!(
        "{grabs} popups' grabs, {nested_grabs} nested, {borrowed} borrowing the keyboard, {dismissals} dismissed; {drags} drags, \
         {drops} dropped; {enters_again} enters again for a keymap; all ended {ends} times; \
         {withheld} steps withheld; {pinches} pinches, {cancels} touches cancelled, \
         {touches_that_dismiss} that dismissed popups"
    );
    for reached in [
        grabs,
        nested_grabs,
        borrowed,
        dismissals,
        drags,
        drops,
        enters_again,
        ends,
        withheld,
        pinches,
        cancels,
        touches_that_dismiss,
    ] {
        assert!(reached > 0);
    }
}

/// Runs each seed as the weekly fuzzing does: what once broke a seat is among them.
#[test]
fn the_input_targets_seeds_break_nothing() {
    let seeds = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fuzz/seeds/input");
    let mut reach = Reach::default();
    for entry in std::fs::read_dir(seeds).expect("the target's seeds") {
        let bytes = std::fs::read(entry.expect("a seed").path()).expect("its bytes");
        let (steps, _) = bytes.as_chunks();
        reach.add(common::frozen_or_not(steps));
    }
    assert!(reach.nested_grabs > 0 && reach.drops > 0 && reach.enters_again > 0);
}
