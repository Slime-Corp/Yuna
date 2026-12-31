//! The reference page, `docs/configuration.md`, written from the tables that read the file: no setting
//! is read that the page does not give, and none is on the page that is not read.

use std::fmt::Write;

use crate::actions::{ACTIONS, Entry};
use crate::binds::DEFAULT_KEYS;
use crate::keys::KEY_NAMES;
use crate::keys::KeyName;
use crate::table::{Content, Default, FILE, Setting};

/// A setting as the page gives it, whatever it sets.
pub(crate) struct Row {
    pub name: &'static str,
    form: String,
    default: Default,
    waits: Option<&'static str>,
    about: &'static str,
    example: &'static str,
    /// The settings of its block.
    inside: Vec<Row>,
}

/// The rows of `table`, those of its blocks inside them.
pub(crate) fn rows<T>(table: &'static [Setting<T>]) -> Vec<Row> {
    table
        .iter()
        .map(|setting| Row {
            name: setting.name,
            form: setting.content.form(),
            default: setting.default,
            waits: setting.waits,
            about: setting.about,
            example: setting.example,
            inside: match &setting.content {
                Content::Block(table) => rows(table),
                Content::Other { inside, .. } => inside(),
                _ => Vec::new(),
            },
        })
        .collect()
}

/// The one block that takes a setting named `name`, for an error's fix; none when several do, since `off`
/// says something else in each.
pub(crate) fn block_of(name: &str) -> Option<&'static str> {
    fn search(rows: &[Row], name: &str, blocks: &mut Vec<&'static str>) {
        for row in rows {
            if row.inside.iter().any(|inside| inside.name == name) {
                blocks.push(row.name);
            }
            search(&row.inside, name, blocks);
        }
    }
    let mut blocks = Vec::new();
    search(&rows(FILE), name, &mut blocks);
    match blocks.as_slice() {
        [only] => Some(only),
        _ => None,
    }
}

/// The page's introduction.
const HEAD: &str = "\
# The configuration

<!-- Written by `cargo run -p yuna-config --example reference`: change crates/yuna-config/src, never this page. -->

Everything that Yuna's configuration sets, with what holds without it. [`example.kdl`](example.kdl) is a whole file, and
[the rules](rules/configuration.md) say why it is so.

