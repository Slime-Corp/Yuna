//! Files damaged at random: an error or settings, never a panic, and always within the limits.

#[path = "common/fuzzed.rs"]
mod fuzzed;

use fuzzed::{check, replay};
use proptest::prelude::*;

const EXAMPLE: &str = include_str!("../../../docs/example.kdl");

/// Pieces of a configuration, which random bytes would never put together.
fn piece() -> impl Strategy<Value = String> {
    prop_oneof![
        prop::sample::select(EXAMPLE.split_whitespace().collect::<Vec<_>>())
            .prop_map(str::to_owned),
        prop::sample::select(vec![
            "{",
            "}",
            ";",
            "\n",
            "=",
            "\"",
            "#true",
            "#null",
            "#inf",
            "-1",
            "1e999",
            "0x",
            "(u8)",
            "/-",
            "+",
            "Mod+",
            "wrap=#true",
            "spring",
            "fixed",
            "proportion",
            "inner=6",
            "off",
            "\\u{0}",
        ])
        .prop_map(str::to_owned),
        "\\PC{0,6}",
    ]
}

proptest! {
    #[test]
    fn random_pieces_never_panic(pieces in prop::collection::vec(piece(), 0..60)) {
        check(&pieces.join(" "));
    }

    #[test]
    fn a_damaged_example_never_panics(
        from in 0..EXAMPLE.len(),
        length in 0..200_usize,
        put in piece(),
    ) {
        // The example is ASCII, so that every byte is a place to cut.
        let end = (from + length).min(EXAMPLE.len());
        check(&format!("{}{put}{}", &EXAMPLE[..from], &EXAMPLE[end..]));
    }
}

/// The seeds of the fuzz target `configuration`, and what once broke it.
#[test]
fn the_seeds_of_the_fuzz_target_pass() {
    let seeds = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fuzz/seeds/configuration"
    );
    let mut replayed = 0;
    for seed in std::fs::read_dir(seeds).expect("the seeds") {
        replay(&std::fs::read(seed.expect("a seed").path()).expect("a seed's bytes"));
        replayed += 1;
    }
    assert!(replayed > 0);
}
