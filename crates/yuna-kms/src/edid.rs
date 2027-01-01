//! Which monitor it is, from its EDID: the block of data that a monitor gives the card when it is plugged in.
//!
//! Only its identity is read: its modes and its size come from the kernel, which reads the rest. The bytes come from
//! outside the machine, so that none of them is trusted.

use std::fmt::Write as _;

/// The length of the first block, which holds the identity; those that follow it do not matter here.
const BLOCK: usize = 128;
/// What the first block begins with.
const HEADER: [u8; 8] = [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0];
/// Where the first of the four descriptors begins, and the length of each.
const DESCRIPTORS: usize = 54;
const DESCRIPTOR: usize = 18;
/// The kinds of the descriptors that hold a name and a serial number, as text.
const NAME: u8 = 0xfc;
const SERIAL: u8 = 0xff;

/// A monitor, as its EDID tells it. It does not depend on the card's connector, but some monitors tell another on each
/// of their own sockets, and two of one model may tell the same: some makers give each the same serial number, or none.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Monitor {
    /// Its maker, by the three letters that the PNP registry gave it: `GSM` for LG. A faulty EDID may hold three other
    /// characters.
    pub maker: String,
    /// Its maker's number for the model: two models may have one name.
    pub product: u16,
    /// Its name, or `product`, `0x5B7F`, when it tells no name.
    pub model: String,
    /// Its serial number, as text or as a number, `0x0001E240`; none when it tells neither.
    pub serial: Option<String>,
}

impl Monitor {
    /// Reads `edid`. None when its first block is cut short, of another version than 1, or damaged.
    pub fn read(edid: &[u8]) -> Option<Monitor> {
        let block: &[u8; BLOCK] = edid.first_chunk()?;
        let sum = block.iter().fold(0_u8, |sum, byte| sum.wrapping_add(*byte));
        if !block.starts_with(&HEADER) || block[18] != 1 || sum != 0 {
            return None;
        }
        let maker = u16::from_be_bytes([block[8], block[9]]);
        let letter = |shift: u16| char::from(b'@' + (maker >> shift & 0x1f) as u8);
        let product = u16::from_le_bytes([block[10], block[11]]);
        let serial = u32::from_le_bytes([block[12], block[13], block[14], block[15]]);
        Some(Monitor {
            maker: [10, 5, 0].map(letter).iter().collect(),
            product,
            model: text(block, NAME).unwrap_or_else(|| format!("0x{product:04X}")),
            serial: text(block, SERIAL)
                .or_else(|| (serial != 0).then(|| format!("0x{serial:08X}"))),
        })
    }
}

/// The text of the first descriptor of `kind` that holds one, without the blanks around it. A byte that is not
/// printable ASCII is written `\x80`, so that what is told is one line.
fn text(block: &[u8; BLOCK], kind: u8) -> Option<String> {
    let (descriptors, _) = block[DESCRIPTORS..BLOCK - 2].as_chunks::<DESCRIPTOR>();
    descriptors
        .iter()
        // One that begins with other than two zeros is a mode.
        .filter(|descriptor| descriptor[..2] == [0, 0] && descriptor[3] == kind)
        .map(|descriptor| {
            let told = descriptor[5..]
                .split(|byte| matches!(byte, b'\n' | 0))
                .next();
            let mut text = String::new();
            for byte in told.unwrap_or_default() {
                if matches!(byte, b' '..=b'~') {
                    text.push(char::from(*byte));
                } else {
                    write!(text, "\\x{byte:02x}").expect("a text takes all");
                }
            }
            text.trim_matches(' ').to_owned()
        })
        .find(|text| !text.is_empty())
}
