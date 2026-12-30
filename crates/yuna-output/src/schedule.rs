//! When to draw an output's next frame: as late as its recent drawings allow, so that it shows the newest
//! content at the refresh it aims at
//! ([ADR-0118](../../../docs/adr/0118-frames-presentation-times-and-the-clock.md)).

use std::collections::VecDeque;
use std::time::Duration;

use crate::timing::{RefreshAt, Timing};

/// How long a drawing counts in its output's lead after it ended.
pub const DRAWING_WINDOW: Duration = Duration::from_millis(500);

/// The least a drawing counts in its output's lead, KWin's: power states of a CPU or a GPU may
/// slow the next drawing ([ADR-0031](../../../docs/adr/0031-frames-drawn-ahead-of-their-boundary.md)).
pub const DRAWING_FLOOR: Duration = Duration::from_millis(2);

/// What the lead keeps beyond the longest recent drawing, KWin's.
pub const LEAD_MARGIN: Duration = Duration::from_millis(1);

/// What the next frame is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ask {
    /// The time.
    pub now: Duration,
    /// The latest refresh a frame was shown at or aimed at.
    pub last: RefreshAt,
    /// Whether nothing new is to be drawn: under VRR, it then waits for a shortest refresh.
    pub paced: bool,
    /// Whether it is drawn as late as it can be though the output is idle, so that what comes
    /// meanwhile is drawn with it.
    pub late: bool,
    /// The time its motion is sampled no sooner than: while a motion runs, just after the time the last
    /// frame sampled, so that it never steps back; zero at rest, where a client's frame keeps the soonest
    /// refresh it can reach.
    pub samples_after: Duration,
}

/// When a frame is drawn, and for which refresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Aim {
    /// When its drawing begins.
    pub at: Duration,
    /// Whether that is at once, the output being idle.
    pub at_once: bool,
    /// The refresh it is drawn for.
    pub refresh: RefreshAt,
    /// When it shows if its drawing takes as long as expected: the time its motion is sampled at.
    pub sample_at: Duration,
}

/// An output's recent drawings, from which its lead is predicted.
#[derive(Debug, Default)]
pub struct Drawings {
    /// When each drawing ended and how long it took from its deadline, oldest first, none
    /// ended [`DRAWING_WINDOW`] or longer ago. One that a later drawing took as long as, or longer, is
    /// left out, as it can never be the longest again: so the first is the longest, read at each frame
    /// without a scan of the window.
    recent: VecDeque<(Duration, Duration)>,
    /// How long the last drawing took, however long ago it ended.
    last: Option<Duration>,
}

impl Drawings {
    /// Records a drawing that ended at `ended` and took `took` from its deadline.
    pub fn record(&mut self, ended: Duration, took: Duration) {
        self.forget_old(ended);
        while self
            .recent
            .back()
            .is_some_and(|&(_, earlier)| earlier <= took)
        {
            self.recent.pop_back();
        }
        self.recent.push_back((ended, took));
        self.last = Some(took);
    }

    /// The lead at `now` of an output of refresh period `period`: the longest drawing of the
    /// last [`DRAWING_WINDOW`], at least [`DRAWING_FLOOR`], plus [`LEAD_MARGIN`], at most
    /// `period`.
    pub fn lead(&mut self, now: Duration, period: Duration) -> Duration {
        self.longest(now)
            .max(DRAWING_FLOOR)
            .saturating_add(LEAD_MARGIN)
            .min(period)
    }

    /// The longest drawing of the last [`DRAWING_WINDOW`] at `now`, as it took; zero when there
    /// was none.
    pub fn longest(&mut self, now: Duration) -> Duration {
        self.forget_old(now);
        self.recent
            .front()
            .map_or(Duration::ZERO, |&(_, took)| took)
    }

    /// How long a drawing starting at `now` is expected to take, on an output of refresh period
    /// `period`: the longest of the last [`DRAWING_WINDOW`], or after rest the last one, however
    /// old; zero before any drawing; at most `period`, as the lead is, so that one slow drawing
    /// never has a frame drawn at once sample several refreshes ahead.
    pub fn expected(&mut self, now: Duration, period: Duration) -> Duration {
        let longest = self.longest(now);
        let expected = if self.recent.is_empty() {
            self.last.unwrap_or(Duration::ZERO)
        } else {
            longest
        };
        expected.min(period)
    }

