//! One monitor, as the core sees it: [`MonitorScreen`].
//!
//! Its refreshes are foreseen from its rate, and from when the last flip that the kernel told was: a flip is asked for when
//! the core wants to know, and else once every [`LEARNT_FOR`], as a real rate drifts from the one that is written.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use rustix::io::Errno;
use yuna_output::{
    Identity, Mode, News, NotShown, RefreshAt, Refused, Screen, Show, Timing, later,
};
use yuna_types::{FrameId, OutputId};

use super::{Held, Light, refused};
use crate::kernel::Kernel;

/// How long the time of a flip is relied on. A rate is known to the thousandth of a hertz: at 60 Hz, a second may be wrong
/// by some 10 µs.
const LEARNT_FOR: Duration = Duration::from_secs(1);
/// How long a flip may take to come before its frame has failed: a sound one takes a refresh or two.
const SHOWS_WITHIN: Duration = Duration::from_secs(1);

pub(super) struct MonitorScreen<K: Kernel> {
    id: OutputId,
    identity: Identity,
    mode: Mode,
    timing: Timing,
    /// The latest refresh promised or told.
    latest: RefreshAt,
    /// The frames given whose flip was asked for and has not come, oldest first.
    given: VecDeque<Given>,
    /// What the core is to be told, and from when on.
    heard: VecDeque<(Duration, News)>,
    /// Since when the kernel says that it is busy: the first frame that it did not take, or the one whose flip did not come.
    busy_since: Option<Duration>,
    /// When the last flip told was; none since its clock began anew.
    learnt: Option<Duration>,
    /// Whether the core was told that it is gone.
    lost: bool,
    card: Rc<RefCell<Held<K>>>,
}

/// A frame given to the kernel.
#[derive(Debug, Clone, Copy)]
struct Given {
    token: u64,
    frame: FrameId,
    promised: RefreshAt,
    at: Duration,
    /// Whether the core asked.
    tell: bool,
    /// Whether the screen's clock began anew since.
    of_before: bool,
}

impl<K: Kernel> std::fmt::Debug for MonitorScreen<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MonitorScreen")
            .field("id", &self.id)
            .field("mode", &self.mode)
            .field("given", &self.given)
            .finish_non_exhaustive()
    }
}

impl<K: Kernel> MonitorScreen<K> {
    pub(super) fn new(
        id: OutputId,
        identity: Identity,
        mode: Mode,
        now: Duration,
        card: Rc<RefCell<Held<K>>>,
    ) -> MonitorScreen<K> {
        MonitorScreen {
            id,
            identity,
            mode,
            timing: Timing::new(&mode, now, 0),
            latest: RefreshAt { seq: 0, at: now },
            given: VecDeque::new(),
            heard: VecDeque::new(),
            busy_since: None,
            learnt: None,
            lost: false,
            card,
        }
    }

    /// Hears of the flips that came, at `now`, and gives up those that did not in time.
    fn hear(&mut self, card: &mut Held<K>, now: Duration) {
        card.hear(Some(self.id));
        let Some(driven) = card.driven.get_mut(&self.id) else {
            return;
        };
        if std::mem::take(&mut driven.restarted) {
            self.learnt = None;
            for given in &mut self.given {
                given.of_before = true;
            }
        }
        for flip in std::mem::take(&mut driven.flips) {
            let place = self.given.iter().position(|it| it.token == flip.token);
            // One given up already, else.
            let Some(given) = place.and_then(|place| self.given.remove(place)) else {
                continue;
            };
            let at = if given.of_before {
                let seq = given.promised.seq;
                RefreshAt { seq, at: flip.at }
            } else {
                self.learnt = Some(flip.at);
                self.timing.learn(flip.at, given.promised.seq)
            };
            self.latest = later(self.latest, at);
            if given.tell {
                let frame = given.frame;
                self.heard.push_back((flip.at, News::Shown { frame, at }));
            }
        }
        while self
            .given
            .front()
            .is_some_and(|given| now >= given.at.saturating_add(SHOWS_WITHIN))
        {
            self.give_up(now);
        }
    }

    /// The oldest frame given did not show.
    fn give_up(&mut self, now: Duration) {
        let Some(given) = self.given.pop_front() else {
            return;
        };
        self.busy_since.get_or_insert(given.at);
        if given.tell {
            let frame = given.frame;
            self.heard.push_back((now, News::Failed { frame }));
        }
    }

