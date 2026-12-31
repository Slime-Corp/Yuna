//! What each client reads of the same faulty bytes, cut, changed or random: the same message, or a refusal by both, but
//! for what uwui's refuses on purpose, by the reasons that it gives.

mod both;

use both::{bodies, messages, names, texts};
use proptest::prelude::*;
use yuna_dbus_reference::{Reading, replaced};

/// Why uwui's client refuses a header that the former one read: the rules of names and paths, which hold for what comes as
/// for what is sent, a field given twice or of code 0, and a header past 64 KiB.
const STRICTER: [&str; 8] = [
    "is not a valid",
    "that the bus keeps for itself",
    "that comes twice",
    "of code 0",
    "longer than 64 KiB",
    // zbus reads a header's variant of several types, `su`, as one structure.
    "of a wrong type",
    "a reply serial of 0",
    "a signature longer than 255 bytes",
];

/// Compares what the clients read of `bytes`.
fn compare(bytes: &[u8]) -> Result<(), TestCaseError> {
    let replaced = replaced::Message::decode(bytes);
    let uwui = uwui_dbus::Message::decode(bytes);
    let (old, new) = match (&replaced, &uwui) {
        (Ok(old), Ok(new)) => (Reading::of_replaced(old), Reading::of_uwui(new)),
        (Err(_), Err(_)) => return Ok(()),
        (Ok(_), Err(why)) => {
            let why = why.to_string();
            prop_assert!(
                STRICTER.iter().any(|reason| why.contains(reason)),
                "uwui's alone refuses: {why}"
            );
            return Ok(());
        }
        // It dropped a message that announces file descriptors.
        (Err(why), Ok(_)) => {
            prop_assert!(
                why.to_string().contains("file descriptors"),
                "the former client alone refuses: {why}"
            );
            return Ok(());
        }
    };
    prop_assert_eq!(&old.header, &new.header);
    if new.reply_serial.is_some() {
        prop_assert_eq!(old.reply_serial, new.reply_serial);
    }
    // uwui's reads nothing that the former client did not, nor otherwise.
    for (signature, value) in &new.bodies {
        prop_assert_eq!(Some(value), old.bodies.get(signature), "{}", signature);
    }
    // And no less, but for arguments that come as one structure, which Yuna asks of nothing.
    let signature = uwui
        .as_ref()
        .map(uwui_dbus::Message::signature)
        .unwrap_or_default();
    for signature_read in old.bodies.keys() {
        prop_assert!(
            new.bodies.contains_key(signature_read) || signature.starts_with('('),
            "uwui's does not read {signature_read:?} of a body of {signature:?}"
        );
    }
    Ok(())
}

/// `bytes` with the two lengths of its header made theirs, so that its fields and its body are read.
fn framed(mut bytes: Vec<u8>) -> Vec<u8> {
    let big_endian = bytes[0] == b'B';
    let fields = [bytes[12], bytes[13], bytes[14], bytes[15]];
    let fields = if big_endian {
        u32::from_be_bytes(fields)
    } else {
        u32::from_le_bytes(fields)
    };
    let fields = fields as usize % (bytes.len() - 15);
    let body_start = (16 + fields).next_multiple_of(8);
    bytes.resize(bytes.len().max(body_start), 0);
    let body = bytes.len() - body_start;
    for (at, length) in [(4, body), (12, fields)] {
        let length = u32::try_from(length).expect("a short message");
        bytes[at..at + 4].copy_from_slice(&if big_endian {
            length.to_be_bytes()
        } else {
            length.to_le_bytes()
        });
    }
    bytes
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2048))]

    #[test]
    fn a_message_broken_anywhere_is_read_alike(
        names in names(),
        texts in texts(),
        numbers in proptest::collection::vec(any::<u32>(), 0..4),
        shape in any::<prop::sample::Index>(),
        kind in 0_usize..4,
        changes in proptest::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 0..4),
        cut in proptest::option::of(any::<prop::sample::Index>()),
        reframed in any::<bool>(),
    ) {
        let bodies = bodies(&texts, &numbers, 0.5);
        let message = &messages(&names, &bodies[shape.index(bodies.len())], 0)[kind];
        let Ok(mut bytes) = message.uwui.encode(9) else {
            return Ok(());
        };
        for (at, byte) in changes {
            let at = at.index(bytes.len());
            bytes[at] = byte;
        }
        if let Some(cut) = cut {
            bytes.truncate(cut.index(bytes.len()));
        }
        compare(&bytes)?;
        if reframed && bytes.len() >= 16 {
            compare(&framed(bytes))?;
        }
    }

    #[test]
    fn random_bytes_in_a_whole_frame_are_read_alike(
        order in prop_oneof![Just(b'l'), Just(b'B')],
        kind in 0_u8..6,
        rest in proptest::collection::vec(prop_oneof![3 => 0_u8..12, 1 => any::<u8>()], 14..200),
    ) {
        let mut bytes = vec![order, kind];
        bytes.extend(rest);
        bytes[3] = 1;
        compare(&framed(bytes))?;
    }
}

/// The seeds of the fuzz targets, one of which once broke the former client.
#[test]
fn the_fuzz_targets_seeds_are_read_alike() {
    let seeds = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fuzz/seeds/dbus_message");
    let mut read = 0;
    for seed in std::fs::read_dir(seeds).expect("the target's seeds") {
        let bytes = std::fs::read(seed.expect("a seed").path()).expect("a seed's bytes");
        compare(&bytes).expect("read alike");
        read += 1;
    }
    assert!(read > 0, "no seed");
}
