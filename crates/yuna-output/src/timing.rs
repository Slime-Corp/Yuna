//! When an output refreshes, and so when a frame shows: at boundaries a fixed period apart, or as a VRR
//! panel does (`vrr.rs`).

use std::time::Duration;

use crate::mode::{Mode, NANOS_PER_SECOND_IN_MILLIHERTZ};
use crate::vrr::Panel;

/// A refresh of an output: its number, counting from 0 at the output's creation, and when it
/// starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefreshAt {
    /// Its number.
    pub seq: u64,
    /// When it starts, on Yuna's clock.
    pub at: Duration,
}

/// The later of two refreshes, by number.
pub fn later(a: RefreshAt, b: RefreshAt) -> RefreshAt {
    if b.seq > a.seq { b } else { a }
}

/// When an output refreshes: at boundaries a fixed period apart, or as a VRR panel does
/// ([ADR-0023](../../../docs/adr/0023-frames-presentation-and-the-clock.md),
/// [ADR-0046](../../../docs/adr/0046-emulated-vrr-amdgpus-rule-checked-on-the-monitor.md)).
///
/// Its boundaries, or its panel, count refreshes from 0 at their start: the output's creation,
/// the last change of its rate or VRR range, or the last refresh that its screen told ([`Timing::learn`]). The output's own numbers go on across a change:
/// their refresh `k` is the output's refresh `first_seq + k`, so that presentation feedback
/// never counts back.
#[derive(Debug)]
pub struct Timing {
    /// The output's refresh that is its boundaries' or its panel's refresh 0.
    first_seq: u64,
    cadence: Cadence,
}

#[derive(Debug)]
enum Cadence {
    Fixed(Boundaries),
    Variable(Panel),
}

impl Timing {
    /// The timing of `mode` whose refresh `first_seq` begins at `start`: at a fixed rate,
    /// boundaries a period apart from then; under VRR, a panel whose refresh in progress began
    /// then.
    pub fn new(mode: &Mode, start: Duration, first_seq: u64) -> Timing {
        let rate = mode.refresh_millihertz();
        let cadence = match mode.vrr_min_millihertz() {
            Some(min) => Cadence::Variable(Panel::new(min, rate, start)),
            None => Cadence::Fixed(Boundaries {
                created_at: start,
                refresh_millihertz: rate,
            }),
        };
        Timing { first_seq, cadence }
    }

    /// Whether it runs under VRR.
    pub fn is_variable(&self) -> bool {
        matches!(self.cadence, Cadence::Variable(_))
    }

    /// Follows a change of its screen's mode from `old` to `mode`; one that keeps the rate and the VRR range
    /// changes nothing. `last` is the latest refresh a frame was promised or aimed at: the new timing begins
    /// at `now`, or at `last` if that is later, which is still shown as promised. The first refresh after it
    /// takes the number the old timing's next would have had, so that refreshes keep counting through the
    /// change.
    pub fn follow(&mut self, old: &Mode, mode: &Mode, now: Duration, last: RefreshAt) {
        if mode.has_timing_of(old) {
            return;
        }
        let next = self.reachable(now, last, false);
        *self = Timing::new(mode, now.max(last.at), next.seq.saturating_sub(1));
    }

    /// Learns that a frame promised refresh `promised` showed at `at`, and gives the refresh that it was: the one whose
    /// boundary is the nearest, never one before `promised`. The boundaries are counted from there, and keep their
    /// numbers. A panel under VRR, which only Yuna plays today, begins where it says itself: it learns nothing.
    pub fn learn(&mut self, at: Duration, promised: u64) -> RefreshAt {
        let Cadence::Fixed(boundaries) = &mut self.cadence else {
            return RefreshAt { seq: promised, at };
        };
        let nearest = boundaries.first_at_or_after(at.saturating_sub(boundaries.period() / 2));
        let seq = self.first_seq.saturating_add(nearest).max(promised);
        boundaries.created_at = at;
        self.first_seq = seq;
        RefreshAt { seq, at }
    }

    /// The output's refresh `seq` as its boundaries or its panel number it. A refresh is never
    /// asked of before `first_seq`: the output's last refresh is that one at least.
    fn own(&self, seq: u64) -> u64 {
        seq.saturating_sub(self.first_seq)
    }

    /// The first refresh a frame ready at `ready` can show at, after the output's `last`: at a
    /// fixed rate, the first boundary at or after it; under VRR, the panel's answer. With
    /// `paced`, for a refresh with nothing new to draw, not before a shortest refresh after
    /// `last` either: at rest the panel never learns of a refresh that drew nothing, and callbacks
    /// asked without damage must come once a shortest refresh, never in a loop.
    pub fn reachable(&self, ready: Duration, last: RefreshAt, paced: bool) -> RefreshAt {
        match &self.cadence {
            Cadence::Fixed(boundaries) => {
                let k = boundaries
                    .first_at_or_after(ready)
                    .max(self.own(last.seq) + 1);
                RefreshAt {
                    seq: self.first_seq.saturating_add(k),
                    at: boundaries.at(k),
                }
            }
            Cadence::Variable(panel) => {
                let ready = if paced {
                    let after_last = last.at.saturating_add(panel.shortest());
                    ready.max(after_last.saturating_sub(panel.blank()))
                } else {
                    ready
                };
                let (seq, at) = panel.first_reachable(ready);
                RefreshAt {
                    seq: self.first_seq.saturating_add(seq).max(last.seq + 1),
                    at,
                }
            }
        }
    }