The file is `yuna/config.kdl` in `XDG_CONFIG_HOME`, else in `~/.config`, in [KDL 2.0](https://kdl.dev). Yuna reads it once, as it
starts, and never writes it. `yuna --check-config` says what is wrong in it, by line and column, and starts nothing.

A setting that Yuna does not know, or whose value it does not take, is an error: it keeps its default, and the rest of the file
holds. One marked *not built yet* is read, told by a warning, and does nothing. Each setting is given once, unless it says otherwise.
A colon after a name below stands for the braces of the file: `layout: gaps` is `layout { gaps 6; }`.
";

/// The whole page.
pub fn reference() -> String {
    let mut page = HEAD.to_owned();
    for row in rows(FILE) {
        section(&mut page, &row);
    }
    page
}

/// One of the file's own settings.
fn section(page: &mut String, row: &Row) {
    let _ = write!(page, "\n## `{}`\n\n{}\n", row.name, row.about);
    if let Some(waits) = row.waits {
        let _ = write!(page, "\n*Not built yet: {waits}.*\n");
    }
    let _ = write!(
        page,
        "\n- Written: {}. Example: `{}`\n- Without it: {}\n",
        row.form,
        row.example,
        without(row.default)
    );
    if !row.inside.is_empty() {
        page.push('\n');
        page.push_str("| Setting | Written | Without it | What it does |\n|---|---|---|---|\n");
        lines(page, row, "");
    }
    if row.name == "binds" {
        keys(page);
    }
}

/// The table's lines for what is inside `row`, whose blocks within the section are `path`.
fn lines(page: &mut String, row: &Row, path: &str) {
    for inside in &row.inside {
        let waits = match inside.waits {
            Some(waits) => format!(" *Not built yet: {waits}.*"),
            None => String::new(),
        };
        if inside.inside.is_empty() {
            let _ = writeln!(
                page,
                "| `{path}{}` | {}; `{}` | {} | {}{waits} |",
                inside.name,
                inside.form,
                inside.example,
                without(inside.default),
                inside.about
            );
        } else {
            let _ = writeln!(
                page,
                "| `{path}{}` | a block | | {}{waits} |",
                inside.name, inside.about
            );
            lines(page, inside, &format!("{path}{}: ", inside.name));
        }
    }
}

/// What holds without a setting.
fn without(default: Default) -> String {
    match default {
        Default::Line(line) => format!("`{line}`"),
        Default::Words(words) => words.to_owned(),
    }
}

/// The keys, the actions and Yuna's own keys.
fn keys(page: &mut String) {
    page.push_str(
        "
### Keys

A line is a key, then one action between braces: `Mod+Shift+K repeat=#false { close-window; }`.

- **The modifiers** are `Mod`, the Super key, `Ctrl`, `Alt` and `Shift`, joined by `+` before the key.
- **A key** is named by the character that it types without Shift, letter case aside, or by a name below. If none types it, it is
  the one at that place on a US keyboard.
- `repeat=#true` does the action again while the key is held, `repeat=#false` does it once. Without it, the actions that begin with
  `focus`, `move` or `change` repeat, and the others do not.
- `allow-when-locked=#true` lets the key work on the lock screen.
- `cooldown-ms=150` leaves that many milliseconds, 60000 at most, before the key acts again: for the wheel, whose every notch is a
  press.

A line in error binds nothing, and the others hold. Two lines on one key are an error, and the first holds. `Ctrl+Alt+F1` to
`Ctrl+Alt+F12` always change the console, and are bound to nothing else.

The names of keys:
",
    );
    let names: Vec<String> = KeyName::all_names()
        .filter(|name| !KEY_NAMES.contains(name))
        .chain(KEY_NAMES.iter().copied())
        .map(|name| format!("`{name}`"))
        .collect();
    let _ = writeln!(page, "{}.", names.join(", "));
    page.push_str(
        "
### Actions

`yuna msg request` takes those that are built under the same names, with underscores.

| Action | Takes | What it does |
|---|---|---|
",
    );
    for Entry {
        argument,
        waits,
        about,
        example,
        wraps,
        ..
    } in ACTIONS
    {
        let waits = match waits {
            Some(waits) => format!(" *Not built yet: {waits}.*"),
            None if *wraps => " *`wrap` is not built yet: M2.33.*".to_owned(),
            None => String::new(),
        };
        let _ = writeln!(
            page,
            "| `{example}` | {} | {about}{waits} |",
            argument.form()
        );
    }
    let _ = write!(
        page,
        "
### Without a `binds` block

```kdl
{DEFAULT_KEYS}```
"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use std::time::Duration;

    /// `line` inside the blocks `path`, as a file of its own.
    fn inside(path: &[&str], line: &str) -> String {
        let mut text = line.to_owned();
        for block in path.iter().rev() {
            let name = match *block {
                "output" | "workspace" => format!("{block} \"DP-1\""),
                other => other.to_owned(),
            };
            text = format!("{name} {{ {text}; }}");
        }
        text
    }

    /// The settings of `text`, which holds no error.
    fn read(text: &str) -> Settings {
        let reading = crate::read(text, &|_| Duration::ZERO)
            .unwrap_or_else(|error| panic!("{text}\n{error}"));
        let errors: Vec<_> = reading.errors().collect();
        assert!(errors.is_empty(), "{text}\n{errors:?}");
        reading.settings
    }

    fn each_row<'r>(
        rows: &'r [Row],
        path: &mut Vec<&'static str>,
        see: &mut dyn FnMut(&[&str], &'r Row),
    ) {
        for row in rows {
            see(path, row);
            path.push(row.name);
            each_row(&row.inside, path, see);
            path.pop();
        }
    }

    #[test]
    fn every_example_of_the_page_is_read_without_an_error() {
        let rows = rows(FILE);
        let mut seen = 0;
        each_row(&rows, &mut Vec::new(), &mut |path, row| {
            assert!(row.example.starts_with(row.name), "{}", row.name);
            read(&inside(path, row.example));
            seen += 1;
        });
        assert!(seen > 40, "{seen} settings");
        for action in ACTIONS {
            assert!(action.example.starts_with(action.name), "{}", action.name);
            read(&inside(&["binds", "Mod+Q"], action.example));
        }
    }

    #[test]
    fn every_default_that_the_page_writes_is_the_one_that_holds() {
        let rows = rows(FILE);
        each_row(&rows, &mut Vec::new(), &mut |path, row| {
            if let Default::Line(line) = row.default {
                assert_eq!(read(&inside(path, line)), Settings::default(), "{line}");
            }
        });
    }

    #[test]
    fn yunas_own_keys_are_read_without_an_error_and_hold_a_terminal_and_a_way_out() {
        let text = format!("binds {{\n{DEFAULT_KEYS}\n}}");
        assert_eq!(read(&text), Settings::default());
        for needed in ["spawn-terminal", "log-out", "close-window"] {
            assert!(DEFAULT_KEYS.contains(needed), "{needed}");
        }
        assert_eq!(
            Settings::default().bindings.len(),
            DEFAULT_KEYS.matches(" { ").count()
        );
    }
}
