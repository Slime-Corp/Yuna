//! What a key does: `yuna-ipc`'s commands under the name that a file writes, and those to come.
//!
//! A command has one name everywhere: `close-window` in the file is `close_window` in `yuna msg`. A test
//! of `yuna` holds the two together, and asks a name here for each command that a key can give.

use uwui_kdl::Fault;
use yuna_ipc::Command;
use yuna_types::{Direction, Tiling};

use crate::reader::quoted;
use crate::settings::Program;

/// What a key does.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Action {
    /// This command, for the seat whose key it is.
    Command(Command),
    /// Nothing: Yuna knows this action's name and does not have it yet.
    NotBuilt(&'static str),
}

/// An action that a file may write.
pub(crate) struct Entry {
    /// Its name, with dashes.
    pub name: &'static str,
    /// What follows its name.
    pub argument: Argument,
    /// Whether it takes `wrap=#true`, which waits for M2.33.
    pub wraps: bool,
    /// The command of what is given; none for an action that waits.
    pub command: Option<fn(Given) -> Option<Command>>,
    /// What brings it, when it is not built.
    pub waits: Option<&'static str>,
    /// What it does, in a sentence.
    pub about: &'static str,
    /// It as a file writes it.
    pub example: &'static str,
}

/// What follows an action's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Argument {
    /// Nothing.
    None,
    /// `"left"`, `"right"`, `"up"` or `"down"`.
    Direction,
    /// `"up"` or `"down"`.
    UpOrDown,
    /// `"left"` or `"right"`.
    LeftOrRight,
    /// A workspace's name.
    Workspace,
    /// `"next"` or `"previous"`.
    Step,
    /// `"+10%"`.
    Change,
    /// A program and its arguments.
    Program,
    /// `"scrolling"` or `"dwindle"`.
    Tiling,
    /// `#true` or `#false`.
    Switch,
    /// A width and a height.
    Size,
}

/// An action's argument, once read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Given {
    Nothing,
    Direction(Direction),
    Workspace(String),
    /// Read and checked; the actions that take it wait.
    Step,
    /// As `Step`.
    Change,
    /// As `Step`.
    Program(#[allow(dead_code, reason = "`spawn` comes with M2.33")] Program),
    Tiling(Tiling),
    Switch(bool),
    Size(u32, u32),
}

/// The milestone that brings most of the actions to come, with the keys themselves.
const OWNERS_INPUT: Option<&str> = Some("M2.33");

/// An action that is built.
const fn built(
    name: &'static str,
    argument: Argument,
    command: fn(Given) -> Option<Command>,
    example: &'static str,
    about: &'static str,
) -> Entry {
    Entry {
        name,
        argument,
        wraps: false,
        command: Some(command),
        waits: None,
        about,
        example,
    }
}

/// An action whose name alone is known.
const fn waiting(
    name: &'static str,
    argument: Argument,
    waits: Option<&'static str>,
    example: &'static str,
    about: &'static str,
) -> Entry {
    Entry {
        name,
        argument,
        wraps: false,
        command: None,
        waits,
        about,
        example,
    }
}

