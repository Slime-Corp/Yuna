//! What the `configuration` read answers: the file that Yuna read as it started, and what is wrong in it
//! ([the rules](../../../docs/rules/configuration.md)). Yuna's program reads the file and tells the
//! socket; the socket knows nothing of how it is written.

use serde_json::{Value, json};

/// Where the settings in force come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConfigurationSource {
    /// This Yuna was asked to read no file.
    #[default]
    None,
    /// The file.
    File,
    /// The copy of the last file that could be read: this one could not.
    LastRead,
    /// Yuna's own defaults: no file is there, or none could be read.
    Defaults,
}

impl ConfigurationSource {
    fn name(self) -> &'static str {
        match self {
            ConfigurationSource::None => "none",
            ConfigurationSource::File => "file",
            ConfigurationSource::LastRead => "last_read",
            ConfigurationSource::Defaults => "defaults",
        }
    }
}

/// What a Yuna tells of its configuration.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Configuration {
    /// Where its settings come from.
    pub source: ConfigurationSource,
    /// The file asked, read or not, as text.
    pub file: Option<String>,
    /// What is wrong in the file, and what waits, in its order.
    pub messages: Vec<ConfigurationMessage>,
    /// How many errors more it holds.
    pub errors_left_out: usize,
}

/// Something wrong in the file, or that waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigurationMessage {
    /// Whether it is wrong, or only not built yet.
    pub is_error: bool,
    /// Its line and its column, from 1; none for the whole file, one that cannot be opened.
    pub place: Option<(u32, u32)>,
    /// What there is to tell.
    pub message: String,
    /// What to write instead; empty when there is nothing to.
    pub fix: String,
}

impl Configuration {
    /// The answer: `{"configuration": {"source", "file", "messages", "errors_left_out"}}`.
    pub(crate) fn json(&self) -> Value {
        let messages: Vec<Value> = self
            .messages
            .iter()
            .map(ConfigurationMessage::json)
            .collect();
        json!({
            "configuration": {
                "source": self.source.name(),
                "file": self.file,
                "messages": messages,
                "errors_left_out": self.errors_left_out,
            }
        })
    }
}

impl ConfigurationMessage {
    fn json(&self) -> Value {
        json!({
            "severity": if self.is_error { "error" } else { "warning" },
            "line": self.place.map(|(line, _)| line),
            "column": self.place.map(|(_, column)| column),
            "message": self.message,
            "fix": self.fix,
        })
    }
}