    /// When to draw the next frame of an output that shows its frames as `timing` says, and the refresh
    /// to draw it for.
    ///
    /// At once when the output is idle: at a fixed rate, the refresh after its last has passed; under
    /// VRR, the panel may start one now. The frame then shows at the first refresh after its drawing,
    /// expected to take as long as the recent ones: its motion is sampled there. Not the lead, whose
    /// floor and margin keep a deadline safe rather than predict: a frame shown before the refresh it
    /// sampled leaves that refresh nothing new to show.
    ///
    /// Otherwise, or when it is asked late, its lead before the refresh it can reach.
    pub fn aim(&mut self, timing: &Timing, ask: Ask) -> Aim {
        let Ask {
            now,
            last,
            paced,
            late,
            samples_after,
        } = ask;
        let period = timing.period();
        if !late && timing.is_idle(now, last, paced) {
            let ready = now
                .saturating_add(self.expected(now, period))
                .max(samples_after);
            Aim {
                at: now,
                at_once: true,
                refresh: timing.reachable(now, last, paced),
                sample_at: timing.reachable(ready, last, paced).at,
            }
        } else {
            let lead = self.lead(now, period);
            let ready = now.saturating_add(lead).max(samples_after);
            let refresh = timing.reachable(ready, last, paced);
            Aim {
                at: refresh.at.saturating_sub(lead),
                at_once: false,
                refresh,
                sample_at: refresh.at,
            }
        }
    }

