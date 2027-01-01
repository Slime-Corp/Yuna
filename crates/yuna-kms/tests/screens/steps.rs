//! What a display owes the core, step by step, on every monitor at once: on a played kernel by `screens.rs`, whose time a
//! test moves; on a real one by the example `screens`, in the test machine and by the owner.

use std::collections::BTreeMap;
use std::error::Error;
use std::time::Duration;

use yuna_kms::{Commit, ConnectorId, Display, Kernel, Object, PropertyId, Request};
use yuna_output::{Backend, Mode, News, NotShown, RefreshAt, Screen, Show, Wanted, later};
use yuna_types::{FrameId, OutputId};

pub type Done<T = ()> = Result<T, Box<dyn Error>>;

const SECOND: Duration = Duration::from_secs(1);
/// How long a monitor may take to show a frame: one that has just been lit, or that changes mode, takes the longest.
const SOON: Duration = Duration::from_secs(5);

/// A display under test.
pub struct Steps<'a, K: Kernel + 'static> {
    pub display: Display<K>,
    /// The time, the kernel's own clock.
    pub now: &'a dyn Fn() -> Duration,
    /// Lets time go by until then, or until the display has something to tell, and says whether it has.
    pub wait: &'a dyn Fn(&Display<K>, Duration) -> bool,
    /// Tells whoever looks on.
    pub say: &'a dyn Fn(String),
    screens: BTreeMap<OutputId, On>,
    /// Whether the display has had something to tell.
    has_told: bool,
    /// What went wrong first without stopping the rest: a monitor refused beside others that are lit.
    fault: Option<String>,
}

/// A monitor that is lit, as the core holds it.
struct On {
    screen: Box<dyn Screen>,
    mode: Mode,
    last: RefreshAt,
    /// The frame given, the refresh that it was promised, and when it was first given.
    given: Option<(FrameId, Option<RefreshAt>, Duration)>,
    /// When it may take the frame that it was busy for.
    again: Option<Duration>,
    frames: u64,
    seen: Seen,
}

/// What a monitor did.
#[derive(Debug, Default, Clone, Copy)]
struct Seen {
    shown: u32,
    /// Shown at a later refresh than the one promised.
    late: u32,
    /// How far from the time promised a frame showed, at the refresh promised.
    furthest: Duration,
}