    fn give(&mut self, card: &mut Held<K>, frame: Show) -> Result<RefreshAt, NotShown> {
        let refuse = |why: &str| Err(NotShown::Refused(Refused(why.to_owned())));
        let Some(driven) = card.driven.get(&self.id).filter(|it| !it.unplugged) else {
            return refuse("its monitor is unplugged");
        };
        if card.away {
            return Err(NotShown::Away);
        }
        if driven.light != Light::Lit {
            if let Err(why) = card.relight(self.id, &self.identity.name) {
                return Err(match card.away {
                    true => NotShown::Away,
                    false => NotShown::Refused(why),
                });
            }
            self.busy_since = None;
            // That may have taken a second and more: the frame is given again at a time that is right.
            return Err(NotShown::Busy);
        }
        // The kernel shows it at the next refresh, which is after now.
        let after_now = frame.now.saturating_add(Duration::from_nanos(1));
        let last = later(frame.last, self.latest);
        let promised = self.timing.reachable(after_now, last, false);
        if promised.seq < frame.aimed.seq {
            return Err(NotShown::Busy);
        }
        let known = |at: Duration| frame.now < at.saturating_add(LEARNT_FOR);
        let ask = frame.tell || !self.learnt.is_some_and(known);
        let token = card.flip(self.id, ask).map_err(|why| {
            // Busy for that long, the kernel waits for a flip that does not come: it gives that up for a commit that is
            // waited for alone. Any other refusal: perhaps its state is not what Yuna thinks. The next frame sets it all.
            let since = *self.busy_since.get_or_insert(frame.now);
            let is_stuck = frame.now >= since.saturating_add(SHOWS_WITHIN);
            if (why != Errno::BUSY || is_stuck)
                && let Some(driven) = card.driven.get_mut(&self.id)
            {
                driven.light = Light::Doubtful;
            }
            match why {
                Errno::BUSY => NotShown::Busy,
                Errno::ACCESS => NotShown::Away,
                why => NotShown::Refused(refused("the kernel refuses the frame")(why)),
            }
        })?;
        self.busy_since = None;
        self.latest = promised;
        if let Some(token) = token {
            self.given.push_back(Given {
                token,
                frame: frame.frame,
                promised,
                at: frame.now,
                tell: frame.tell,
                of_before: false,
            });
        }
        Ok(promised)
    }
}

impl<K: Kernel> Screen for MonitorScreen<K> {
    fn identity(&self) -> &Identity {
        &self.identity
    }

    fn timing(&self) -> &Timing {
        &self.timing
    }

    fn is_dark(&self) -> bool {
        let card = self.card.borrow();
        let driven = card.driven.get(&self.id);
        !card.away && driven.is_some_and(|driven| driven.light == Light::Dark)
    }

    fn test(&self, mode: Mode) -> Result<(), Refused> {
        let mut card = self.card.borrow_mut();
        card.test(self.id, &self.identity.name, mode)
    }

    fn set_mode(&mut self, mode: Mode, now: Duration, last: RefreshAt) {
        let card = Rc::clone(&self.card);
        let mut card = card.borrow_mut();
        // What it showed until now was at the old rate.
        self.hear(&mut card, now);
        if let Err(why) = card.set_mode(self.id, &self.identity.name, mode) {
            tracing::error!(output = self.id.0, %why, "a monitor's mode is not changed");
        }
        let last = later(last, self.latest);
        self.timing.follow(&self.mode, &mode, now, last);
        self.mode = mode;
        self.busy_since = None;
        if !self.heard.is_empty() {
            card.wake();
        }
    }

    fn show(&mut self, frame: Show) -> Result<RefreshAt, NotShown> {
        let card = Rc::clone(&self.card);
        let mut card = card.borrow_mut();
        self.hear(&mut card, frame.now);
        let shown = self.give(&mut card, frame);
        if !self.heard.is_empty() {
            // Heard of while it was given a frame: the core does not expect it.
            card.wake();
        }
        shown
    }

    fn next_news(&self) -> Option<Duration> {
        let card = self.card.borrow();
        let heard = self.heard.front().map(|(at, _)| *at);
        let asked = self.given.iter().find(|given| given.tell).map(|given| {
            let gives_up = given.at.saturating_add(SHOWS_WITHIN);
            card.kernel
                .next_event()
                .map_or(gives_up, |at| at.min(gives_up))
        });
        heard.into_iter().chain(asked).min()
    }

    fn news(&mut self, now: Duration) -> Option<News> {
        let card = Rc::clone(&self.card);
        let mut card = card.borrow_mut();
        if self.lost {
            return None;
        }
        self.hear(&mut card, now);
        let driven = card.driven.get_mut(&self.id)?;
        if driven.unplugged {
            self.lost = true;
            self.given.clear();
            self.heard.clear();
            return Some(News::Lost);
        }
        if self.heard.front().is_some_and(|(at, _)| *at <= now) {
            return self.heard.pop_front().map(|(_, news)| news);
        }
        std::mem::take(&mut driven.back).then_some(News::Back)
    }
}

impl<K: Kernel> Drop for MonitorScreen<K> {
    fn drop(&mut self) {
        self.card.borrow_mut().close(self.id);
    }
}
