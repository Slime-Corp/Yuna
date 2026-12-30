//! What a cursor's file gives, right, faulty or hostile.

mod common;

use std::io::{self, Cursor, Read, Seek, SeekFrom};

use common::{Entry, file, picture};
use proptest::prelude::*;
use yuna_cursor::{Picture, Refused, read_pictures};

fn read(bytes: &[u8], size: u32) -> Result<Vec<Picture>, Refused> {
    read_pictures(&mut Cursor::new(bytes), size)
}

/// The refusal of a malformed file, in its own words.
fn malformed(bytes: &[u8]) -> &'static str {
    match read(bytes, 24) {
        Err(Refused::Malformed(what)) => what,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_picture_is_read_whole() {
    let arrow = Picture {
        width: 2,
        height: 1,
        hotspot: (1, 0),
        delay_ms: 50,
        pixels: vec![1, 2, 3, 4, 5, 6, 7, 8],
    };
    let bytes = file(&[Entry::picture(24, arrow.clone())]);
    assert_eq!(read(&bytes, 24).unwrap(), [arrow]);
}

#[test]
fn a_picture_keeps_no_more_memory_than_its_pixels() {
    let large = Picture {
        width: 96,
        height: 96,
        pixels: vec![7; 96 * 96 * 4],
        ..picture(0)
    };
    let bytes = file(&[Entry::picture(96, large)]);
    let pixels = &read(&bytes, 96).unwrap()[0].pixels;
    assert_eq!(pixels.capacity(), pixels.len());
}

#[test]
fn the_nearest_size_is_read_with_all_its_pictures_in_their_order() {
    let entries = [
        Entry::picture(24, picture(1)),
        Entry::picture(48, picture(2)),
        Entry::picture(24, picture(3)),
        Entry::picture(48, picture(4)),
    ];
    let bytes = file(&entries);
    let shown = |size| {
        let pictures = read(&bytes, size).unwrap();
        pictures.iter().map(|it| it.delay_ms).collect::<Vec<_>>()
    };
    assert_eq!(shown(1), [1, 3]);
    assert_eq!(shown(35), [1, 3]);
    assert_eq!(shown(36), [1, 3], "of two sizes as near, the file's first");
    assert_eq!(shown(37), [2, 4]);
    assert_eq!(shown(u32::MAX), [2, 4]);
}

#[test]
fn a_file_is_read_again_from_its_beginning() {
    let bytes = file(&[
        Entry::picture(24, picture(1)),
        Entry::picture(48, picture(2)),
    ]);
    let mut again = Cursor::new(&bytes);
    assert_eq!(read_pictures(&mut again, 24).unwrap(), [picture(1)]);
    assert_eq!(read_pictures(&mut again, 48).unwrap(), [picture(2)]);
}

#[test]
fn what_is_no_picture_is_passed_over() {
    let comment = Entry {
        kind: 0xfffe_0001,
        ..Entry::picture(24, picture(1))
    };
    let of_no_size = Entry::picture(0, picture(2));
    let bytes = file(&[comment.clone(), of_no_size, Entry::picture(48, picture(3))]);
    assert_eq!(read(&bytes, 1).unwrap(), [picture(3)]);
    assert_eq!(malformed(&file(&[comment])), "it has no picture");
    assert_eq!(malformed(&file(&[])), "it has no picture");
}

#[test]
fn a_longer_header_is_passed_over() {
    let mut bytes = file(&[Entry::picture(24, picture(1))]);
    // Four bytes more, which move the entry and its picture.
    bytes[4..8].copy_from_slice(&20u32.to_le_bytes());
    let place = u32::from_le_bytes(bytes[24..28].try_into().unwrap()) + 4;
    bytes[24..28].copy_from_slice(&place.to_le_bytes());
    bytes.splice(16..16, [9; 4]);
    assert_eq!(read(&bytes, 24).unwrap(), [picture(1)]);
}

#[test]
fn a_file_that_contradicts_itself_is_refused() {
    let right = file(&[Entry::picture(24, picture(1))]);
    // The numbers of the file: 0 to 3 its header, 4 to 6 its entry, 7 to 15 the picture's header.
    let with = |at: usize, number: u32| {
        let mut bytes = right.clone();
        bytes[at * 4..][..4].copy_from_slice(&number.to_le_bytes());
        bytes
    };
    assert_eq!(malformed(&with(0, 0)), "it does not begin with \"Xcur\"");
    assert_eq!(malformed(&with(1, 15)), "its header is too short");
    assert_eq!(malformed(&with(3, 0x1_0001)), "it has too many entries");
    let not_the_entrys = "a picture is not what its entry says";
    assert_eq!(malformed(&with(8, 0xfffe_0001)), not_the_entrys);
    assert_eq!(malformed(&with(9, 32)), not_the_entrys);
    assert_eq!(malformed(&with(11, 0)), "a picture is empty");
    assert_eq!(malformed(&with(12, 0)), "a picture is empty");
    let outside = "a hotspot is outside its picture";
    assert_eq!(malformed(&with(13, 3)), outside);
    assert_eq!(malformed(&with(14, 3)), outside);
    assert!(read(&with(13, 2), 24).is_ok(), "on its edge, as libXcursor");
}

#[test]
fn a_file_cut_short_anywhere_is_refused() {
    let bytes = file(&[
        Entry::picture(24, picture(1)),
        Entry::picture(24, picture(2)),
    ]);
    for length in 0..bytes.len() {
        let Err(Refused::Unreadable(error)) = read(&bytes[..length], 24) else {
            panic!("cut at {length}");
        };
        assert_eq!(
            error.kind(),
            io::ErrorKind::UnexpectedEof,
            "cut at {length}"
        );
    }
}

/// One faulty picture refuses the file, but only among those of the size read.
#[test]
fn a_faulty_picture_of_another_size_is_not_seen() {
    let faulty = Picture {
        width: 0,
        ..picture(1)
    };
    let bytes = file(&[Entry::picture(24, faulty), Entry::picture(48, picture(2))]);
    assert_eq!(malformed(&bytes), "a picture is empty");
    assert_eq!(read(&bytes, 48).unwrap(), [picture(2)]);
}

/// A file as long as one wants, all of whose bytes past the first ones are 0, that counts what is read of it.
struct Endless {
    begins: Vec<u8>,
    at: u64,
    read: usize,
}

impl Read for Endless {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        let begins = self.begins.get(self.at as usize..).unwrap_or_default();
        to.fill(0);
        let shared = begins.len().min(to.len());
        to[..shared].copy_from_slice(&begins[..shared]);
        self.at += to.len() as u64;
        self.read += to.len();
        Ok(to.len())
    }
}