impl<'a, K: Kernel + 'static> Steps<'a, K> {
    pub fn new(
        display: Display<K>,
        now: &'a dyn Fn() -> Duration,
        wait: &'a dyn Fn(&Display<K>, Duration) -> bool,
        say: &'a dyn Fn(String),
    ) -> Steps<'a, K> {
        Steps {
            display,
            now,
            wait,
            say,
            screens: BTreeMap::new(),
            has_told: false,
            fault: None,
        }
    }

    /// The monitors lit, once every step is done: an error if one was refused meanwhile.
    pub fn end(self) -> Done<Vec<String>> {
        let lit = self.lit();
        self.fault.map_or(Ok(lit), |why| Err(why.into()))
    }

    /// Lights every monitor that the card drives at once, each at the highest rate of the size that it prefers: one at least.
    pub fn light_all(&mut self) -> Done {
        self.light_those_there()?;
        if self.screens.is_empty() {
            return Err("no monitor of this card can be lit".into());
        }
        Ok(())
    }

    fn light_those_there(&mut self) -> Done {
        let monitors = self.display.monitors();
        let lit: Vec<String> = self.screens.values().map(On::name).collect();
        let mut wanted = Vec::new();
        for monitor in &monitors {
            let preferred = monitor.modes.first().ok_or("a monitor without a mode")?;
            let same_size = monitor.modes.iter().filter(|mode| {
                (mode.width(), mode.height()) == (preferred.width(), preferred.height())
            });
            let mode = same_size.max_by(|a, b| a.rate().total_cmp(&b.rate()));
            let who = &monitor.identity;
            if !lit.contains(&who.name) {
                wanted.push(Wanted {
                    monitor: who.name.clone(),
                    mode: *mode.unwrap_or(preferred),
                });
            }
        }
        let asked = wanted.len();
        let fitting = self.display.fitting(wanted, &[]);
        if fitting.len() < asked {
            let short = format!("{} of {asked} monitors fit", fitting.len());
            (self.say)(short.clone());
            self.fault.get_or_insert(short);
        }
        for fits in fitting {
            let id = (1..)
                .map(OutputId)
                .find(|id| !self.screens.contains_key(id));
            let (id, now) = (id.ok_or("no number is left")?, (self.now)());
            let screen = self.display.open_on(id, &fits, now)?;
            (self.say)(format!("lit {} at {}", fits.monitor, told(&fits.mode)));
            let on = On {
                screen,
                mode: fits.mode,
                last: RefreshAt { seq: 0, at: now },
                given: None,
                again: None,
                frames: 0,
                seen: Seen::default(),
            };
            if on.screen.next_news().is_some() || on.screen.is_dark() {
                return Err(format!("{} is not lit and at rest", on.name()).into());
            }
            self.screens.insert(id, on);
        }
        Ok(())
    }

    /// The monitors lit.
    pub fn lit(&self) -> Vec<String> {
        self.screens.values().map(On::name).collect()
    }

    /// Has every monitor show frames one after the other, as fast as it can, for so long. Each is told once, in order, at
    /// the refresh promised or a later one.
    pub fn show_frames(&mut self, length: Duration) -> Done {
        for on in self.screens.values_mut() {
            on.seen = Seen::default();
        }
        self.has_told = false;
        let until = (self.now)() + length;
        self.turn(until)?;
        if !self.has_told {
            return Err("the display's file never told of a frame shown".into());
        }
        for on in self.screens.values() {
            let Seen {
                shown,
                late,
                furthest,
            } = on.seen;
            let micros = furthest.as_micros();
            (self.say)(format!(
                "{} at {}: {shown} frames, {late} late, {micros} us from the time promised at most",
                on.name(),
                told(&on.mode),
            ));
            // One refresh in two is a monitor's that is always late by one; fewer, one that stands still at times.
            let least = (length.as_secs_f64() * on.mode.rate() / 3.0) as u32;
            if shown < least {
                return Err(format!("{}: fewer than {least} frames", on.name()).into());
            }
            if furthest > on.screen.timing().period() / 2 {
                return Err(format!("{}: refreshes are not where it says", on.name()).into());
            }
        }
        Ok(())
    }

    /// Goes on, every monitor fed until `until`, then until the last frame given is told.
    fn turn(&mut self, until: Duration) -> Done {
        loop {
            let now = (self.now)();
            let is_over = now >= until;
            let mut next = until;
            for on in self.screens.values_mut() {
                on.hear(now)?;
                on.feed(now, !is_over)?;
                let times = [on.again, on.screen.next_news()];
                let soonest = times.into_iter().flatten().min();
                next = match soonest {
                    Some(at) if is_over => at.max(next),
                    Some(at) => at.min(next),
                    None => next,
                };
            }
            if is_over && self.screens.values().all(|on| on.given.is_none()) {
                return Ok(());
            }
            // Something is under way always: a display whose file says nothing is asked all the same.
            self.has_told |= (self.wait)(&self.display, next.clamp(now, now + SECOND));
            self.display.changed();
        }
    }

    /// At rest, nothing comes from any monitor, for so long.
    pub fn rest(&mut self, length: Duration) -> Done {
        let until = (self.now)() + length;
        let lit = self.screens.values();
        if lit.into_iter().any(|on| on.screen.next_news().is_some()) {
            return Err("a monitor at rest has something to tell".into());
        }
        if (self.wait)(&self.display, until) {
            return Err("the display wakes at rest".into());
        }
        (self.say)(format!("at rest for {} s", length.as_secs()));
        Ok(())
    }

    /// Has each monitor go through some of its other modes, and back, while the others show frames.
    pub fn change_modes(&mut self, most: usize) -> Done {
        let monitors = self.display.monitors();
        for id in self.screens.keys().copied().collect::<Vec<_>>() {
            let (name, own) = (self.screens[&id].name(), self.screens[&id].mode);
            let monitor = monitors.iter().find(|it| it.identity.name == name);
            let modes = monitor.ok_or("a monitor lit is not there")?.modes.iter();
            let others = modes.filter(|mode| **mode != own).take(most);
            for mode in others.copied().chain([own]) {
                if let Err(why) = self.screens[&id].screen.test(mode) {
                    (self.say)(format!("{name} is not driven at {}: {why}", told(&mode)));
                    continue;
                }
                self.set_mode(id, mode)?;
                self.turn((self.now)() + SECOND / 4)?;
                (self.say)(format!("{name} showed at {}", told(&mode)));
            }
        }
        Ok(())
    }

    fn set_mode(&mut self, id: OutputId, mode: Mode) -> Done {
        let now = (self.now)();
        let on = self.screens.get_mut(&id).ok_or("no such output")?;
        on.screen.set_mode(mode, now, on.last);
        on.mode = mode;
        if on.screen.is_dark() {
            return Err(format!("{} is refused at {}", on.name(), told(&mode)).into());
        }
        Ok(())
    }

    /// Turns each monitor off in turn, then lights it again.
    pub fn close_and_open(&mut self) -> Done {
        for id in self.screens.keys().copied().collect::<Vec<_>>() {
            let on = self.screens.remove(&id).ok_or("no such output")?;
            let name = on.name();
            (self.say)(format!("turned off {name}"));
            drop(on);
            self.turn((self.now)() + SECOND / 4)?;
            self.light_again(&name)?;
            self.turn((self.now)() + SECOND / 4)?;
        }
        Ok(())
    }

    /// Lights monitor `name`, which may say for a while that it is unplugged, as some do once they are turned off.
    fn light_again(&mut self, name: &str) -> Done {
        let until = (self.now)() + SOON;
        loop {
            self.light_those_there()?;
            if self.lit().iter().any(|lit| lit == name) {
                return Ok(());
            }
            let now = (self.now)();
            if now >= until {
                return Err(format!("{name} does not come back").into());
            }
            (self.wait)(&self.display, now + SECOND / 4);
            self.display.changed();
        }
    }

    /// `change` has the last monitor leave, and nothing was heard of it as the first one changes mode. Then `again` brings
    /// it back.
    pub fn unplug(&mut self, change: &dyn Fn() -> Done, again: &dyn Fn() -> Done) -> Done {
        let first = *self.screens.keys().next().ok_or("no monitor")?;
        let last = *self.screens.keys().last().ok_or("no monitor")?;
        if first == last {
            return Err("one monitor alone is lit".into());
        }
        let own = self.screens[&first].mode;
        let monitors = self.display.monitors();
        let name = self.screens[&first].name();
        let monitor = monitors.iter().find(|it| it.identity.name == name);
        let modes = monitor.ok_or("a monitor lit is not there")?.modes.iter();
        let other = modes.copied().find(|mode| *mode != own);
        change()?;
        self.set_mode(first, other.ok_or("it has one mode alone")?)?;
        self.wait_for_change()?;
        let gone = self.screens.get_mut(&last).ok_or("no such output")?;
        let news = gone.screen.news((self.now)());
        if news != Some(News::Lost) {
            return Err(format!("{} is unplugged, and says {news:?}", gone.name()).into());
        }
        (self.say)(format!("{} is gone", gone.name()));
        self.screens.remove(&last);
        self.turn((self.now)() + SECOND / 4)?;
        self.set_mode(first, own)?;
        again()?;
        self.wait_for_change()?;
        self.light_all()?;
        if self.screens.len() < 2 {
            return Err("the monitor that came back is not lit".into());
        }
        self.turn((self.now)() + SECOND / 4)
    }

    /// Waits for the display to say that its monitors changed.
    fn wait_for_change(&mut self) -> Done {
        let until = (self.now)() + SOON;
        loop {
            if self.display.changed().is_some() {
                return Ok(());
            }
            if (self.now)() >= until {
                return Err("nothing tells that a monitor came or left".into());
            }
            (self.wait)(&self.display, until);
        }
    }
}

