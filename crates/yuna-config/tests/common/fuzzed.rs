//! What holds of a file whatever it holds: shared by the tests and by the fuzz target `configuration`.

use std::time::Duration;

use yuna_config::{MAX_ERRORS, MAX_OUTPUTS, MAX_WORKSPACES, Spring};

/// Reads `bytes`, which are a file's when they are text.
pub fn replay(bytes: &[u8]) {
    if let Ok(text) = std::str::from_utf8(bytes) {
        check(text);
    }
}

/// Reads `text`: an error at its place, or settings that a session can start from.
pub fn check(text: &str) {
    let rest_time = |spring: Spring| Duration::from_secs_f64(10.0 / spring.stiffness.sqrt());
    let reading = match yuna_config::read(text, &rest_time) {
        Ok(reading) => reading,
        Err(error) => {
            assert!(error.line > 0 && error.column > 0, "{error}");
            return;
        }
    };
    let settings = &reading.settings;
    assert!(!settings.bindings.is_empty());
    assert!(!settings.layout.preset_column_widths.is_empty());
    assert!(!settings.layout.preset_window_heights.is_empty());
    assert!(settings.outputs.len() <= MAX_OUTPUTS);
    assert!(settings.workspaces.len() <= MAX_WORKSPACES);
    assert!(reading.errors().count() <= MAX_ERRORS);
    let mut messages = reading.messages.iter();
    assert!(messages.all(|message| message.line > 0 && message.column > 0));
}