    /// Whether a frame drawn at `now` shows at once: the output is idle. Under VRR, a frame
    /// shows a vertical blank after it is ready at the soonest.
    pub fn is_idle(&self, now: Duration, last: RefreshAt, paced: bool) -> bool {
        match &self.cadence {
            Cadence::Fixed(boundaries) => now >= boundaries.at(self.own(last.seq) + 1),
            Cadence::Variable(panel) => {
                self.reachable(now, last, paced).at == now.saturating_add(panel.blank())
            }
        }
    }

    /// Where a frame whose drawing ended at `ready` is presented, never before the refresh it
    /// aimed at: an earlier one is the frame before's. A VRR panel records it. During a motion
    /// on a VRR output, a refresh that drew nothing shows its frame again through it too
    /// ([ADR-0054](../../../docs/adr/0054-motion-sampled-at-presentation-drawn-apart-from-told.md)).
    ///
    /// A refresh aimed at before the last change of rate is the old rate's: kept if the frame is ready
    /// for it, as it was promised.
    pub fn present(&mut self, ready: Duration, aimed: RefreshAt, last: RefreshAt) -> RefreshAt {
        let before_the_change = aimed.seq <= self.first_seq;
        if before_the_change && ready <= aimed.at {
            return aimed;
        }
        let reached = self.reachable(ready, last, false);
        let presented = if reached.seq < aimed.seq {
            aimed
        } else {
            reached
        };
        let own = self.own(presented.seq);
        if let Cadence::Variable(panel) = &mut self.cadence {
            panel.flip(ready, own, presented.at);
        }
        presented
    }

    /// The time between two refreshes at its rate, a VRR panel's shortest, to the nanosecond below.
    pub fn period(&self) -> Duration {
        match &self.cadence {
            Cadence::Fixed(boundaries) => boundaries.period(),
            Cadence::Variable(panel) => panel.shortest(),
        }
    }

    /// How long a refresh lasts, as `wp_presentation` tells it.
    pub fn refresh_length(&self) -> RefreshLength {
        match &self.cadence {
            Cadence::Fixed(boundaries) => RefreshLength::Fixed(boundaries.period()),
            Cadence::Variable(panel) => RefreshLength::Variable(panel.shortest()),
        }
    }
}

/// How long a refresh lasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshLength {
    /// Always this long.
    Fixed(Duration),
    /// At least this long: a VRR panel's.
    Variable(Duration),
}

/// An output's refresh boundaries at one rate: boundary 0 is when they were made, and boundary
/// `k` comes `k` periods later, to the nanosecond below, computed from the rate so that errors
/// never add up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Boundaries {
    /// When they were made: the output's creation, the last change of its rate, or the last refresh told.
    created_at: Duration,
    refresh_millihertz: u32,
}

impl Boundaries {
    /// The time between two of them, to the nanosecond below.
    fn period(&self) -> Duration {
        let nanos = NANOS_PER_SECOND_IN_MILLIHERTZ / u128::from(self.refresh_millihertz);
        Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
    }

    /// The time of boundary `k`.
    fn at(&self, k: u64) -> Duration {
        let nanos =
            u128::from(k) * NANOS_PER_SECOND_IN_MILLIHERTZ / u128::from(self.refresh_millihertz);
        self.created_at.saturating_add(Duration::from_nanos(
            u64::try_from(nanos).unwrap_or(u64::MAX),
        ))
    }

