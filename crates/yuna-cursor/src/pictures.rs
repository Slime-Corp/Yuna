//! One cursor's file, in the format of libXcursor, which every theme for X11 and Wayland uses.
//!
//! Its numbers are of 32 bits, the lowest byte first: a header (`Xcur`, its own length, a version, the count of entries),
//! then the entries (a type, a subtype, a place in the file). An entry of the type *picture* has as its subtype the size
//! that the picture is for, and at its place a header of its own, then the pixels. Several pictures for one size are the
//! frames of an animation.

use std::fmt;
use std::io::{self, Read, Seek, SeekFrom};

const MAGIC: u32 = u32::from_le_bytes(*b"Xcur");
/// What libXcursor's own header holds; a longer one is of a later version, whose rest is skipped.
const HEADER_LENGTH: u32 = 16;
const PICTURE: u32 = 0xfffd_0002;
/// As libXcursor.
const MOST_ENTRIES: u32 = 0x1_0000;
/// The bytes of a picture's own header: its length, its type, its subtype, its version, its width, its height, its
/// hotspot's two coordinates, its delay.
const PICTURE_HEADER_LENGTH: usize = 9 * 4;
/// The largest side of a picture that is read, in pixels: eight times the largest that the themes known have, 128.
/// libXcursor takes 32,767.
pub const LARGEST_SIDE: u32 = 1024;
/// The most bytes that the pixels of one cursor take, all its pictures together: some 128 of 256 by 256.
const MOST_BYTES: usize = 32 << 20;

/// One picture of a cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// Its width, in pixels, one at least.
    pub width: u32,
    /// Its height, in pixels, one at least.
    pub height: u32,
    /// The place in it that is the pointer's own, from its upper left corner; at most its width and its height.
    pub hotspot: (u32, u32),
    /// For how long an animation shows it, in milliseconds, as the file says it: 0 is not refused.
    pub delay_ms: u32,
    /// Its pixels, row by row without a gap, of 4 bytes each: blue, green, red, alpha, the colours already multiplied by
    /// alpha. It is Wayland's `argb8888`.
    pub pixels: Vec<u8>,
}

/// Why a file gives no cursor.
#[derive(Debug)]
pub enum Refused {
    /// The system did not let it be read; or it is shorter than it says
    /// ([`UnexpectedEof`](io::ErrorKind::UnexpectedEof)).
    Unreadable(io::Error),
    /// It is not of the format, or contradicts itself: what is wrong.
    Malformed(&'static str),
    /// It asks for more memory than a cursor may take.
    TooLarge,
}

impl fmt::Display for Refused {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable(error) => write!(to, "it cannot be read: {error}"),
            Self::Malformed(what) => write!(to, "it is not a cursor's file: {what}"),
            Self::TooLarge => write!(to, "its pictures are too large"),
        }
    }
}

impl std::error::Error for Refused {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Unreadable(error) => Some(error),
            Self::Malformed(_) | Self::TooLarge => None,
        }
    }
}

impl From<io::Error> for Refused {
    fn from(error: io::Error) -> Self {
        Self::Unreadable(error)
    }
}

/// The pictures of a cursor's `file` for the size nearest to `size` that it has, the first of two as near; one at least,
/// in the order of the file.
///
/// It reads those alone: a theme's file may hold 11 sizes. As libXcursor does, it refuses the whole file when one of them
/// is faulty, and takes no notice of the other sizes. It differs on purpose in two things: it refuses a picture of more
/// than 1,024 pixels a side, or pictures of more than 32 MiB together; and it never takes the size 0, which libXcursor may
/// choose and then refuse.
pub fn read_pictures(file: &mut (impl Read + Seek), size: u32) -> Result<Vec<Picture>, Refused> {
    let mut nearest = None;
    let mut places = Vec::new();
    let entries = read_entries(file)?;
    let of_pictures = entries.iter().filter_map(|entry| match *entry {
        [PICTURE, its_size, place] if its_size != 0 => Some((its_size, place)),
        _ => None,
    });
    for (its_size, place) in of_pictures {
        if nearest.is_none_or(|nearest: u32| its_size.abs_diff(size) < nearest.abs_diff(size)) {
            nearest = Some(its_size);
            places.clear();
        }
        if nearest == Some(its_size) {
            places.push(place);
        }
    }
    let nearest = nearest.ok_or(Refused::Malformed("it has no picture"))?;
    let mut room = MOST_BYTES;
    let pictures = places.iter();
    pictures
        .map(|&place| read_picture(file, nearest, place, &mut room))
        .collect()
}

/// The file's entries: a type, a subtype and a place each.
fn read_entries(file: &mut (impl Read + Seek)) -> Result<Vec<[u32; 3]>, Refused> {
    file.seek(SeekFrom::Start(0))?;
    let [magic, header_length, _version, count] = numbers(&read_bytes::<16>(file)?);
    if magic != MAGIC {
        return Err(Refused::Malformed("it does not begin with \"Xcur\""));
    }
    if header_length < HEADER_LENGTH {
        return Err(Refused::Malformed("its header is too short"));
    }
    if count > MOST_ENTRIES {
        return Err(Refused::Malformed("it has too many entries"));
    }
    file.seek(SeekFrom::Start(header_length.into()))?;
    let bytes = read_up_to(file, count as usize * 12)?;
    let (entries, _) = bytes.as_chunks::<12>();
    Ok(entries.iter().map(|entry| numbers(entry)).collect())
}

/// The picture at `place`, for the size `size`, whose pixels fit in `room`, which it lowers.
fn read_picture(
    file: &mut (impl Read + Seek),
    size: u32,
    place: u32,
    room: &mut usize,
) -> Result<Picture, Refused> {
    file.seek(SeekFrom::Start(place.into()))?;
    let header = read_bytes::<PICTURE_HEADER_LENGTH>(file)?;
    let [_, kind, its_size, _, width, height, x, y, delay_ms] = numbers(&header);
    if (kind, its_size) != (PICTURE, size) {
        return Err(Refused::Malformed("a picture is not what its entry says"));
    }
    if width == 0 || height == 0 {
        return Err(Refused::Malformed("a picture is empty"));
    }
    if x > width || y > height {
        return Err(Refused::Malformed("a hotspot is outside its picture"));
    }
    if width > LARGEST_SIDE || height > LARGEST_SIDE {
        return Err(Refused::TooLarge);
    }
    let length = width as usize * height as usize * 4;
    *room = room.checked_sub(length).ok_or(Refused::TooLarge)?;
    Ok(Picture {
        width,
        height,
        hotspot: (x, y),
        delay_ms,
        pixels: read_up_to(file, length)?,
    })
}

fn read_bytes<const LENGTH: usize>(file: &mut impl Read) -> io::Result<[u8; LENGTH]> {
    let mut bytes = [0; LENGTH];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// The next `length` bytes, for which a file cut short takes no more memory than about twice what it has.
fn read_up_to(file: &mut impl Read, length: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(length as u64).read_to_end(&mut bytes)?;
    if bytes.len() < length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    // `read_to_end` may have taken twice as much, which a picture kept would keep.
    bytes.shrink_to_fit();
    Ok(bytes)
}

/// The `COUNT` numbers of `bytes`, which has four bytes for each.
fn numbers<const COUNT: usize>(bytes: &[u8]) -> [u32; COUNT] {
    std::array::from_fn(|at| {
        let its_bytes = bytes[at * 4..][..4].try_into().expect("four bytes");
        u32::from_le_bytes(its_bytes)
    })
}
