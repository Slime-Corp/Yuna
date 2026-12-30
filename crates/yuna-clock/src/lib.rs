//! Yuna's clock: the time the frame loop reads, and the deadlines it waits for
//! ([ADR-0118](../../../docs/adr/0118-frames-presentation-times-and-the-clock.md)).
//!
//! This crate is level 1 of the crate map, and depends on nothing. It reads no system clock itself:
//! [`Clock::new`] is given the function that does.
//!
//! - **In real mode**, time is that function's, `CLOCK_MONOTONIC` in Yuna. The clock wakes nobody: its
//!   user arms one timer at the earliest deadline ([`Clock::next_deadline`]).
//! - **In manual mode**, for tests and for agents that step time, time starts at the real one and moves
//!   only when its user moves it; its user runs each deadline passed, in order ([`Clock::take_due`]).
//!
//! What a deadline is for is its user's own type, `D`: the clock compares two of them, no more. Each is
//! armed once at most, so that the clock holds as many as `D` has values in use. At rest none is, and
//! nothing is to wake.

#![forbid(unsafe_code)]

use std::time::Duration;

/// How the clock's time moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockMode {
    /// `CLOCK_MONOTONIC`: deadlines fire on their own.
    Real,
    /// Time starts at the real monotonic time and moves only when a test, or an agent through
    /// MCP's `clock` tool, advances it.
    Manual,
}

/// The time and the armed deadlines. See the module's documentation.
#[derive(Debug)]
pub struct Clock<D> {
    mode: ClockMode,
    /// The real time.
    real: fn() -> Duration,
    /// Manual mode's time; unused in real mode.
    manual_now: Duration,
    /// Armed deadlines, in the order they were first armed: few enough, two or three an output and one of
    /// each other kind, that a scan costs less than any ordered structure.
    deadlines: Vec<(Duration, D)>,
}

impl<D: Copy + PartialEq> Clock<D> {
    /// A clock whose time moves as `mode` says, `real` giving the real one; nothing is armed.
    pub fn new(mode: ClockMode, real: fn() -> Duration) -> Clock<D> {
        Clock {
            mode,
            real,
            manual_now: real(),
            deadlines: Vec::new(),
        }
    }

    /// How time moves.
    pub fn mode(&self) -> ClockMode {
        self.mode
    }

    /// The current time, on `CLOCK_MONOTONIC`'s scale.
    pub fn now(&self) -> Duration {
        match self.mode {
            ClockMode::Real => self.real_now(),
            ClockMode::Manual => self.manual_now,
        }
    }

    /// The real time, `CLOCK_MONOTONIC`, in either mode.
    pub fn real_now(&self) -> Duration {
        (self.real)()
    }

    /// In manual mode, moves time forward by `by` without running any deadline, as work that
    /// takes time would: the deadlines it passes run when the advance in progress goes on. In real
    /// mode, does nothing: real time moves by itself.
    pub fn pass(&mut self, by: Duration) {
        if self.mode == ClockMode::Manual {
            self.manual_now = self.manual_now.saturating_add(by);
        }
    }

    /// Sets manual time to `to`, unless that would move it back.
    pub fn move_to(&mut self, to: Duration) {
        if self.mode == ClockMode::Manual {
            self.manual_now = self.manual_now.max(to);
        }
    }

    /// Arms `deadline` at `at`; if it is already armed, it keeps the earlier of the two times.
    pub fn arm(&mut self, deadline: D, at: Duration) {
        match self.deadlines.iter_mut().find(|(_, d)| *d == deadline) {
            Some((armed_at, _)) => *armed_at = (*armed_at).min(at),
            None => self.deadlines.push((at, deadline)),
        }
    }

    /// Disarms `deadline`, if it is armed.
    pub fn disarm(&mut self, deadline: D) {
        self.deadlines.retain(|(_, d)| *d != deadline);
    }

    /// Whether `deadline` is armed.
    pub fn is_armed(&self, deadline: D) -> bool {
        self.deadlines.iter().any(|(_, d)| *d == deadline)
    }

