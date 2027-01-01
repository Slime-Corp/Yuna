//! Yuna and libdisplay-info name the same monitor from the same EDID.

#[path = "../../../crates/yuna-kms/tests/edid/made.rs"]
#[allow(dead_code, reason = "shared with the tests of the EDID")]
mod made;

use made::{BLOCK, block, repair};
use proptest::prelude::*;
use yuna_kms::Monitor;

/// Fails unless both read `edid` alike. They differ on purpose by the blanks around a text, which Yuna takes off, and by
/// a text of blanks alone, which it passes over: libdisplay-info is given an EDID without those.
fn compare(what: &str, edid: &[u8]) {
    let theirs = yuna_kms_reference::monitor(&without_blank_texts(edid)).map(|theirs| Monitor {
        model: theirs.model.trim_matches(' ').to_owned(),
        serial: theirs
            .serial
            .map(|serial| serial.trim_matches(' ').to_owned()),
        ..theirs
    });
    assert_eq!(Monitor::read(edid), theirs, "{what}");
}

/// `edid` with each name and each serial number of blanks alone made an empty descriptor, its sum as right or wrong as
/// it was.
fn without_blank_texts(edid: &[u8]) -> Vec<u8> {
    const EMPTY: u8 = 0x10;
    let mut edid = edid.to_vec();
    let Some(block) = edid.first_chunk_mut::<BLOCK>() else {
        return edid;
    };
    for at in [54, 72, 90, 108] {
        let text = block[at + 5..at + 18]
            .split(|byte| matches!(byte, b'\n' | 0))
            .next()
            .unwrap_or_default();
        let blank = !text.is_empty() && text.iter().all(|byte| *byte == b' ');
        let kind = block[at + 3];
        if block[at..at + 2] == [0, 0] && matches!(kind, 0xfc | 0xff) && blank {
            block[at + 3] = EMPTY;
            block[BLOCK - 1] = block[BLOCK - 1].wrapping_add(kind.wrapping_sub(EMPTY));
        }
    }
    edid
}

/// The EDIDs of real monitors that libdisplay-info's own tests read, by their file's name.
fn real_ones() -> Vec<(String, Vec<u8>)> {
    let folder = std::env::var("YUNA_LIBDISPLAY_INFO_EDIDS").expect("`nix develop` sets it");
    let files = std::fs::read_dir(folder)
        .expect("the EDIDs")
        .map(|file| file.expect("a file").path());
    let edids = files.filter(|path| path.extension().is_some_and(|kind| kind == "edid"));
    let read = edids.map(|path| {
        let bytes = std::fs::read(&path).expect("its bytes");
        (path.display().to_string(), bytes)
    });
    read.collect()
}

#[test]
fn real_monitors_have_the_same_names() {
    let edids = real_ones();
    assert!(edids.len() >= 30, "{} EDIDs", edids.len());
    let named = edids
        .iter()
        .filter(|(_, edid)| Monitor::read(edid).is_some())
        .count();
    assert!(named >= 30, "{named} are read");
    for (file, edid) in &edids {
        compare(file, edid);
    }
}

/// Each byte of each real first block changed, its sum made right again or left wrong.
#[test]
fn real_ones_damaged_are_read_or_refused_alike() {
    for (file, edid) in real_ones() {
        let whole: [u8; BLOCK] = *edid.first_chunk().expect("a block");
        for at in 0..BLOCK {
            for by in [0x01, 0x20, 0x80] {
                let mut damaged = whole;
                damaged[at] ^= by;
                compare(&file, &damaged);
                repair(&mut damaged);
                compare(&file, &damaged);
            }
        }
    }
}

/// Any bytes, or those that the reading treats apart.
fn byte() -> impl Strategy<Value = u8> {
    prop_oneof![
        any::<u8>(),
        prop::sample::select(b"  \n\0\tA\\\x7f\x80".to_vec())
    ]
}

proptest! {
    #[test]
    fn random_ones_are_read_alike(
        mut edid in prop::collection::vec(any::<u8>(), BLOCK),
        texts in prop::collection::vec((0xfa..=0xff_u8, prop::collection::vec(byte(), 0..=13)), 0..=4),
        whole in any::<bool>(),
    ) {
        compare("random bytes", &edid);
        if let Some(block) = edid.first_chunk_mut() {
            repair(block);
        }
        compare("random bytes of a right sum", &edid);
        let texts: Vec<_> = texts.iter().map(|(kind, text)| (*kind, text.as_slice())).collect();
        let named = block(&texts);
        compare("random texts", if whole { &named } else { &named[..BLOCK - 1] });
    }
}