impl On {
    fn name(&self) -> String {
        self.screen.identity().name.clone()
    }

    fn hear(&mut self, now: Duration) -> Done {
        while let Some(news) = self.screen.news(now) {
            let News::Shown { frame, at } = news else {
                return Err(format!("{}: {news:?}", self.name()).into());
            };
            let Some((_, Some(promised), _)) = self.given.take_if(|(given, ..)| *given == frame)
            else {
                return Err(format!("{}: {frame:?} is told, not asked", self.name()).into());
            };
            if at.seq < promised.seq {
                return Err(format!("{}: {at:?}, {promised:?} promised", self.name()).into());
            }
            self.last = later(self.last, at);
            self.seen.shown += 1;
            // Where the refreshes of a monitor just lit are, its first frame says.
            if at.seq > promised.seq {
                self.seen.late += 1;
            } else if self.seen.shown > 1 {
                self.seen.furthest = self.seen.furthest.max(at.at.abs_diff(promised.at));
            }
        }
        if let Some((frame, _, since)) = &self.given
            && now > *since + SOON
        {
            return Err(format!("{}: {frame:?} never showed", self.name()).into());
        }
        Ok(())
    }

    /// Gives it a frame if it has none, one more if `more`; again when it was busy.
    fn feed(&mut self, now: Duration, more: bool) -> Done {
        let (frame, since) = match self.given {
            Some((_, Some(_), _)) => return Ok(()),
            Some((frame, None, since)) if self.again.is_none_or(|at| at <= now) => (frame, since),
            Some(_) => return Ok(()),
            None if more => {
                self.frames += 1;
                (FrameId(self.frames), now)
            }
            None => return Ok(()),
        };
        let given = self.screen.show(Show {
            frame,
            now,
            ready: now,
            aimed: self.screen.timing().reachable(now, self.last, false),
            last: self.last,
            tell: true,
        });
        let promised = match given {
            Ok(promised) if promised.seq <= self.last.seq => {
                return Err(format!("{}: refreshes count back", self.name()).into());
            }
            Ok(promised) => {
                self.last = promised;
                Some(promised)
            }
            Err(NotShown::Busy) => None,
            Err(why) => return Err(format!("{}: {why:?}", self.name()).into()),
        };
        self.again = promised.is_none().then(|| now + self.mode.period() / 4);
        self.given = Some((frame, promised, since));
        Ok(())
    }
}

