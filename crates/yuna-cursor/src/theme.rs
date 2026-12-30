//! Where a theme's cursors are, its own and those of the themes it inherits from.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::names::file_names;
use crate::pictures::{Picture, Refused, read_pictures};

/// The theme of a machine that names none, and the last that every search looks in.
const DEFAULT_THEME: &str = "default";
/// The size of a machine that names none.
const DEFAULT_SIZE: u32 = 24;
/// The largest size taken from the environment: larger than any theme's.
const LARGEST_SIZE: u32 = 512;
/// The most themes that one search goes through, and that one theme names as those it inherits from.
const MOST_THEMES: usize = 32;
/// The most bytes read of a theme's description. It says what it inherits from in its first lines.
const LONGEST_DESCRIPTION: u64 = 1 << 20;

/// The cursor theme of a machine: its name, the size asked of it, and the folders where themes are looked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    name: OsString,
    size: u32,
    folders: Vec<PathBuf>,
}

/// What a search found.
#[derive(Debug, Default)]
pub struct Found {
    /// The cursor's pictures, the frames of an animation where there are several; none where no theme has it.
    pub pictures: Vec<Picture>,
    /// The files that bore its name and were refused, in the order tried.
    pub refused: Vec<RefusedFile>,
}

/// A cursor's file that gives no cursor.
#[derive(Debug)]
pub struct RefusedFile {
    /// Where it is.
    pub path: PathBuf,
    /// Why.
    pub why: Refused,
}

impl Theme {
    /// The theme that the environment names, whose variables `variable` gives, for programs to show the same cursors:
    ///
    /// - its name is `XCURSOR_THEME`, else `default`;
    /// - its size is `XCURSOR_SIZE`, else 24, where it is not a number from 1 to 512;
    /// - its folders are those of `XCURSOR_PATH`, a colon between two, where `~` is `HOME`; else those of
    ///   libwayland-cursor: `icons` in `XDG_DATA_HOME` (else `~/.local/share`), `~/.icons`, `/usr/share/icons` and
    ///   `/usr/share/pixmaps`. One that is not a whole path is passed over.
    ///
    /// A variable set to nothing counts as not set.
    pub fn of_the_environment(variable: impl Fn(&str) -> Option<OsString>) -> Self {
        let set = |name| variable(name).filter(|value| !value.is_empty());
        let home = set("HOME").map(PathBuf::from);
        let folders = match set("XCURSOR_PATH") {
            Some(path) => folders_of(&path, home.as_deref()),
            None => {
                let data = set("XDG_DATA_HOME").map(PathBuf::from);
                let data = data.or_else(|| Some(home.as_ref()?.join(".local/share")));
                let of_the_user = [
                    data.map(|data| data.join("icons")),
                    home.map(|home| home.join(".icons")),
                ];
                let of_the_system = ["/usr/share/icons", "/usr/share/pixmaps"];
                let folders = of_the_user.into_iter().flatten();
                folders.chain(of_the_system.map(PathBuf::from)).collect()
            }
        };
        let size = set("XCURSOR_SIZE").and_then(|size| size.to_str()?.trim().parse().ok());
        let size = size.filter(|size| (1..=LARGEST_SIZE).contains(size));
        Self::new(
            set("XCURSOR_THEME").unwrap_or_else(|| DEFAULT_THEME.into()),
            size.unwrap_or(DEFAULT_SIZE),
            folders,
        )
    }

    /// The theme called `name`, looked for in `folders` in this order.
    pub fn new(name: impl Into<OsString>, size: u32, folders: Vec<PathBuf>) -> Self {
        let mut folders = folders;
        folders.retain(|folder| folder.is_absolute());
        Self {
            name: name.into(),
            size,
            folders,
        }
    }

    /// The size asked of it, in logical pixels: what its cursors are drawn for, their pictures often larger.
    pub fn size(&self) -> u32 {
        self.size
    }

