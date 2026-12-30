//! What a screen is driven at.

use std::fmt;
use std::time::Duration;

/// The slowest refresh rate accepted, in Hz.
const MIN_RATE: f64 = 1.0;
/// The fastest refresh rate accepted, in Hz.
const MAX_RATE: f64 = 1_000.0;
/// Picoseconds in a second over millihertz: a refresh period in nanoseconds is this over the
/// rate in millihertz.
pub(crate) const NANOS_PER_SECOND_IN_MILLIHERTZ: u128 = 1_000_000_000_000;

/// A size in physical pixels, a refresh rate, and the least rate of a VRR range, none at a fixed rate.
/// Checked as it is made: its sides are positive, and its rates within bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    width: u32,
    height: u32,
    refresh_millihertz: u32,
    vrr_min_millihertz: Option<u32>,
}

/// Why a mode was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidMode(pub String);

impl fmt::Display for InvalidMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for InvalidMode {}

impl Mode {
    /// A mode of `width` × `height` physical pixels, refreshed `rate` times a second. Refused unless
    /// both sides are positive and the rate between 1 and 1,000 Hz.
    pub fn new(width: u32, height: u32, rate: f64) -> Result<Mode, InvalidMode> {
        if width == 0 || height == 0 {
            return Err(InvalidMode(format!(
                "an output of {width} × {height} pixels has no area"
            )));
        }
        if !(MIN_RATE..=MAX_RATE).contains(&rate) {
            return Err(InvalidMode(format!(
                "a refresh rate of {rate} Hz is outside {MIN_RATE}–{MAX_RATE} Hz"
            )));
        }
        Ok(Mode {
            width,
            height,
            // Within 1–1,000 Hz, the rate in millihertz fits a u32 and is at least 1,000.
            refresh_millihertz: (rate * 1_000.0).round() as u32,
            vrr_min_millihertz: None,
        })
    }

    /// The same mode under VRR, over `min_rate` to its rate, in Hz
    /// ([ADR-0119](../../../docs/adr/0119-emulated-vrr-as-amdgpu-and-the-owners-monitor-do.md)).
    /// Refused unless its rate is at least twice `min_rate`: a narrower range takes a path of
    /// amdgpu's that Yuna does not emulate.
    pub fn with_vrr(self, min_rate: f64) -> Result<Mode, InvalidMode> {
        let rate = self.rate();
        if !(MIN_RATE..=rate / 2.0).contains(&min_rate) {
            return Err(InvalidMode(format!(
                "a VRR range of {min_rate} to {rate} Hz is refused: its least rate must be \
                 at least {MIN_RATE} Hz and at most half its rate"
            )));
        }
        Ok(Mode {
            vrr_min_millihertz: Some((min_rate * 1_000.0).round() as u32),
            ..self
        })
    }

    /// Its width in physical pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Its height in physical pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Its refresh rate in millihertz.
    pub fn refresh_millihertz(&self) -> u32 {
        self.refresh_millihertz
    }

    /// Its refresh rate in Hz.
    pub fn rate(&self) -> f64 {
        hertz(self.refresh_millihertz)
    }

    /// The least rate of its VRR range, in millihertz; none at a fixed rate.
    pub fn vrr_min_millihertz(&self) -> Option<u32> {
        self.vrr_min_millihertz
    }

    /// The least rate of its VRR range, in Hz; none at a fixed rate.
    pub fn vrr_min(&self) -> Option<f64> {
        self.vrr_min_millihertz.map(hertz)
    }

    /// Whether it refreshes as `other` does: at the same rate, over the same VRR range.
    pub fn has_timing_of(&self, other: &Mode) -> bool {
        (self.refresh_millihertz, self.vrr_min_millihertz)
            == (other.refresh_millihertz, other.vrr_min_millihertz)
    }

    /// The time between two refreshes at its rate, to the nanosecond below.
    pub fn period(&self) -> Duration {
        let nanos = NANOS_PER_SECOND_IN_MILLIHERTZ / u128::from(self.refresh_millihertz);
        Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
    }
}

/// A rate in Hz, from millihertz.
fn hertz(millihertz: u32) -> f64 {
    f64::from(millihertz) / 1_000.0
}