/// What each connector is set to, but for what goes with the pictures that it shows.
pub struct Settings(Vec<(ConnectorId, PropertyId, u64)>);

impl Settings {
    pub fn of(kernel: &impl Kernel) -> Done<Settings> {
        let mut all = Vec::new();
        for id in kernel.resources()?.connectors {
            for (property, value) in kernel.properties(Object::Connector(id))? {
                let about = kernel.property(property)?;
                // A blob may be gone since; the others say whether it is lit, or what its link does.
                let is_plain = !about.values.is_empty() || !about.names.is_empty();
                let is_other = matches!(
                    about.name.as_str(),
                    "CRTC_ID"
                        | "DPMS"
                        | "link-status"
                        | "Content Protection"
                        | "HDR_OUTPUT_METADATA"
                );
                if is_plain && !about.is_immutable() && !is_other {
                    all.push((id, property, value));
                }
            }
        }
        Ok(Settings(all))
    }

    /// Sets each again that is another now, once no monitor is driven, and tells it. One that is refused stops no other, and
    /// is an error at the end.
    pub fn put_back(self, kernel: &impl Kernel, say: &dyn Fn(String)) -> Done {
        let now = Settings::of(kernel)?;
        let mut all_are = true;
        for (id, property, value) in self.0 {
            let is_other = |(object, same, now): &(ConnectorId, PropertyId, u64)| {
                (*object, *same) == (id, property) && *now != value
            };
            let Some((.., now)) = now.0.iter().find(|it| is_other(it)) else {
                continue;
            };
            let mut request = Request::new();
            request.set(Object::Connector(id), property, value);
            let done = kernel.commit(&request, Commit::Settle);
            let name = kernel.property(property)?.name;
            // A hub's connector may be gone since.
            let whose = kernel.connector(id, false);
            let whose = whose.map_or_else(|_| format!("connector {}", id.0), |it| it.name);
            let what = format!("{whose}: {name}, {value} before and {now} since");
            match done {
                Ok(()) => say(format!("{what}, is put back")),
                Err(why) => {
                    say(format!("{what}, is not put back: {why}"));
                    all_are = false;
                }
            }
        }
        if !all_are {
            return Err("a setting is not put back".into());
        }
        Ok(())
    }
}

/// `1920x1080@59.94`.
fn told(mode: &Mode) -> String {
    format!("{}x{}@{:.2}", mode.width(), mode.height(), mode.rate())
}