    /// The earliest armed deadline's time; none at rest.
    pub fn next_deadline(&self) -> Option<Duration> {
        self.next_due().map(|(at, _)| at)
    }

    /// The earliest armed deadline, with its time: of two due at the same time, the one armed
    /// first, as [`Clock::take_due`] takes them; none at rest.
    pub fn next_due(&self) -> Option<(Duration, D)> {
        self.deadlines.iter().copied().min_by_key(|(at, _)| *at)
    }

    /// Disarms and returns the earliest deadline due at `until` or before; of two due at the same
    /// time, the one armed first.
    pub fn take_due(&mut self, until: Duration) -> Option<(Duration, D)> {
        let index = self
            .deadlines
            .iter()
            .enumerate()
            .filter(|(_, (at, _))| *at <= until)
            .min_by_key(|(_, (at, _))| *at)
            .map(|(index, _)| index)?;
        Some(self.deadlines.remove(index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Deadline {
        HiddenFrames,
        Refresh(u32),
    }

    /// Any time that goes on by itself: the clock asks no more of it.
    fn real() -> Duration {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("a time after 1970")
    }

    fn clock(mode: ClockMode) -> Clock<Deadline> {
        Clock::new(mode, real)
    }

    #[test]
    fn manual_time_moves_only_when_told_and_never_back() {
        let mut clock = clock(ClockMode::Manual);
        let start = clock.now();
        assert_eq!(clock.now(), start);
        clock.pass(3 * MS);
        assert_eq!(clock.now(), start + 3 * MS);
        clock.move_to(start);
        assert_eq!(clock.now(), start + 3 * MS);
    }

    #[test]
    fn manual_time_starts_at_the_real_monotonic_time() {
        let real = clock(ClockMode::Real);
        let before = real.now();
        let manual = clock(ClockMode::Manual);
        assert!(manual.now() >= before && manual.now() <= real.now());
    }

    #[test]
    fn a_deadline_armed_twice_keeps_its_earlier_time() {
        let mut clock = clock(ClockMode::Manual);
        let t = clock.now();
        clock.arm(Deadline::HiddenFrames, t + 5 * MS);
        clock.arm(Deadline::HiddenFrames, t + 9 * MS);
        assert_eq!(clock.next_deadline(), Some(t + 5 * MS));
        clock.arm(Deadline::HiddenFrames, t + 2 * MS);
        assert_eq!(clock.next_deadline(), Some(t + 2 * MS));
    }

    #[test]
    fn due_deadlines_come_out_in_order_of_time_then_of_arming() {
        let mut clock = clock(ClockMode::Manual);
        let t = clock.now();
        let (a, b) = (1, 2);
        clock.arm(Deadline::Refresh(a), t + 4 * MS);
        clock.arm(Deadline::HiddenFrames, t + 2 * MS);
        clock.arm(Deadline::Refresh(b), t + 4 * MS);
        assert_eq!(clock.take_due(t + MS), None);
        let due: Vec<_> = std::iter::from_fn(|| clock.take_due(t + 4 * MS)).collect();
        assert_eq!(
            due,
            vec![
                (t + 2 * MS, Deadline::HiddenFrames),
                (t + 4 * MS, Deadline::Refresh(a)),
                (t + 4 * MS, Deadline::Refresh(b)),
            ]
        );
        assert_eq!(clock.next_deadline(), None);
    }

    #[test]
    fn disarming_leaves_nothing_armed() {
        let mut clock = clock(ClockMode::Manual);
        let t = clock.now();
        clock.arm(Deadline::HiddenFrames, t);
        assert!(clock.is_armed(Deadline::HiddenFrames));
        clock.disarm(Deadline::HiddenFrames);
        assert!(!clock.is_armed(Deadline::HiddenFrames));
        assert_eq!(clock.next_deadline(), None);
    }

    #[test]
    fn real_mode_ignores_manual_moves() {
        let mut clock = clock(ClockMode::Real);
        let before = clock.now();
        clock.pass(Duration::from_secs(3600));
        assert!(clock.now() < before + Duration::from_secs(3600));
    }
}
