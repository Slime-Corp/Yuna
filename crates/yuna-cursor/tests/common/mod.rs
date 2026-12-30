//! Cursors' files made for the tests; `references/cursor` shares them.

#![allow(dead_code, reason = "each test file uses a part of it")]

use proptest::prelude::*;
use yuna_cursor::Picture;

const PICTURE: u32 = 0xfffd_0002;

/// An entry of a file, with what it leads to.
#[derive(Debug, Clone)]
pub struct Entry {
    pub kind: u32,
    pub size: u32,
    pub picture: Picture,
}

impl Entry {
    pub fn picture(size: u32, picture: Picture) -> Self {
        Self {
            kind: PICTURE,
            size,
            picture,
        }
    }
}

/// A picture of 2 by 2 that `mark` tells from the others.
pub fn picture(mark: u8) -> Picture {
    Picture {
        width: 2,
        height: 2,
        hotspot: (1, 1),
        delay_ms: mark.into(),
        pixels: vec![mark; 16],
    }
}

/// The file that holds these entries, in this order.
pub fn file(entries: &[Entry]) -> Vec<u8> {
    let mut bytes = b"Xcur".to_vec();
    let mut place = 16 + 12 * entries.len();
    write(&mut bytes, &[16, 0x1_0000, entries.len() as u32]);
    for entry in entries {
        write(&mut bytes, &[entry.kind, entry.size, place as u32]);
        place += 36 + entry.picture.pixels.len();
    }
    for entry in entries {
        write_header(&mut bytes, entry);
        bytes.extend(&entry.picture.pixels);
    }
    bytes
}

/// The beginning of a file whose `count` entries, for the size 24, all lead to `picture`; its pixels are left out.
pub fn same_picture_again(picture: &Picture, count: u32) -> Vec<u8> {
    let mut bytes = b"Xcur".to_vec();
    write(&mut bytes, &[16, 0x1_0000, count]);
    for _ in 0..count {
        write(&mut bytes, &[PICTURE, 24, 16 + 12 * count]);
    }
    write_header(&mut bytes, &Entry::picture(24, picture.clone()));
    bytes
}

fn write_header(bytes: &mut Vec<u8>, entry: &Entry) {
    let Picture {
        width,
        height,
        hotspot,
        delay_ms,
        ..
    } = entry.picture;
    let (x, y) = hotspot;
    write(
        bytes,
        &[36, entry.kind, entry.size, 1, width, height, x, y, delay_ms],
    );
}

fn write(bytes: &mut Vec<u8>, numbers: &[u32]) {
    bytes.extend(numbers.iter().flat_map(|number| number.to_le_bytes()));
}

/// An entry, most often a right one.
pub fn entry() -> impl Strategy<Value = Entry> {
    let kind = prop_oneof![8 => Just(PICTURE), 1 => Just(0xfffe_0001)];
    let size = prop::sample::select(vec![1, 12, 24, 24, 32, 48]);
    let hotspot = (0..6u32, 0..6u32);
    (
        kind,
        size,
        0..5u32,
        0..5u32,
        hotspot,
        any::<u32>(),
        any::<u8>(),
    )
        .prop_map(|(kind, size, width, height, (x, y), delay_ms, mark)| {
            // Mostly inside, now and then past the edge or empty.
            let hotspot = (x.min(width + 1), y.min(height + 1));
            let length = width * height * 4;
            let pixels = (0..length).map(|at| mark.wrapping_add(at as u8)).collect();
            Entry {
                kind,
                size,
                picture: Picture {
                    width,
                    height,
                    hotspot,
                    delay_ms,
                    pixels,
                },
            }
        })
}
