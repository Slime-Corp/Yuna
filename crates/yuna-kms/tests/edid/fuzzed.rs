//! What the fuzz target `edid` runs (`fuzz/`), and the tests on its seeds.

use yuna_kms::Monitor;

use super::made::repair;

/// Reads `bytes` as they are, then with a sound beginning and sum, which chance never gives.
pub fn replay(bytes: &[u8]) {
    check(bytes);
    let mut whole = bytes.to_vec();
    if let Some(block) = whole.first_chunk_mut() {
        repair(block);
        assert!(check(&whole), "a whole block names a monitor");
    }
}

/// Whether `bytes` name a monitor; what they name is one line of text, of a bounded length.
fn check(bytes: &[u8]) -> bool {
    let Some(monitor) = Monitor::read(bytes) else {
        return false;
    };
    let told = [
        Some(&monitor.maker),
        Some(&monitor.model),
        monitor.serial.as_ref(),
    ];
    for text in told.into_iter().flatten() {
        assert!(!text.is_empty() && text.len() <= 13 * 4, "{monitor:?}");
        assert!(
            text.bytes().all(|byte| matches!(byte, b' '..=b'~')),
            "{monitor:?}"
        );
        assert_eq!(text.trim(), text, "{monitor:?}");
    }
    true
}
