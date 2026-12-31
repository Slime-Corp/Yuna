//! The `binds` block: a key and the one action it does, a line each.

use std::collections::HashMap;
use std::time::Duration;

use uwui_kdl::{Entry as Given, Fault, Node, Nodes, Value};
use yuna_types::Tiling;

use crate::actions::{
    ACTIONS, Argument, Entry, Given as ActionGiven, direction, is_change, workspace_name,
};
use crate::keys::Key;
use crate::nearest::nearest;
use crate::reader::{Reader, named, quoted};
use crate::settings::{Binding, Settings};

/// Yuna's own keys, in the form that a `binds` block has.
pub(crate) const DEFAULT_KEYS: &str = include_str!("defaults.kdl");

/// Yuna's own keys.
pub(crate) fn defaults() -> Vec<Binding> {
    // Yuna's own text, which a test reads without an error.
    let Ok(document) = uwui_kdl::read(DEFAULT_KEYS) else {
        return Vec::new();
    };
    let mut reader = Reader::new(DEFAULT_KEYS, &|_| Duration::ZERO);
    bindings(&mut reader, document.nodes())
}

/// Reads `node`, a `binds` block: its keys take the place of those of `settings`, unless none holds.
pub(crate) fn read(settings: &mut Settings, reader: &mut Reader<'_>, node: &Node<'_, '_>) {
    reader.no_entries(node, "binds");
    let bindings = bindings(reader, node.children());
    if bindings.is_empty() {
        reader.error(
            node.span().start,
            Fault::new(
                "`binds` binds nothing: Yuna's own keys stay",
                "bind a key, such as `Mod+Q { close-window; }`, or take the block out",
            ),
        );
    } else {
        settings.bindings = bindings;
    }
}

/// The keys of `lines` that hold; the others are noted.
fn bindings(reader: &mut Reader<'_>, lines: Nodes<'_, '_>) -> Vec<Binding> {
    let mut bindings = Vec::new();
    // Where each key was given first.
    let mut given: HashMap<Key, usize> = HashMap::new();
    for line in lines {
        let start = line.span().start;
        let name = line.name().text();
        let before = reader.errors();
        reader.no_annotation(&line);
        let key = match Key::read(&name, reader.tells()) {
            Ok(key) => key,
            Err(fault) => {
                reader.error(start, of_the_key(&name, fault));
                continue;
            }
        };
        if let Some(first) = given.get(&key) {
            reader.error_with(start, |reader| {
                let line = reader.line_of(*first);
                let what = format!("the key {key} is bound twice, first at line {line}");
                Fault::new(what, "keep one of the two lines")
            });
            continue;
        }
        // In error or not: a second line on that key would hide which one is meant.
        given.insert(key, start);
        match binding(reader, &line, key) {
            Ok(binding) if reader.errors() == before => bindings.push(binding),
            Ok(_) => {}
            Err((offset, fault)) => reader.error(offset, of_the_key(&name, fault)),
        }
    }
    bindings
}

/// `fault`, which names the key whose line binds nothing.
fn of_the_key(name: &str, fault: Fault) -> Fault {
    Fault::new(
        format!("{} binds nothing: {}", quoted(name), fault.message),
        fault.fix,
    )
}

/// What `line` binds to `key`.
fn binding(
    reader: &mut Reader<'_>,
    line: &Node<'_, '_>,
    key: Key,
) -> Result<Binding, (usize, Fault)> {
    const EXAMPLE: &str = "write `Mod+Q { close-window; }`";
    let start = line.span().start;
    if let Some(surplus) = line.arguments().next() {
        let fault = Fault::new("an action goes between braces", EXAMPLE);
        return Err((surplus.span().start, fault));
    }
    let [repeat, allow_when_locked, cooldown] = reader.properties(
        line,
        &named(&line.name().text()),
        ["repeat", "allow-when-locked", "cooldown-ms"],
    );
    let mut actions = line.children();
    let Some(action) = actions.next() else {
        return Err((start, Fault::new("it has no action", EXAMPLE)));
    };
    if let Some(second) = actions.next() {
        let fault = Fault::new("a key does one action", "keep one, or bind another key");
        return Err((second.span().start, fault));
    }
    let name = action.name().text();
    let Some(entry) = ACTIONS.iter().find(|entry| entry.name == name) else {
        let known = ACTIONS.iter().map(|entry| entry.name);
        let meant = reader.tells().then(|| nearest(&name, known)).flatten();
        let fix = match meant {
            Some(meant) => format!("write `{meant}`"),
            None => "docs/configuration.md lists the actions".to_owned(),
        };
        let what = format!("{} is no action", quoted(&name));
        return Err((action.span().start, Fault::new(what, fix)));
    };
    let given = argument(reader, &action, entry)?;
    if let Some(milestone) = entry.waits {
        reader.waits(action.span().start, "binds", entry.name, milestone);
    }
    Ok(Binding {
        key,
        action: entry.action(given),
        repeats: switch(repeat, "repeat")?.unwrap_or(entry.repeats()),
        when_locked: switch(allow_when_locked, "allow-when-locked")?.unwrap_or(false),
        cooldown: milliseconds(cooldown)?,
    })
}

