//! Yuna's configuration: a KDL 2.0 text read into [`Settings`], and what is wrong in it placed by line
//! and column ([the rules](../../../docs/rules/configuration.md)).
//!
//! `uwui-kdl` reads the text; this crate gives the meaning, from tables that hold every setting, every
//! action and every key's name. The reader follows them, an error's fix is found in them, and
//! [`reference()`] writes `docs/configuration.md` from them.
//!
//! ```
//! let text = "layout { gaps 6; tilling \"scrolling\"; }";
//! let reading = yuna_config::read(text, &|_| std::time::Duration::ZERO).expect("it is KDL");
//! assert_eq!(reading.settings.layout.gaps.inner, 6.0);
//! let error = reading.errors().next().expect("a word misspelt");
//! assert_eq!((error.line, error.column), (1, 18));
//! assert_eq!(error.fix, "write `tiling`");
//! ```
//!
//! # What it promises
//!
//! - **A text that is KDL gives settings**, whatever its errors: a setting unknown or wrong keeps its
//!   default, and the rest holds. A line of `binds` that is wrong binds nothing.
//! - **What is known and not built yet is a warning**, told once, and never an error.
//! - **[`Settings::default`] holds a terminal and a way out.**
//! - **No text makes it panic, nor take long**: a text is [`MAX_TEXT`] bytes at most and holds 2^16 nodes
//!   and values, and [`MAX_ERRORS`] errors are told.
//!   `tests/hostile.rs` times the largest, and the weekly fuzzing tries others.
//!
//! It opens no file and knows neither the machine nor the compositor: who calls it reads the text, and
//! turns the settings into the layout's, the motion's and the core's.

#![forbid(unsafe_code)]

mod actions;
mod binds;
mod keys;
mod nearest;
mod reader;
mod reference;
mod settings;
mod table;

use std::time::Duration;

use uwui_kdl::{Error, Fault, Limits};

pub use actions::{Action, action_names};
pub use keys::{KEY_NAMES, Key, KeyName, Modifiers};
pub use reader::{MAX_ERRORS, Message, Severity};
pub use reference::reference;
pub use settings::{
    Acceleration, Animations, Binding, Border, Colour, Cursor, Curve, Fade, Gaps, Keyboard, Layout,
    Length, Mode, Output, Pointer, Program, Settings, Spring, Turn, Workspace,
};
pub use table::{MAX_OUTPUTS, MAX_WORKSPACES};

/// The most bytes of a text: a hundred times what a long configuration takes.
pub const MAX_TEXT: usize = 1 << 20;

/// A text once read.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    /// What it sets, over the defaults.
    pub settings: Settings,
    /// Its errors and its warnings, in the text's order.
    pub messages: Vec<Message>,
    /// How many errors past [`MAX_ERRORS`] are not told.
    pub errors_left_out: usize,
}

impl Reading {
    /// Its errors alone, those told.
    pub fn errors(&self) -> impl Iterator<Item = &Message> {
        self.messages
            .iter()
            .filter(|message| message.severity == Severity::Error)
    }
}

/// Reads `text`. `rest_time` says how long a spring takes from one end of the largest screen to the
/// other, which only `yuna-motion` knows.
///
/// # Errors
///
/// The one place where `text` is not KDL 2.0, passes a limit, or holds nothing at all, not even a
/// comment, as a file cut by a full disk: then it says nothing of what its writer wants.
pub fn read(text: &str, rest_time: &dyn Fn(Spring) -> Duration) -> Result<Reading, Message> {
    let refused = |error| Message::from_error(Severity::Error, error);
    let limits = Limits {
        size: MAX_TEXT,
        items: 1 << 16,
        ..Limits::DEFAULT
    };
    if text
        .trim_matches(|character: char| character.is_whitespace() || character == '\u{feff}')
        .is_empty()
    {
        let fault = Fault::new(
            "the file is empty",
            "write a setting, or a comment to keep every default",
        );
        return Err(refused(Error::at(text, 0, fault)));
    }
    let document = uwui_kdl::read_within(text, &limits).map_err(refused)?;
    let mut settings = Settings::default();
    let mut reader = reader::Reader::new(text, rest_time);
    reader.block(document.nodes(), table::FILE, "", &mut settings);
    let (messages, errors_left_out) = reader.finish();
    Ok(Reading {
        settings,
        messages,
        errors_left_out,
    })
}