/// Every action, in the order of the reference page.
#[rustfmt::skip]
pub(crate) const ACTIONS: &[Entry] = &[
    waiting("spawn", Argument::Program, OWNERS_INPUT, "spawn \"ghostty\" \"+new-window\"",
        "Starts a program with its arguments, without a shell."),
    waiting("spawn-terminal", Argument::None, OWNERS_INPUT, "spawn-terminal",
        "Starts the first terminal found of those that Yuna knows, for a session without a file of its own."),
    Entry {
        wraps: true,
        ..built("focus", Argument::Direction,
            |given| match given { Given::Direction(to) => Some(Command::Focus(to)), _ => None },
            "focus \"left\"",
            "Goes to the next window that way, or to the next screen. With `wrap=#true`, in columns, the last window leads \
             back to the first.")
    },
    waiting("switch-focus-floating", Argument::None, OWNERS_INPUT, "switch-focus-floating",
        "Goes from the floating windows to the others, and back."),
    built("focus-workspace", Argument::Workspace,
        |given| match given { Given::Workspace(name) => Some(Command::FocusWorkspace(name)), _ => None },
        "focus-workspace \"1\"", "Shows this workspace, on its own screen."),
    built("focus-workspace-relative", Argument::UpOrDown,
        |given| match given { Given::Direction(to) => Some(Command::FocusWorkspaceRelative(to)), _ => None },
        "focus-workspace-relative \"up\"", "Shows the previous workspace of the screen, or the next."),
    built("move-focused", Argument::Direction,
        |given| match given { Given::Direction(to) => Some(Command::MoveFocused(to)), _ => None },
        "move-focused \"left\"", "Moves the window, or its column, one place that way."),
    waiting("join-or-leave-column", Argument::LeftOrRight, OWNERS_INPUT, "join-or-leave-column \"left\"",
        "Puts a window alone in its column into the next one that way; takes any other out of its column."),
    built("move-window-to-workspace", Argument::Workspace,
        |given| match given {
            Given::Workspace(workspace) => Some(Command::MoveWindowToWorkspace { window: None, workspace }),
            _ => None,
        },
        "move-window-to-workspace \"1\"", "Moves the window to this workspace, and follows it."),
    waiting("move-window-to-workspace-relative", Argument::UpOrDown, OWNERS_INPUT,
        "move-window-to-workspace-relative \"up\"",
        "Moves the window to the previous workspace of the screen, or the next, and follows it."),
    waiting("move-window-to-output", Argument::Direction, OWNERS_INPUT, "move-window-to-output \"left\"",
        "Moves the window to the screen that way, and follows it."),
    built("toggle-special", Argument::Workspace,
        |given| match given { Given::Workspace(name) => Some(Command::ToggleSpecial(name)), _ => None },
        "toggle-special \"notes\"", "Shows this special workspace over the others, or hides it."),
    built("move-window-to-special", Argument::Workspace,
        |given| match given {
            Given::Workspace(special) => Some(Command::MoveWindowToSpecial { window: None, special }),
            _ => None,
        },
        "move-window-to-special \"notes\"", "Puts the window aside in this special workspace, without following it."),
    built("add-workspace", Argument::Workspace,
        |given| match given {
            Given::Workspace(name) => Some(Command::AddWorkspace { name, output: None }),
            _ => None,
        },
        "add-workspace \"music\"", "Adds an empty workspace of this name on the screen."),
    built("remove-workspace", Argument::Workspace,
        |given| match given { Given::Workspace(name) => Some(Command::RemoveWorkspace(name)), _ => None },
        "remove-workspace \"music\"", "Takes its name from a workspace, which goes once it is empty and not shown."),
    built("close-window", Argument::None, |_| Some(Command::CloseWindow(None)),
        "close-window", "Asks the window to close."),
    built("minimise", Argument::None, |_| Some(Command::Minimise(None)),
        "minimise", "Takes the window off the screen, until it is asked for again."),
    waiting("toggle-floating", Argument::None, OWNERS_INPUT, "toggle-floating",
        "Makes the window float over the others, or lays it out again."),
    built("set-floating", Argument::Switch,
        |given| match given { Given::Switch(on) => Some(Command::SetFloating { window: None, on }), _ => None },
        "set-floating #true", "Makes the window float, or not."),
    built("set-floating-size", Argument::Size,
        |given| match given {
            Given::Size(width, height) => Some(Command::SetFloatingSize { window: None, width, height }),
            _ => None,
        },
        "set-floating-size 1280 720", "Asks a floating window for this width and this height, in logical pixels."),
    waiting("toggle-pinned", Argument::None, OWNERS_INPUT, "toggle-pinned",
        "Shows a floating window over every workspace of its screen, or on its own alone."),
    waiting("toggle-full-width", Argument::None, OWNERS_INPUT, "toggle-full-width",
        "Gives the window's column the screen's width, or its own."),
    built("set-full-width", Argument::Switch,
        |given| match given { Given::Switch(on) => Some(Command::SetFullWidth { window: None, on }), _ => None },
        "set-full-width #true", "Gives the window's column the screen's width, or its own when `#false`."),
    waiting("toggle-fullscreen", Argument::None, OWNERS_INPUT, "toggle-fullscreen",
        "Gives the window the whole screen, or its place back."),
    built("set-fullscreen", Argument::Switch,
        |given| match given { Given::Switch(on) => Some(Command::SetFullscreen { window: None, on }), _ => None },
        "set-fullscreen #true", "Gives the window the whole screen, or its place back when `#false`."),
    waiting("cycle-width", Argument::Step, OWNERS_INPUT, "cycle-width \"next\"",
        "Gives the column the next width of `preset-column-widths`, or the previous. In dwindle, the split moves, from M2.42."),
    waiting("change-width", Argument::Change, OWNERS_INPUT, "change-width \"+10%\"",
        "Widens or narrows the column by this share of the screen. In dwindle, the split moves, from M2.42."),
    waiting("cycle-height", Argument::Step, Some("M2.42"), "cycle-height \"next\"",
        "Gives the window the next height of `preset-window-heights`, or the previous."),
    waiting("change-height", Argument::Change, Some("M2.42"), "change-height \"+10%\"",
        "Makes the window taller or shorter by this share of the screen."),
    waiting("turn-split", Argument::None, Some("M2.42"), "turn-split",
        "In dwindle, puts the two sides of the split one above the other, or side by side."),
    built("set-tiling", Argument::Tiling,
        |given| match given { Given::Tiling(tiling) => Some(Command::SetTiling(tiling)), _ => None },
        "set-tiling \"dwindle\"", "Lays the workspace out in columns, or in dwindle."),
    waiting("switch-keyboard-layout", Argument::Step, OWNERS_INPUT, "switch-keyboard-layout \"next\"",
        "Types with the next layout of `xkb`, or the previous."),
    waiting("lock", Argument::None, Some("M2.38"), "lock", "Locks the session."),
    waiting("log-out", Argument::None, Some("M2.32"), "log-out", "Ends the session."),
    waiting("turn-off-outputs", Argument::None, Some("M2.36"), "turn-off-outputs",
        "Turns the screens off, until a key or the mouse moves."),
];

