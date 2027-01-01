//! EDIDs made for the tests.

/// The length of a block.
pub const BLOCK: usize = 128;

/// A monitor's first block: maker `YUN`, model 0x1234, serial number 0x0001E240, and up to four descriptors of text,
/// each a kind and its thirteen bytes, filled as the standard says.
pub fn block(descriptors: &[(u8, &[u8])]) -> [u8; BLOCK] {
    let mut block = [0; BLOCK];
    block[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
    let maker = u16::from(b'Y' - b'@') << 10 | u16::from(b'U' - b'@') << 5 | u16::from(b'N' - b'@');
    block[8..10].copy_from_slice(&maker.to_be_bytes());
    block[10..12].copy_from_slice(&0x1234_u16.to_le_bytes());
    block[12..16].copy_from_slice(&0x0001_e240_u32.to_le_bytes());
    block[18..20].copy_from_slice(&[1, 4]);
    for (at, (kind, text)) in descriptors.iter().enumerate() {
        let descriptor = &mut block[54 + 18 * at..][..18];
        descriptor[3] = *kind;
        descriptor[5..].fill(b' ');
        descriptor[5..][..text.len()].copy_from_slice(text);
        if text.len() < 13 {
            descriptor[5 + text.len()] = b'\n';
        }
    }
    repair(&mut block);
    block
}

/// Gives a first block its beginning, its version and its sum, whatever the rest.
pub fn repair(block: &mut [u8; BLOCK]) {
    block[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
    block[18] = 1;
    let sum = block[..BLOCK - 1]
        .iter()
        .fold(0_u8, |sum, byte| sum.wrapping_add(*byte));
    block[BLOCK - 1] = sum.wrapping_neg();
}
