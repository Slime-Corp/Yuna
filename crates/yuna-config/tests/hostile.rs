//! Files damaged at random: an error or settings, never a panic, and always within the limits.

#[path = "common/fuzzed.rs"]
mod fuzzed;

use std::time::{Duration, Instant};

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

/// Texts of nearly the largest size, each made to have one part of the reader search the whole of it again
/// and again. Read in the time of any text of that size, or a file would hold Yuna's start for a minute.
#[test]
fn no_text_takes_long() {
    let long = "a".repeat(700_000);
    let texts = [
        (
            "one key 60,000 times, after a long comment",
            format!(
                "binds {{ /*{long}*/ q {{ close-window; }}\n{}}}",
                "q\n".repeat(60_000)
            ),
        ),
        (
            "one setting 30,000 times, after a long comment",
            format!("layout {{ /*{long}*/ {}}}", "gaps 6\n".repeat(30_000)),
        ),
        (
            "60,000 keys that nothing is near",
            format!("binds {{ {}}}", "Audio_Volume\n".repeat(60_000)),
        ),
        (
            "30,000 actions that nothing is near",
            (0..30_000).fold("binds {".to_owned(), |text, key| {
                let key = char::from_u32(0x4e00 + key).expect("a character");
                format!("{text}{key} {{ workspace-window; }}\n")
            }) + "}",
        ),
        (
            "50,000 settings that nothing is near",
            "window-column-size\n".repeat(50_000),
        ),
        (
            "30,000 monitors",
            (0..30_000)
                .map(|name| format!("output \"{name}\"\n"))
                .collect(),
        ),
        (
            "30,000 variables",
            format!(
                "environment {{ {}}}",
                (0..30_000)
                    .map(|name| format!("V{name} \"\"\n"))
                    .collect::<String>()
            ),
        ),
        (
            "one action with 60,000 properties",
            format!(
                "binds {{ q {{ focus \"left\" {}; }}; }}",
                "wrapped=1 ".repeat(60_000)
            ),
        ),
    ];
    for (name, text) in texts {
        assert!(
            text.len() <= yuna_config::MAX_TEXT,
            "{name}: {}",
            text.len()
        );
        let start = Instant::now();
        assert!(
            yuna_config::read(&text, &|_| Duration::ZERO).is_ok(),
            "{name}"
        );
        let taken = start.elapsed();
        println!("{name}: {taken:?}");
        assert!(taken < Duration::from_secs(10), "{name}: {taken:?}");
    }
}