impl Entry {
    /// Whether a key held does it again unless its line says otherwise: what is done by steps.
    pub(crate) fn repeats(&self) -> bool {
        ["focus", "move", "change"]
            .iter()
            .any(|step| self.name.split('-').next() == Some(step))
    }

    /// The action of `given`.
    pub(crate) fn action(&self, given: Given) -> Action {
        // An entry that is built gives a command for each argument of its own kind, as a test checks.
        self.command
            .and_then(|command| command(given))
            .map_or(Action::NotBuilt(self.name), Action::Command)
    }
}

impl Argument {
    /// What a file writes for it.
    pub(crate) fn form(self) -> &'static str {
        match self {
            Argument::None => "nothing",
            Argument::Direction => "\"left\", \"right\", \"up\" or \"down\"",
            Argument::UpOrDown => "\"up\" or \"down\"",
            Argument::LeftOrRight => "\"left\" or \"right\"",
            Argument::Workspace => "a workspace's name, such as \"1\"",
            Argument::Step => "\"next\" or \"previous\"",
            Argument::Change => "a change from \"-100%\" to \"+100%\", such as \"+10%\"",
            Argument::Program => "a program, then its arguments, each a text",
            Argument::Tiling => "\"scrolling\" or \"dwindle\"",
            Argument::Switch => "#true or #false",
            Argument::Size => "a width and a height, such as 1280 720",
        }
    }
}

