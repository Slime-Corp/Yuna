//! Keymaps that the seat's layout does not make: a client's, for its virtual keyboard, and Yuna's
//! own, for characters that no key types.

use std::fmt;
use std::fs::File;
use std::io::{Read, Seek};

use crate::keyboards::Written;
use crate::reader::END;
use crate::xkb::{Context, Keymap, Keysym};

/// The largest keymap a client may give, in bytes. Real ones are tens of kilobytes.
pub const MAX_GIVEN_KEYMAP: usize = 1 << 20;

/// The largest that it may be once written out: four layouts together take some 44 KiB, which Yuna
/// compiles in a millisecond.
pub const MAX_WRITTEN_KEYMAP: usize = 256 << 10;

/// XKB numbers a key 8 higher than Linux.
pub(crate) const XKB_OFFSET: u32 = 8;

/// The first key of a keymap made for characters, as XKB numbers it, and the last, which X11
/// carries.
const FIRST_MADE: u32 = 9;
const LAST_MADE: u32 = 255;

/// Why a client's keymap is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum KeymapRefusal {
    /// It is empty, larger than [`MAX_GIVEN_KEYMAP`], or than [`MAX_WRITTEN_KEYMAP`] once written
    /// out.
    Size = 3,
    /// Its file cannot be read, or is shorter than the client says.
    Unread = 4,
    /// It is no text that XKB compiles.
    Malformed = 5,
    /// It includes a file that is none of XKB's.
    Include = 6,
    /// It was read, and could not be written out for Yuna.
    Unwritten = 7,
    /// Reading it takes too long: its `yuna-keymap` is ended, and gives no exit status.
    Late = 8,
}

impl KeymapRefusal {
    const ALL: [KeymapRefusal; 5] = [
        KeymapRefusal::Size,
        KeymapRefusal::Unread,
        KeymapRefusal::Malformed,
        KeymapRefusal::Include,
        KeymapRefusal::Unwritten,
    ];

    /// The exit status of a `yuna-keymap` that refuses a keymap so.
    pub fn code(self) -> u8 {
        self as u8
    }

    /// The refusal of this exit status, if it is one's.
    pub fn of_code(code: i32) -> Option<KeymapRefusal> {
        let mut all = KeymapRefusal::ALL.into_iter();
        all.find(|refusal| i32::from(refusal.code()) == code)
    }
}

impl fmt::Display for KeymapRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeymapRefusal::Size => {
                write!(
                    f,
                    "a keymap holds 1 to {MAX_GIVEN_KEYMAP} bytes, {MAX_WRITTEN_KEYMAP} at most \
                     once written out"
                )
            }
            KeymapRefusal::Unread => f.write_str("its file cannot be read"),
            KeymapRefusal::Malformed => f.write_str("XKB does not compile it"),
            KeymapRefusal::Include => f.write_str("it includes a file that is none of XKB's"),
            KeymapRefusal::Unwritten => f.write_str("it is not written out whole"),
            KeymapRefusal::Late => f.write_str("reading it takes too long"),
        }
    }
}

impl std::error::Error for KeymapRefusal {}

/// A keymap that did not come from the seat's layout, compiled, with its text as clients are given
/// it.
pub struct GivenKeymap {
    keymap: Keymap,
    text: String,
}

impl GivenKeymap {
    /// The keymap that `yuna-keymap` has read and written in `output`: a client's.
    pub fn from_reader(output: &File) -> Result<GivenKeymap, KeymapRefusal> {
        let mut bytes = Vec::new();
        let mut output = output;
        output
            .rewind()
            .and_then(|()| {
                let most = MAX_WRITTEN_KEYMAP as u64 + 1;
                output.take(most).read_to_end(&mut bytes)
            })
            .map_err(|_| KeymapRefusal::Unwritten)?;
        if bytes.pop() != Some(END) {
            return Err(KeymapRefusal::Unwritten);
        }
        let text = String::from_utf8(bytes).map_err(|_| KeymapRefusal::Unwritten)?;
        GivenKeymap::written(text)
    }

    /// The keymap of `text`, as libxkbcommon writes it.
    ///
    /// A client's own text is read by [`read_keymap`](crate::read_keymap), in another process.
    pub fn written(text: String) -> Result<GivenKeymap, KeymapRefusal> {
        let context = Context::new().ok_or(KeymapRefusal::Malformed)?.quiet();
        let keymap =
            Keymap::from_text(&context, text.as_bytes()).ok_or(KeymapRefusal::Malformed)?;
        Ok(GivenKeymap { keymap, text })
    }

    /// A keymap with a key for each of `keysyms`, which types it with no modifier, and those keys, as
    /// Linux numbers them. None when it has no room for them, or when one has no name in XKB.
    pub fn typing(keysyms: &[Keysym]) -> Option<(GivenKeymap, Vec<u32>)> {
        let codes: Vec<u32> = (FIRST_MADE..=LAST_MADE).take(keysyms.len()).collect();
        if codes.len() < keysyms.len() {
            return None;
        }
        let (mut names, mut symbols) = (String::new(), String::new());
        for (code, keysym) in codes.iter().zip(keysyms) {
            let name = keysym.name().filter(|_| *keysym != Keysym::NO_SYMBOL)?;
            names.push_str(&format!("<K{code}> = {code};\n"));
            symbols.push_str(&format!("key <K{code}> {{ [ {name} ] }};\n"));
        }
        let short = format!(
            "xkb_keymap {{\n\
             xkb_keycodes \"typed\" {{\nminimum = {XKB_OFFSET};\nmaximum = {LAST_MADE};\n{names}}};\n\
             xkb_types \"typed\" {{ include \"complete\" }};\n\
             xkb_compatibility \"typed\" {{ include \"complete\" }};\n\
             xkb_symbols \"typed\" {{\n{symbols}}};\n\
             }};\n"
        );
        let context = Context::new()?.quiet();
        let keymap = Keymap::from_text(&context, short.as_bytes())?;
        let text = keymap.text()?;
        let keys = codes.into_iter().map(|code| code - XKB_OFFSET).collect();
        Some((GivenKeymap { keymap, text }, keys))
    }
}

impl GivenKeymap {
    /// Its text, as clients are given it.
    pub fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn as_written(&self) -> Written<'_> {
        (&self.keymap, &self.text)
    }
}

impl fmt::Debug for GivenKeymap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("GivenKeymap").finish_non_exhaustive()
    }
}
