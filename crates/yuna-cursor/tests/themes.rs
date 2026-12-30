//! Which theme's cursor is found, on a machine made of folders.

mod common;

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use common::{Entry, file, picture};
use yuna_cursor::Theme;

/// A folder of the test's own, deleted with it.
struct Machine(PathBuf);

impl Machine {
    fn new() -> Self {
        static MADE: AtomicU32 = AtomicU32::new(0);
        let number = MADE.fetch_add(1, Ordering::Relaxed);
        let folder = format!("yuna-cursor-{}-{number}", std::process::id());
        let folder = std::env::temp_dir().join(folder);
        fs::create_dir(&folder).unwrap();
        Self(folder)
    }

    fn folder(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn write(&self, path: &str, bytes: impl AsRef<[u8]>) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    /// A cursor's file whose picture bears `mark`.
    fn cursor(&self, path: &str, mark: u8) {
        self.write(path, file(&[Entry::picture(24, picture(mark))]));
    }

    /// What the theme `name`, looked for in the folders `a` then `b`, shows for `shape`: the picture's mark.
    fn shown(&self, name: &str, shape: &str) -> Option<u8> {
        let theme = Theme::new(name, 24, vec![self.folder("a"), self.folder("b")]);
        let pictures = theme.cursor(shape, 24).pictures;
        pictures.first().map(|picture| picture.pixels[0])
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_theme_is_all_the_folders_that_bear_its_name() {
    let machine = Machine::new();
    machine.cursor("a/one/cursors/pointer", 1);
    machine.cursor("b/one/cursors/pointer", 2);
    machine.cursor("b/one/cursors/text", 3);
    assert_eq!(machine.shown("one", "pointer"), Some(1));
    assert_eq!(machine.shown("one", "text"), Some(3));
}

#[test]
fn what_a_theme_lacks_is_looked_for_in_those_it_inherits_from_each_with_its_own() {
    let machine = Machine::new();
    machine.write(
        "a/one/index.theme",
        "[Icon Theme]\nName=One\nInherits = two, three;\n",
    );
    machine.write("b/two/index.theme", "[Icon Theme]\r\nInherits=four\r\n");
    machine.cursor("a/one/cursors/pointer", 1);
    machine.cursor("a/three/cursors/pointer", 3);
    machine.cursor("a/three/cursors/text", 3);
    machine.cursor("a/three/cursors/wait", 3);
    machine.cursor("b/four/cursors/text", 4);
    machine.cursor("b/default/cursors/copy", 5);
    assert_eq!(machine.shown("one", "pointer"), Some(1));
    assert_eq!(
        machine.shown("one", "text"),
        Some(4),
        "the first's own come before the second"
    );
    assert_eq!(machine.shown("one", "wait"), Some(3));
    assert_eq!(
        machine.shown("one", "copy"),
        Some(5),
        "`default` is always the last"
    );
}

#[test]
fn an_older_name_of_the_same_cursor_comes_before_the_themes_it_inherits_from() {
    let machine = Machine::new();
    machine.write("a/one/index.theme", "Inherits=two");
    machine.cursor("a/one/cursors/hand2", 1);
    machine.cursor("a/two/cursors/pointer", 2);
    assert_eq!(machine.shown("one", "pointer"), Some(1));
    machine.cursor("a/one/cursors/pointing_hand", 3);
    assert_eq!(
        machine.shown("one", "pointer"),
        Some(3),
        "the older names have an order"
    );
}

/// Phinger's themes for the left hand have a closed hand, `dnd-move`, and leave `move` to those for the right hand.
#[test]
fn a_cursor_that_is_only_near_comes_after_every_theme() {
    let machine = Machine::new();
    machine.write("a/left/index.theme", "Inherits=right");
    machine.cursor("a/left/cursors/dnd-move", 1);
    machine.cursor("a/left/cursors/forbidden", 1);
    machine.cursor("a/left/cursors/left_ptr", 3);
    machine.cursor("a/right/cursors/move", 2);
    machine.cursor("a/right/cursors/crossed_circle", 2);
    assert_eq!(machine.shown("left", "move"), Some(2));
    assert_eq!(machine.shown("left", "not-allowed"), Some(2));
    assert_eq!(
        machine.shown("left", "no-drop"),
        Some(1),
        "nearer than an arrow"
    );
}

#[test]
fn the_theme_default_is_looked_in_however_many_come_before() {
    let machine = Machine::new();
    let many: Vec<_> = (0..200).map(|number| format!("none{number}")).collect();
    machine.write("a/one/index.theme", format!("Inherits={}", many.join(",")));
    machine.write("a/default/index.theme", "Inherits=last");
    machine.cursor("a/default/cursors/pointer", 1);
    machine.cursor("a/last/cursors/text", 2);
    assert_eq!(machine.shown("one", "pointer"), Some(1));
    assert_eq!(machine.shown("one", "text"), Some(2));
}

/// `default` may be of another look: a theme's own near cursor suits it better.
#[test]
fn a_themes_own_near_cursor_comes_before_the_theme_default() {
    let machine = Machine::new();
    machine.write("a/one/index.theme", "Inherits=two");
    machine.cursor("a/two/cursors/size_all", 1);
    machine.cursor("a/two/cursors/left_ptr", 2);
    machine.cursor("a/default/cursors/all-resize", 3);
    machine.cursor("a/default/cursors/pointer", 4);
    machine.cursor("a/default/cursors/context-menu", 5);
    assert_eq!(machine.shown("one", "all-resize"), Some(1));
    assert_eq!(machine.shown("one", "context-menu"), Some(5));
    assert_eq!(
        machine.shown("one", "pointer"),
        Some(4),
        "better than the theme's arrow"
    );
}

#[test]
fn what_default_inherits_from_is_looked_in_even_where_the_themes_before_it_end_with_it() {
    let machine = Machine::new();
    machine.write("a/default/index.theme", "Inherits=last");
    machine.cursor("a/last/cursors/pointer", 1);
    for count in 28..34 {
        let mut before: Vec<_> = (0..count).map(|number| format!("none{number}")).collect();
        before.push("default".to_owned());
        machine.write(
            "a/one/index.theme",
            format!("Inherits={}", before.join(",")),
        );
        assert_eq!(machine.shown("one", "pointer"), Some(1), "{count}");
    }
}

/// A service whose user's folders are closed to it still finds the system's themes.
#[test]
fn files_that_cannot_be_opened_do_not_end_a_search() {
    let machine = Machine::new();
    machine.write("b/one/index.theme", "Inherits=two");
    let closed: Vec<_> = (0..9).map(|number| format!("closed{number}")).collect();
    for folder in &closed {
        for theme in ["one", "two"] {
            // A folder in a file's place cannot be opened as one, whoever runs the test, root included.
            for name in ["ew-resize", "sb_h_double_arrow"] {
                let path = machine.folder(&format!("{folder}/{theme}/cursors/{name}"));
                fs::create_dir_all(path).unwrap();
            }
        }
    }
    machine.cursor("b/two/cursors/ew-resize", 1);
    let mut folders: Vec<_> = closed.iter().map(|folder| machine.folder(folder)).collect();
    folders.push(machine.folder("b"));
    let found = Theme::new("one", 24, folders).cursor("ew-resize", 24);
    assert_eq!(found.pictures, [picture(1)]);
    assert_eq!(found.refused.len(), 16, "the others are not told");
}

#[test]
fn a_faulty_file_is_told_once() {
    let machine = Machine::new();
    machine.write("a/one/cursors/left_ptr", "a text, longer than a header");
    let theme = Theme::new("one", 24, vec![machine.folder("a")]);
    for shape in ["default", "context-menu"] {
        assert_eq!(theme.cursor(shape, 24).refused.len(), 1, "{shape}");
    }
}

/// A pipe that nobody writes to would hold a plain opening for ever.
#[test]
fn a_pipe_is_refused_without_waiting() {
    let machine = Machine::new();
    fs::create_dir_all(machine.folder("a/one/cursors")).unwrap();
    for pipe in ["a/one/cursors/pointer", "a/one/index.theme"] {
        let made = std::process::Command::new("mkfifo")
            .arg(machine.folder(pipe))
            .status();
        assert!(made.unwrap().success());
    }
    let found = Theme::new("one", 24, vec![machine.folder("a")]).cursor("pointer", 24);
    assert!(found.pictures.is_empty());
    assert_eq!(found.refused.len(), 1);
}

#[test]
fn a_search_ends_after_sixteen_refused_files() {
    let machine = Machine::new();
    let many: Vec<_> = (0..20).map(|number| format!("bad{number}")).collect();
    for bad in &many {
        machine.write(
            &format!("a/{bad}/cursors/pointer"),
            "a text, longer than a header",
        );
    }
    machine.write("a/one/index.theme", format!("Inherits={}", many.join(",")));
    machine.cursor("a/default/cursors/pointer", 1);
    let found = Theme::new("one", 24, vec![machine.folder("a")]).cursor("pointer", 24);
    assert_eq!((found.pictures.len(), found.refused.len()), (0, 16));
}

#[test]
fn a_cursor_that_no_theme_has_is_an_arrow() {
    let machine = Machine::new();
    assert_eq!(
        machine.shown("one", "zoom-in"),
        None,
        "nor is there an arrow"
    );
    machine.cursor("a/one/cursors/left_ptr", 1);
    assert_eq!(machine.shown("one", "zoom-in"), Some(1));
}

#[test]
fn themes_that_inherit_from_each_other_end() {
    let machine = Machine::new();
    machine.write("a/one/index.theme", "Inherits=two");
    machine.write("a/two/index.theme", "Inherits=one,two,three");
    machine.cursor("a/three/cursors/default", 3);
    assert_eq!(machine.shown("one", "default"), Some(3));
}

#[test]
fn a_theme_is_a_folders_name_never_a_way_out() {
    let machine = Machine::new();
    machine.cursor("cursors/default", 1);
    machine.cursor("a/cursors/default", 2);
    machine.cursor("a/one/cursors/x", 3);
    let elsewhere = machine.0.to_str().unwrap();
    machine.write(
        "a/one/index.theme",
        format!("Inherits=..,.,{elsewhere},../a"),
    );
    for name in ["one", "", ".", "..", elsewhere] {
        assert_eq!(machine.shown(name, "default"), None, "{name}");
    }
    assert_eq!(machine.shown("one", "../../cursors/default"), None);
}

#[test]
fn a_file_refused_is_told_and_the_next_one_is_read() {
    let machine = Machine::new();
    machine.write("a/one/index.theme", "Inherits=two");
    machine.write("a/one/cursors/pointer", "a text, longer than a header");
    fs::create_dir_all(machine.folder("b/one/cursors/pointer")).unwrap();
    machine.cursor("a/two/cursors/pointer", 2);
    let theme = Theme::new("one", 24, vec![machine.folder("a"), machine.folder("b")]);
    let found = theme.cursor("pointer", 24);
    assert_eq!(found.pictures, [picture(2)]);
    let refused: Vec<_> = found
        .refused
        .iter()
        .map(|it| (it.path.as_path(), it.why.to_string()))
        .collect();
    assert_eq!(
        refused,
        [
            (
                machine.folder("a/one/cursors/pointer").as_path(),
                "it is not a cursor's file: it does not begin with \"Xcur\"".to_owned()
            ),
            (
                machine.folder("b/one/cursors/pointer").as_path(),
                "it cannot be read: it is not a file".to_owned()
            ),
        ]
    );
}

/// The theme of an environment that holds these variables.
fn of(variables: &[(&str, &str)]) -> Theme {
    let variables: HashMap<_, _> = variables.iter().copied().collect();
    Theme::of_the_environment(|name| variables.get(name).map(OsString::from))
}

#[test]
fn the_environment_names_the_theme() {
    let folders = |of: &[&str]| of.iter().map(PathBuf::from).collect::<Vec<_>>();
    let of_the_system = ["/usr/share/icons", "/usr/share/pixmaps"];
    assert_eq!(of(&[]), Theme::new("default", 24, folders(&of_the_system)));
    assert_eq!(
        of(&[
            ("XCURSOR_THEME", ""),
            ("XCURSOR_SIZE", ""),
            ("XCURSOR_PATH", ""),
            ("HOME", "/me")
        ]),
        Theme::new(
            "default",
            24,
            folders(&[
                "/me/.local/share/icons",
                "/me/.icons",
                "/usr/share/icons",
                "/usr/share/pixmaps"
            ])
        ),
        "set to nothing is not set"
    );
    assert_eq!(
        of(&[
            ("XDG_DATA_HOME", "/data"),
            ("XCURSOR_THEME", "one"),
            ("XCURSOR_SIZE", "48")
        ]),
        Theme::new(
            "one",
            48,
            folders(&["/data/icons", "/usr/share/icons", "/usr/share/pixmaps"])
        )
    );
    assert_eq!(
        of(&[
            ("XCURSOR_PATH", "~/mine:~:/x::here:/y"),
            ("HOME", "/me"),
            ("XDG_DATA_HOME", "/data")
        ]),
        Theme::new("default", 24, folders(&["/me/mine", "/me", "/x", "/y"]))
    );
    assert_eq!(
        of(&[("XCURSOR_PATH", "~/mine:/x")]),
        Theme::new("default", 24, folders(&["/x"])),
        "no home"
    );
    assert_eq!(
        of(&[("XCURSOR_PATH", "~//mine"), ("HOME", "/me")]),
        Theme::new("default", 24, folders(&["/me/mine"]))
    );
    assert_eq!(
        of(&[("XDG_DATA_HOME", "not/whole"), ("HOME", "/me")]),
        of(&[("HOME", "/me")])
    );
    for size in ["0", "-1", "513", "99999999999", "big"] {
        assert_eq!(of(&[("XCURSOR_SIZE", size)]).size(), 24, "{size}");
    }
    assert_eq!(of(&[("XCURSOR_SIZE", "512")]).size(), 512);
}

/// Each name of `cursor-shape-v1` has an older one, but for those that X11's programs had no cursor for: a theme of X11's
/// names alone then shows its arrow.
#[test]
fn a_theme_of_the_older_names_alone_shows_its_own_cursors() {
    let machine = Machine::new();
    machine.cursor("a/old/cursors/left_ptr", 1);
    let older = [
        ("help", "question_arrow"),
        ("pointer", "hand2"),
        ("progress", "left_ptr_watch"),
        ("wait", "watch"),
        ("cell", "plus"),
        ("crosshair", "cross"),
        ("text", "xterm"),
        ("not-allowed", "crossed_circle"),
        ("nw-resize", "top_left_corner"),
        ("ew-resize", "sb_h_double_arrow"),
        ("ns-resize", "sb_v_double_arrow"),
        ("nesw-resize", "fd_double_arrow"),
        ("nwse-resize", "bd_double_arrow"),
        ("all-scroll", "fleur"),
    ];
    for (mark, (_, name)) in (2..).zip(older) {
        machine.cursor(&format!("a/old/cursors/{name}"), mark);
    }
    for (mark, (shape, name)) in (2..).zip(older) {
        assert_eq!(machine.shown("old", shape), Some(mark), "{shape} is {name}");
    }
    for shape in ["default", "context-menu", "zoom-in", "zoom-out"] {
        assert_eq!(machine.shown("old", shape), Some(1), "{shape}");
    }
}