/// The direction of one of `allowed` that `word` names.
pub(crate) fn direction(word: &str, allowed: Argument) -> Option<Direction> {
    let sideways = matches!(allowed, Argument::Direction | Argument::LeftOrRight);
    let upright = matches!(allowed, Argument::Direction | Argument::UpOrDown);
    match word {
        "left" if sideways => Some(Direction::Left),
        "right" if sideways => Some(Direction::Right),
        "up" if upright => Some(Direction::Up),
        "down" if upright => Some(Direction::Down),
        _ => None,
    }
}

/// Whether `word` is a change such as `+10%`: a sign, a whole number from 1 to 100, and `%`.
pub(crate) fn is_change(word: &str) -> bool {
    word.strip_prefix(['+', '-'])
        .and_then(|rest| rest.strip_suffix('%'))
        .filter(|digits| digits.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|digits| digits.parse::<u32>().ok())
        .is_some_and(|share| (1..=100).contains(&share))
}

/// The most bytes of a workspace's name, as for one that a command names.
const LONGEST_WORKSPACE_NAME: usize = 256;

/// `name`, for a workspace: some text, on one line, short enough to be shown.
pub(crate) fn workspace_name(name: &str) -> Result<String, Fault> {
    if name.trim().is_empty() {
        return Err(Fault::new(
            "a workspace's name is empty",
            "write a name, such as \"1\"",
        ));
    }
    if name.len() > LONGEST_WORKSPACE_NAME || name.chars().any(char::is_control) {
        return Err(Fault::new(
            format!("{} is no workspace's name", quoted(name)),
            format!("write one line of {LONGEST_WORKSPACE_NAME} bytes at most"),
        ));
    }
    Ok(name.to_owned())
}

/// The name of each action that a file may write, and whether it is built.
pub fn action_names() -> impl Iterator<Item = (&'static str, bool)> {
    ACTIONS
        .iter()
        .map(|entry| (entry.name, entry.waits.is_none()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_action_is_built_or_waits_and_a_built_one_gives_a_command() {
        for entry in ACTIONS {
            assert_eq!(
                entry.command.is_none(),
                entry.waits.is_some(),
                "{}",
                entry.name
            );
            let given = match entry.argument {
                Argument::None => Given::Nothing,
                Argument::Direction | Argument::UpOrDown => Given::Direction(Direction::Up),
                Argument::LeftOrRight => Given::Direction(Direction::Left),
                Argument::Workspace => Given::Workspace("1".to_owned()),
                Argument::Step => Given::Step,
                Argument::Change => Given::Change,
                Argument::Program => Given::Program(Program {
                    name: "true".to_owned(),
                    arguments: Vec::new(),
                }),
                Argument::Tiling => Given::Tiling(Tiling::Dwindle),
                Argument::Switch => Given::Switch(true),
                Argument::Size => Given::Size(1, 1),
            };
            let built = matches!(entry.action(given), Action::Command(_));
            assert_eq!(built, entry.command.is_some(), "{}", entry.name);
        }
    }

    #[test]
    fn what_is_done_by_steps_repeats_and_nothing_else() {
        let repeating: Vec<&str> = ACTIONS
            .iter()
            .filter(|entry| entry.repeats())
            .map(|entry| entry.name)
            .collect();
        assert_eq!(
            repeating,
            [
                "focus",
                "focus-workspace",
                "focus-workspace-relative",
                "move-focused",
                "move-window-to-workspace",
                "move-window-to-workspace-relative",
                "move-window-to-output",
                "move-window-to-special",
                "change-width",
                "change-height",
            ]
        );
    }

    #[test]
    fn a_change_has_a_sign_and_a_share() {
        for good in ["+10%", "-100%", "+1%"] {
            assert!(is_change(good), "{good}");
        }
        for bad in [
            "10%", "+10", "+0%", "+101%", "+%", "++1%", "+1.5%", "%", "", "+١%",
        ] {
            assert!(!is_change(bad), "{bad}");
        }
    }
}