    /// The cursor `shape`, a CSS name as `cursor-shape-v1` gives them, at the size nearest to `size`, in pixels.
    ///
    /// It is the first that can be read, looked for in the theme, in those that it inherits from, each followed by its
    /// own, and in the theme `default`; a theme that several folders hold is all of them, the first one's files before
    /// the others'. In each it is looked for by its name, then by the older ones that X11's programs gave it. Where none
    /// has it, it is the cursor `default`, so that a theme that lacks one shows an arrow rather than nothing.
    ///
    /// libXcursor looks for one name at a time through all the themes, and stops at the first file, readable or not.
    pub fn cursor(&self, shape: &str, size: u32) -> Found {
        let mut found = Found::default();
        let themes = self.with_the_inherited();
        let instead = (shape != "default").then_some("default");
        for shape in std::iter::once(shape).chain(instead) {
            for path in self.places_of(shape, &themes) {
                let pictures = match open(&path) {
                    Ok(file) => read_pictures(&mut BufReader::new(file), size),
                    Err(error) if is_absent(&error) => continue,
                    Err(error) => Err(error.into()),
                };
                match pictures {
                    Ok(pictures) => {
                        found.pictures = pictures;
                        return found;
                    }
                    Err(why) => found.refused.push(RefusedFile { path, why }),
                }
            }
        }
        found
    }

    /// Where `shape` may be, in order.
    fn places_of(&self, shape: &str, themes: &[OsString]) -> impl Iterator<Item = PathBuf> {
        themes
            .iter()
            .flat_map(|theme| self.folders.iter().map(move |folder| folder.join(theme)))
            .flat_map(move |theme| {
                let cursors = theme.join("cursors");
                file_names(shape).map(move |name| cursors.join(name))
            })
    }

    /// The names of the themes to look in, in order, each once.
    fn with_the_inherited(&self) -> Vec<OsString> {
        let mut known = HashSet::new();
        let mut themes = Vec::new();
        // The next to look in is the last.
        let mut waiting = vec![DEFAULT_THEME.into(), self.name.clone()];
        while themes.len() < MOST_THEMES
            && let Some(theme) = waiting.pop()
        {
            if is_a_name(&theme) && known.insert(theme.clone()) {
                waiting.extend(self.inherited_by(&theme).into_iter().rev());
                themes.push(theme);
            }
        }
        themes
    }

    /// The themes that `theme` says it inherits from, in the first of its descriptions that says it.
    fn inherited_by(&self, theme: &OsStr) -> Vec<OsString> {
        let mut themes = self.folders.iter().map(|folder| folder.join(theme));
        themes
            .find_map(|theme| inherited_in(open(&theme.join("index.theme")).ok()?))
            .unwrap_or_default()
    }
}

/// The themes that the first line `Inherits = one, another` of a theme's description names; none without such a line.
/// Like libXcursor, it takes no notice of the section that the line is in.
fn inherited_in(description: impl Read) -> Option<Vec<OsString>> {
    let description = BufReader::new(description.take(LONGEST_DESCRIPTION));
    let mut lines = description.split(b'\n').map_while(Result::ok);
    lines.find_map(|line| {
        let names = line.strip_prefix(b"Inherits")?.trim_ascii_start();
        let names = names.strip_prefix(b"=")?;
        let names = names.split(|byte| byte.is_ascii_whitespace() || b",;:".contains(byte));
        let names = names.filter(|name| !name.is_empty()).take(MOST_THEMES);
        Some(names.map(|name| OsStr::from_bytes(name).into()).collect())
    })
}

/// The folders of a variable like `XCURSOR_PATH`.
fn folders_of(path: &OsStr, home: Option<&Path>) -> Vec<PathBuf> {
    let folders = path.as_bytes().split(|&byte| byte == b':');
    let folders = folders.filter_map(|folder| match folder.strip_prefix(b"~") {
        Some(rest) => {
            let rest = rest.strip_prefix(b"/").unwrap_or(rest);
            Some(home?.join(OsStr::from_bytes(rest)))
        }
        None => Some(OsStr::from_bytes(folder).into()),
    });
    folders.collect()
}

/// Whether a theme can be called so: the name is a folder's, not a way to another place.
fn is_a_name(theme: &OsStr) -> bool {
    !theme.is_empty() && theme != "." && theme != ".." && !theme.as_bytes().contains(&b'/')
}

/// Opens a file, and nothing else: opening a pipe would wait for its other end.
fn open(path: &Path) -> io::Result<File> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(io::Error::other("it is not a file"));
    }
    File::open(path)
}

fn is_absent(error: &io::Error) -> bool {
    use io::ErrorKind::{NotADirectory, NotFound};
    matches!(error.kind(), NotFound | NotADirectory)
}
