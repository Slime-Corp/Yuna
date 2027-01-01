//! Which monitor an EDID names, right, faulty or hostile.

mod fuzzed;
mod made;

use made::{BLOCK, block, repair};
use proptest::prelude::*;
use yuna_kms::Monitor;

const NAME: u8 = 0xfc;
const SERIAL: u8 = 0xff;

fn monitor(model: &str, serial: Option<&str>) -> Option<Monitor> {
    Some(Monitor {
        maker: "YUN".to_owned(),
        product: 0x1234,
        model: model.to_owned(),
        serial: serial.map(str::to_owned),
    })
}

#[test]
fn a_monitor_has_its_name_and_its_serial_number() {
    let edid = block(&[
        (0xfd, b"limits"),
        (NAME, b"LITTLE MOON"),
        (SERIAL, b"MADE-UP-1"),
    ]);
    assert_eq!(
        Monitor::read(&edid),
        monitor("LITTLE MOON", Some("MADE-UP-1"))
    );
    // What follows the first block changes nothing.
    let longer = [&edid[..], &[0x55; BLOCK]].concat();
    assert_eq!(Monitor::read(&longer), Monitor::read(&edid));
}

#[test]
fn numbers_take_the_place_of_what_is_not_told() {
    assert_eq!(
        Monitor::read(&block(&[])),
        monitor("0x1234", Some("0x0001E240"))
    );
    let mut edid = block(&[(NAME, b""), (SERIAL, b"   ")]);
    edid[12..16].fill(0);
    repair(&mut edid);
    assert_eq!(Monitor::read(&edid), monitor("0x1234", None));
}

/// A name of thirteen letters has no end, one that is filled with blanks or zeros loses them, and what is not
/// printable is told by its number.
#[test]
fn a_text_ends_where_it_says_and_stays_one_line() {
    let named = |text: &[u8]| {
        Monitor::read(&block(&[(NAME, text)]))
            .expect("it is whole")
            .model
    };
    assert_eq!(named(b"THIRTEEN LONG"), "THIRTEEN LONG");
    assert_eq!(named(b" MOON 27     "), "MOON 27");
    assert_eq!(named(b"MOON\0\0\0\0\0\0\0\0\0"), "MOON");
    assert_eq!(named(b"MO\xe9N\t2"), "MO\\xe9N\\x092");
}

/// A mode whose bytes look like a name is none, and the first name that holds something counts.
#[test]
fn a_mode_is_not_taken_for_a_name() {
    let mut edid = block(&[
        (NAME, b"A MODE"),
        (NAME, b""),
        (NAME, b"FIRST"),
        (NAME, b"SECOND"),
    ]);
    edid[54] = 1;
    repair(&mut edid);
    assert_eq!(Monitor::read(&edid), monitor("FIRST", Some("0x0001E240")));
}

#[test]
fn a_damaged_edid_names_nobody() {
    let whole = block(&[(NAME, b"MOON")]);
    for length in 0..BLOCK {
        assert_eq!(Monitor::read(&whole[..length]), None, "{length} bytes");
    }
    // One byte changed breaks the sum, wherever it is.
    for at in 0..BLOCK {
        let mut damaged = whole;
        damaged[at] ^= 0x10;
        assert_eq!(Monitor::read(&damaged), None, "byte {at}");
    }
    // A sound sum, but another version, or another beginning.
    for (at, by) in [(18, 1_u8), (1, 1), (0, 1)] {
        let mut other = whole;
        other[at] = other[at].wrapping_add(by);
        other[BLOCK - 1] = other[BLOCK - 1].wrapping_sub(by);
        assert_eq!(Monitor::read(&other), None, "byte {at}");
    }
}

proptest! {
    /// Any bytes name a monitor in a line of text, or none.
    #[test]
    fn any_bytes_give_a_line_of_text_or_nothing(bytes in prop::collection::vec(any::<u8>(), 0..300)) {
        fuzzed::replay(&bytes);
    }
}

/// The seeds of the fuzz target `edid`, and what once broke it.
#[test]
fn the_seeds_of_the_fuzz_target_pass() {
    let seeds = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fuzz/seeds/edid");
    let mut replayed = 0;
    for seed in std::fs::read_dir(seeds).expect("the seeds") {
        fuzzed::replay(&std::fs::read(seed.expect("a file").path()).expect("its bytes"));
        replayed += 1;
    }
    assert!(replayed > 0);
}