    /// The first boundary at `time` or after it.
    fn first_at_or_after(&self, time: Duration) -> u64 {
        let elapsed = time.saturating_sub(self.created_at).as_nanos();
        let estimate = (elapsed * u128::from(self.refresh_millihertz))
            .div_ceil(NANOS_PER_SECOND_IN_MILLIHERTZ);
        let mut k = u64::try_from(estimate).unwrap_or(u64::MAX);
        // `at` rounds down: the estimate may be one off either way.
        while k > 0 && self.at(k - 1) >= time {
            k -= 1;
        }
        while self.at(k) < time {
            k += 1;
        }
        k
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boundaries_at_240_hz() -> Boundaries {
        Boundaries {
            created_at: Duration::from_secs(1_000),
            refresh_millihertz: 240_000,
        }
    }

    #[test]
    fn boundaries_are_the_creation_plus_whole_periods() {
        let b = boundaries_at_240_hz();
        assert_eq!(b.at(0), Duration::from_secs(1_000));
        assert_eq!(
            b.at(1),
            Duration::from_secs(1_000) + Duration::from_nanos(4_166_666)
        );
        assert_eq!(
            b.at(3),
            Duration::from_secs(1_000) + Duration::from_nanos(12_500_000)
        );
        // A second of boundaries ends exactly on the second: errors never add up.
        assert_eq!(b.at(240), Duration::from_secs(1_001));
        assert_eq!(b.at(240 * 3_600), Duration::from_secs(4_600));
    }

    #[test]
    fn the_boundary_at_or_after_a_time() {
        let b = boundaries_at_240_hz();
        let start = b.at(0);
        assert_eq!(b.first_at_or_after(start), 0);
        assert_eq!(b.first_at_or_after(b.at(1)), 1);
        assert_eq!(b.first_at_or_after(b.at(1) + Duration::from_nanos(1)), 2);
        assert_eq!(b.first_at_or_after(b.at(1) - Duration::from_nanos(1)), 1);
        // Before the output existed, its first boundary is its creation.
        assert_eq!(b.first_at_or_after(start - Duration::from_secs(1)), 0);
        for k in [7, 239, 240, 241, 100_000] {
            assert_eq!(b.first_at_or_after(b.at(k)), k);
            assert_eq!(b.first_at_or_after(b.at(k) - Duration::from_nanos(1)), k);
            assert_eq!(
                b.first_at_or_after(b.at(k) + Duration::from_nanos(1)),
                k + 1
            );
        }
    }

    #[test]
    fn boundaries_at_a_rate_that_does_not_divide_a_second() {
        let b = Boundaries {
            created_at: Duration::ZERO,
            refresh_millihertz: 59_940,
        };
        for k in [1, 2, 59, 60, 1_000, 1_000_000] {
            assert_eq!(b.first_at_or_after(b.at(k)), k);
            assert!(b.at(k) > b.at(k - 1));
        }
    }

    fn at(seq: u64, at: Duration) -> RefreshAt {
        RefreshAt { seq, at }
    }

    /// From 60 to 240 Hz, 5 ms after refresh 3: the numbers go on, and a frame drawn for refresh 4 of the
    /// old rate keeps it if it is ready by then.
    #[test]
    fn a_change_of_rate_keeps_counting_and_keeps_a_promise() {
        let mode = |rate| Mode::new(1920, 1080, rate).expect("a valid mode");
        let mut timing = Timing::new(&mode(60.0), Duration::ZERO, 0);
        let period = timing.period();
        let last = at(3, timing.reachable(period * 2, at(2, period * 2), false).at);
        let now = last.at + Duration::from_millis(5);
        let promised = timing.reachable(now, last, false);
        assert_eq!(promised.seq, 4);
        timing.follow(&mode(60.0), &mode(240.0), now, promised);
        assert_eq!(timing.period(), Duration::from_nanos(4_166_666));
        let first = timing.reachable(now, promised, false);
        assert_eq!(first, at(5, promised.at + timing.period()));
        assert_eq!(timing.present(now, promised, promised), promised);
        let late = promised.at + Duration::from_nanos(1);
        assert_eq!(timing.present(late, promised, promised), first);
    }

    /// A frame shows at the refresh it was drawn for, however early it is ready, or at the first after it.
    #[test]
    fn a_frame_shows_at_its_refresh_or_the_first_after() {
        let mode = Mode::new(1920, 1080, 240.0).expect("a valid mode");
        let mut timing = Timing::new(&mode, Duration::ZERO, 0);
        let refresh = |k: u32| {
            at(
                u64::from(k),
                Duration::from_nanos(u64::from(k) * 1_000_000_000 / 240),
            )
        };
        let shown = timing.present(refresh(1).at, refresh(3), refresh(0));
        assert_eq!(shown, refresh(3));
        let late = refresh(3).at + Duration::from_nanos(1);
        assert_eq!(timing.present(late, refresh(3), refresh(0)), refresh(4));
    }

    /// A screen whose refreshes begin elsewhere than thought: they are counted from what it told, and keep their numbers.
    #[test]
    fn a_refresh_told_moves_the_boundaries_and_keeps_their_numbers() {
        let mode = Mode::new(1920, 1080, 100.0).expect("a valid mode");
        let ms = Duration::from_millis;
        let start = Duration::from_secs(10);
        let mut timing = Timing::new(&mode, start, 0);
        // Promised at 30 ms, it showed 3 ms later.
        assert_eq!(timing.learn(start + ms(33), 3), at(3, start + ms(33)));
        let next = timing.reachable(start + ms(34), at(3, start + ms(33)), false);
        assert_eq!(next, at(4, start + ms(43)));
        // Two refreshes late, then told a little before its boundary, after many that nobody asked of.
        assert_eq!(timing.learn(start + ms(63), 4), at(6, start + ms(63)));
        assert_eq!(
            timing.learn(start + ms(1_062), 106),
            at(106, start + ms(1_062))
        );
        // Never one before the promised, whatever the clocks say.
        assert_eq!(
            timing.learn(start + ms(1_066), 107),
            at(107, start + ms(1_066))
        );
        let next = timing.reachable(start + ms(1_066), at(107, start + ms(1_066)), false);
        assert_eq!(next, at(108, start + ms(1_076)));
    }
}