impl Seek for Endless {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let SeekFrom::Start(at) = to else {
            panic!("{to:?}")
        };
        self.at = at;
        Ok(at)
    }
}

/// 65,536 entries that all name the same picture, of 4 MiB, are 256 GiB of pixels.
#[test]
fn what_a_file_may_ask_for_has_a_bound() {
    let largest = |side| Picture {
        width: side,
        height: side,
        pixels: Vec::new(),
        ..picture(0)
    };
    let mut endless = Endless {
        begins: common::same_picture_again(&largest(1024), 0x1_0000),
        at: 0,
        read: 0,
    };
    assert!(matches!(
        read_pictures(&mut endless, 24),
        Err(Refused::TooLarge)
    ));
    assert!(endless.read < 34 << 20, "{} bytes", endless.read);

    let mut eight = Endless {
        begins: common::same_picture_again(&largest(1024), 8),
        at: 0,
        read: 0,
    };
    assert_eq!(read_pictures(&mut eight, 24).unwrap().len(), 8);

    let too_wide = file(&[Entry::picture(24, largest(1025))]);
    assert!(matches!(read(&too_wide, 24), Err(Refused::TooLarge)));
}

proptest! {
    /// Any bytes are read or refused, without a crash; what is read is whole.
    #[test]
    fn any_file_is_read_or_refused(
        entries in prop::collection::vec(common::entry(), 0..6),
        faults in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 0..4),
        size in 0..64u32,
    ) {
        let mut bytes = file(&entries);
        for (at, byte) in faults {
            let at = at.index(bytes.len());
            bytes[at] = byte;
        }
        if let Ok(pictures) = read(&bytes, size) {
            prop_assert!(!pictures.is_empty());
            for picture in pictures {
                let length = picture.width as usize * picture.height as usize * 4;
                prop_assert_eq!(picture.pixels.len(), length);
                prop_assert!(picture.hotspot.0 <= picture.width && picture.hotspot.1 <= picture.height);
            }
        }
    }
}
