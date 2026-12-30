//! Keymaps that the seat's layout does not make: a client's, for its virtual keyboard, and Yuna's
//! own, for characters that no key types.

use std::fmt;
use std::fs::File;
use std::os::unix::fs::FileExt;

use xkbcommon::xkb::{self, Keysym};

/// The largest keymap a client may give, in bytes. Real ones are tens of kilobytes; the bound keeps
/// a client from making Yuna read and compile megabytes at once.
pub const MAX_GIVEN_KEYMAP: usize = 1 << 20;

/// XKB numbers a key 8 higher than Linux.
pub(crate) const XKB_OFFSET: u32 = 8;

/// The first key of a keymap made for characters, as XKB numbers it, and the last, which X11
/// carries.
const FIRST_MADE: u32 = 9;
const LAST_MADE: u32 = 255;

/// Why a client's keymap is refused.
#[derive(Debug)]
pub enum KeymapRefusal {
    /// It is empty, or larger than [`MAX_GIVEN_KEYMAP`].
    Size(usize),
    /// Its file cannot be read, or is shorter than the client says.
    Unread(std::io::Error),
    /// It is no text that XKB compiles.
    Malformed,
}

impl fmt::Display for KeymapRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeymapRefusal::Size(size) => write!(
                f,
                "a keymap of {size} bytes, where one holds 1 to {MAX_GIVEN_KEYMAP}"
            ),
            KeymapRefusal::Unread(why) => write!(f, "a keymap that cannot be read: {why}"),
            KeymapRefusal::Malformed => write!(f, "a keymap that XKB does not compile"),
        }
    }
}

impl std::error::Error for KeymapRefusal {}

/// A keymap that did not come from the seat's layout, compiled.
pub struct GivenKeymap(pub(crate) xkb::Keymap);

impl GivenKeymap {
    /// The keymap that a client gives in `file`, of `size` bytes by its word.
    ///
    /// It is read, never mapped: a file shorter than the client says, or cut while it is read, is
    /// refused, where a map of it would end Yuna.
    pub fn read(file: &File, size: usize) -> Result<GivenKeymap, KeymapRefusal> {
        if size == 0 || size > MAX_GIVEN_KEYMAP {
            return Err(KeymapRefusal::Size(size));
        }
        let mut bytes = vec![0; size];
        file.read_exact_at(&mut bytes, 0)
            .map_err(KeymapRefusal::Unread)?;
        // The text ends at its first NUL, which the protocol's size counts.
        if let Some(end) = bytes.iter().position(|&byte| byte == 0) {
            bytes.truncate(end);
        }
        let text = String::from_utf8(bytes).map_err(|_| KeymapRefusal::Malformed)?;
        compiled(text).ok_or(KeymapRefusal::Malformed)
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
            let name = xkb::keysym_get_name(*keysym);
            if name.is_empty() || *keysym == Keysym::NoSymbol {
                return None;
            }
            names.push_str(&format!("<K{code}> = {code};\n"));
            symbols.push_str(&format!("key <K{code}> {{ [ {name} ] }};\n"));
        }
        let keymap = compiled(format!(
            "xkb_keymap {{\n\
             xkb_keycodes \"typed\" {{\nminimum = {XKB_OFFSET};\nmaximum = {LAST_MADE};\n{names}}};\n\
             xkb_types \"typed\" {{ include \"complete\" }};\n\
             xkb_compatibility \"typed\" {{ include \"complete\" }};\n\
             xkb_symbols \"typed\" {{\n{symbols}}};\n\
             }};\n"
        ))?;
        let keys = codes.into_iter().map(|code| code - XKB_OFFSET).collect();
        Some((keymap, keys))
    }
}

impl GivenKeymap {
    /// Its text, as clients are given it.
    pub fn text(&self) -> String {
        self.0.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1)
    }
}

impl fmt::Debug for GivenKeymap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("GivenKeymap").finish_non_exhaustive()
    }
}

fn compiled(text: String) -> Option<GivenKeymap> {
    let mut context = xkb::Context::new(xkb::CONTEXT_NO_ENVIRONMENT_NAMES);
    // It writes on the standard error a line for each fault of a text, which has as many as it likes.
    context.set_log_level(xkb::LogLevel::Critical);
    xkb::Keymap::new_from_string(
        &context,
        text,
        xkb::KEYMAP_FORMAT_TEXT_V1,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
    .map(GivenKeymap)
}