    fn forget_old(&mut self, now: Duration) {
        while self
            .recent
            .front()
            .is_some_and(|&(ended, _)| ended.saturating_add(DRAWING_WINDOW) <= now)
        {
            self.recent.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);
    const PERIOD_240_HZ: Duration = Duration::from_nanos(4_166_666);

    #[test]
    fn with_no_drawing_the_lead_is_the_floor_and_the_margin() {
        let mut drawings = Drawings::default();
        assert_eq!(drawings.lead(Duration::ZERO, PERIOD_240_HZ), 3 * MS);
        assert_eq!(drawings.longest(Duration::ZERO), Duration::ZERO);
    }

    #[test]
    fn the_longest_recent_drawing_has_neither_floor_nor_margin() {
        let mut drawings = Drawings::default();
        let t = Duration::from_secs(100);
        drawings.record(t, MS / 2);
        drawings.record(t + 4 * MS, MS / 4);
        assert_eq!(drawings.longest(t + 5 * MS), MS / 2);
        assert_eq!(drawings.longest(t + DRAWING_WINDOW), MS / 4);
        assert_eq!(
            drawings.longest(t + 4 * MS + DRAWING_WINDOW),
            Duration::ZERO
        );
    }

    /// The longest is that of a scan of every drawing of the window, whatever their order.
    #[test]
    fn the_longest_is_that_of_the_whole_window() {
        let mut drawings = Drawings::default();
        let mut all: Vec<(Duration, Duration)> = Vec::new();
        let mut random = 1_u32;
        let mut now = Duration::from_secs(100);
        for _ in 0..5_000 {
            // Numerical Recipes' generator: its high bits are random enough.
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            now += MS * (random >> 26);
            let took = MS / 4 * (random >> 16 & 0x1f);
            drawings.record(now, took);
            all.push((now, took));
            let seen = now + MS * (random >> 8 & 0x3f);
            let window = all.iter().filter(|(at, _)| *at + DRAWING_WINDOW > seen);
            let longest = window.map(|&(_, took)| took).max();
            assert_eq!(drawings.longest(seen), longest.unwrap_or(Duration::ZERO));
            now = seen;
        }
    }

    #[test]
    fn after_rest_a_drawing_is_expected_to_take_as_long_as_the_last() {
        let mut drawings = Drawings::default();
        assert_eq!(
            drawings.expected(Duration::ZERO, PERIOD_240_HZ),
            Duration::ZERO
        );
        let t = Duration::from_secs(100);
        drawings.record(t, 3 * MS);
        drawings.record(t + 4 * MS, MS);
        assert_eq!(drawings.expected(t + 5 * MS, PERIOD_240_HZ), 3 * MS);
        assert_eq!(
            drawings.expected(t + 60 * DRAWING_WINDOW, PERIOD_240_HZ),
            MS
        );
    }

    #[test]
    fn a_drawing_is_expected_to_take_at_most_one_period() {
        let mut drawings = Drawings::default();
        let t = Duration::from_secs(100);
        drawings.record(t, 20 * MS);
        assert_eq!(drawings.expected(t + MS, PERIOD_240_HZ), PERIOD_240_HZ);
        assert_eq!(
            drawings.expected(t + 60 * DRAWING_WINDOW, PERIOD_240_HZ),
            PERIOD_240_HZ
        );
    }

    #[test]
    fn the_lead_is_the_longest_recent_drawing_and_the_margin() {
        let mut drawings = Drawings::default();
        let t = Duration::from_secs(100);
        drawings.record(t, 2_500 * Duration::from_micros(1));
        drawings.record(t + 4 * MS, MS);
        assert_eq!(
            drawings.lead(t + 5 * MS, PERIOD_240_HZ),
            3_500 * Duration::from_micros(1)
        );
    }

    #[test]
    fn the_lead_is_at_most_one_period() {
        let mut drawings = Drawings::default();
        let t = Duration::from_secs(100);
        drawings.record(t, 50 * MS);
        assert_eq!(drawings.lead(t, PERIOD_240_HZ), PERIOD_240_HZ);
    }

    #[test]
    fn a_drawing_stops_counting_half_a_second_after_it_ended() {
        let mut drawings = Drawings::default();
        let t = Duration::from_secs(100);
        drawings.record(t, 3 * MS);
        let just_before = t + DRAWING_WINDOW - Duration::from_nanos(1);
        assert_eq!(drawings.lead(just_before, PERIOD_240_HZ), 4 * MS);
        assert_eq!(drawings.lead(t + DRAWING_WINDOW, PERIOD_240_HZ), 3 * MS);
        assert!(drawings.recent.is_empty());
    }

    fn timing_at_240_hz() -> Timing {
        let mode = crate::Mode::new(1920, 1080, 240.0).expect("a valid mode");
        Timing::new(&mode, Duration::ZERO, 0)
    }

    fn ask(now: Duration, last: RefreshAt) -> Ask {
        Ask {
            now,
            last,
            paced: false,
            late: false,
            samples_after: Duration::ZERO,
        }
    }

    /// Idle since refresh 1: drawn at once, aimed at the first refresh, its motion sampled where a drawing
    /// as long as the last one ends.
    #[test]
    fn an_idle_output_is_drawn_at_once() {
        let timing = timing_at_240_hz();
        let mut drawings = Drawings::default();
        let first = timing.reachable(
            Duration::ZERO,
            RefreshAt {
                seq: 0,
                at: Duration::ZERO,
            },
            false,
        );
        drawings.record(first.at, 3 * MS);
        let now = 3 * first.at - MS;
        let aim = drawings.aim(&timing, ask(now, first));
        assert_eq!((aim.at, aim.at_once, aim.refresh.seq), (now, true, 3));
        assert_eq!(
            aim.sample_at,
            timing.reachable(now + 3 * MS, first, false).at
        );
    }

    /// Just after refresh 1 was promised a frame: the next is drawn a lead before refresh 2, or before the
    /// refresh after the time its motion was last sampled at.
    #[test]
    fn a_busy_output_is_drawn_a_lead_before_its_next_refresh() {
        let timing = timing_at_240_hz();
        let mut drawings = Drawings::default();
        let first = timing.reachable(
            Duration::ZERO,
            RefreshAt {
                seq: 0,
                at: Duration::ZERO,
            },
            false,
        );
        let second = timing.reachable(Duration::ZERO, first, false);
        let mut asked = ask(first.at, first);
        let aim = drawings.aim(&timing, asked);
        assert_eq!((aim.at, aim.at_once), (second.at - 3 * MS, false));
        assert_eq!((aim.refresh, aim.sample_at), (second, second.at));
        asked.samples_after = second.at + Duration::from_nanos(1);
        let aim = drawings.aim(&timing, asked);
        assert_eq!(aim.refresh.seq, 3);
    }

    #[test]
    fn an_idle_output_asked_late_draws_its_lead_before_the_refresh_it_would_have_reached() {
        let timing = timing_at_240_hz();
        let mut drawings = Drawings::default();
        let last = RefreshAt {
            at: Duration::ZERO,
            seq: 0,
        };
        let now = 10 * PERIOD_240_HZ + MS;
        let at_once = drawings.aim(&timing, ask(now, last));
        let late = drawings.aim(
            &timing,
            Ask {
                late: true,
                ..ask(now, last)
            },
        );
        assert_eq!((at_once.at, at_once.at_once), (now, true));
        assert!(!late.at_once);
        assert_eq!(late.refresh, at_once.refresh);
        assert_eq!(late.at, late.refresh.at - 3 * MS);
    }
}
