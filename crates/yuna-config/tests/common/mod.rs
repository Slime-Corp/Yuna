//! What every test of a file does.

use std::time::Duration;

use yuna_config::{Reading, Spring};

/// A spring's time to rest, about as `yuna-motion` finds it for the springs of these tests: slow when it
/// is soft.
pub fn rest_time(spring: Spring) -> Duration {
    Duration::from_secs_f64(10.0 / spring.stiffness.sqrt())
}

/// `text` read, which is KDL.
#[allow(dead_code, reason = "one of the tests' files reads what is none")]
pub fn read(text: &str) -> Reading {
    yuna_config::read(text, &rest_time).unwrap_or_else(|error| panic!("{text}\n{error}"))
}