/// What a property that is on or off says; none when it is not given.
fn switch(entry: Option<Given<'_, '_>>, name: &str) -> Result<Option<bool>, (usize, Fault)> {
    match entry.map(|entry| (entry.span().start, entry.value())) {
        None => Ok(None),
        Some((_, Value::Bool(on))) => Ok(Some(on)),
        Some((offset, _)) => Err((
            offset,
            Fault::new(
                format!("`{name}` takes #true or #false"),
                format!("write `{name}=#true`"),
            ),
        )),
    }
}

/// What `cooldown-ms` says; nothing when it is not given.
fn milliseconds(entry: Option<Given<'_, '_>>) -> Result<Duration, (usize, Fault)> {
    let Some(entry) = entry else {
        return Ok(Duration::ZERO);
    };
    let whole = match entry.value() {
        Value::Number(number) => number.to_i64(),
        _ => None,
    };
    whole
        .and_then(|whole| u64::try_from(whole).ok())
        .filter(|whole| *whole <= 60_000)
        .map(Duration::from_millis)
        .ok_or_else(|| {
            let what = "`cooldown-ms` takes a whole number of milliseconds from 0 to 60000";
            (
                entry.span().start,
                Fault::new(what, "write `cooldown-ms=150`"),
            )
        })
}

/// What `action`, which is `entry`, is given.
fn argument(
    reader: &mut Reader<'_>,
    action: &Node<'_, '_>,
    entry: &'static Entry,
) -> Result<ActionGiven, (usize, Fault)> {
    reader.no_annotation(action);
    reader.no_children(action, entry.name);
    if entry.wraps {
        let [wrap] = reader.properties(action, entry.name, ["wrap"]);
        let offset = wrap.map(|wrap| wrap.span().start);
        if let (Some(true), Some(offset)) = (switch(wrap, "wrap")?, offset) {
            reader.waits(offset, "focus", "wrap", "M2.33");
        }
    } else {
        reader.no_properties(action, entry.name, &[]);
    }
    if entry.argument == Argument::Program {
        return reader.program(action, entry.name).map(ActionGiven::Program);
    }
    let arguments: Vec<Given<'_, '_>> = action.arguments().take(3).collect();
    let texts: Option<Vec<_>> = arguments
        .iter()
        .map(|argument| match argument.value() {
            Value::String(text) if argument.annotation().is_none() => Some(text.text()),
            _ => None,
        })
        .collect();
    let given = match (entry.argument, arguments.as_slice(), texts.as_deref()) {
        (Argument::None, [], _) => Some(ActionGiven::Nothing),
        (Argument::Direction | Argument::UpOrDown | Argument::LeftOrRight, _, Some([word])) => {
            direction(word, entry.argument).map(ActionGiven::Direction)
        }
        (Argument::Workspace, [argument], Some([name])) => {
            let name = workspace_name(name).map_err(|fault| (argument.span().start, fault))?;
            Some(ActionGiven::Workspace(name))
        }
        (Argument::Step, _, Some([word])) => {
            matches!(word.as_ref(), "next" | "previous").then_some(ActionGiven::Step)
        }
        (Argument::Change, _, Some([word])) => is_change(word).then_some(ActionGiven::Change),
        (Argument::Tiling, _, Some([word])) => match word.as_ref() {
            "scrolling" => Some(ActionGiven::Tiling(Tiling::Scrolling)),
            "dwindle" => Some(ActionGiven::Tiling(Tiling::Dwindle)),
            _ => None,
        },
        (Argument::Switch, [only], _) => match only.value() {
            Value::Bool(on) => Some(ActionGiven::Switch(on)),
            _ => None,
        },
        (Argument::Size, [width, height], _) => {
            let side = |argument: &Given<'_, '_>| match argument.value() {
                Value::Number(number) => number
                    .to_i64()
                    .and_then(|side| u32::try_from(side).ok())
                    .filter(|side| (1..=100_000).contains(side)),
                _ => None,
            };
            side(width)
                .zip(side(height))
                .map(|(width, height)| ActionGiven::Size(width, height))
        }
        _ => None,
    };
    given.ok_or_else(|| {
        let offset = arguments
            .first()
            .map_or(action.span().start, |argument| argument.span().start);
        let what = format!("`{}` takes {}", entry.name, entry.argument.form());
        (
            offset,
            Fault::new(what, format!("write `{}`", entry.example)),
        )
    })
}
