//! A real screen, played: what the core meets on a display, on command and without one.
//!
//! As VKMS, the kernel's display without a monitor, a screen holds one frame until its refresh, and is busy
//! for another meanwhile. The rest a [`Player`] asks: a frame refused, shown late or never, a plane taken by
//! something else, a display taken by another program, a mode the monitor does not have, a connector unplugged.

use std::cell::{Ref, RefCell, RefMut};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::rc::Rc;
use std::time::Duration;

use yuna_output::{
    Backend, Identity, Mode, News, NotShown, RefreshAt, Refused, Screen, Show, Timing, later,
};
use yuna_types::{FrameId, OutputId};

/// How long a frame that never shows is waited for before it is told as failed.
pub const GIVES_UP_AFTER: Duration = Duration::from_secs(1);
/// How many frames shown a [`Player`] remembers of each screen.
const REMEMBERED: usize = 64;

/// The backend of the screens a [`Player`] commands.
#[derive(Debug)]
pub struct PlayedScreens {
    board: Rc<Board>,
}

/// What a test has become of the screens. Its clones command the same ones.
#[derive(Debug, Clone)]
pub struct Player {
    board: Rc<Board>,
}

#[derive(Default)]
struct Board {
    /// What each output's screen is told to do, kept once it is closed.
    parts: RefCell<BTreeMap<OutputId, Part>>,
    /// Whether the monitors refuse any other mode.
    refuses_modes: RefCell<bool>,
    wake: RefCell<Option<Box<dyn Fn() + Send>>>,
}

impl fmt::Debug for Board {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Board")
            .field("parts", &self.parts)
            .field("refuses_modes", &self.refuses_modes)
            .finish_non_exhaustive()
    }
}

/// What one screen is told to do.
#[derive(Debug, Default)]
struct Part {
    /// How many of the next frames it refuses, says it is busy for, and shows a refresh late.
    refuses: u32,
    busy: u32,
    late: u32,
    /// How many of the next frames it never shows.
    lost: u32,
    /// Whether it says that it will tell a frame shown [`GIVES_UP_AFTER`] later than it may.
    says_late: bool,
    plane_taken: bool,
    /// Whether another program has the display, and whether it has yet to tell that it is back.
    away: bool,
    back: bool,
    unplugged: bool,
    /// Whether it told that it is unplugged.
    told_unplugged: bool,
    /// The last frames it showed.
    shown: VecDeque<(FrameId, RefreshAt)>,
}

impl Board {
    fn wake(&self) {
        if let Some(wake) = &*self.wake.borrow() {
            wake();
        }
    }

    fn part(&self, id: OutputId) -> RefMut<'_, Part> {
        RefMut::map(self.parts.borrow_mut(), |parts| {
            parts.entry(id).or_default()
        })
    }
}

impl PlayedScreens {
    /// The backend, and what commands its screens.
    pub fn new() -> (PlayedScreens, Player) {
        let board = Rc::new(Board::default());
        let player = Player {
            board: Rc::clone(&board),
        };
        (PlayedScreens { board }, player)
    }
}

impl Player {
    /// The next `frames` frames given to output `id`'s screen are refused.
    pub fn refuse(&self, id: OutputId, frames: u32) {
        self.board.part(id).refuses = frames;
    }

    /// The screen of output `id` is busy the next `times` times it is given a frame.
    pub fn be_busy(&self, id: OutputId, times: u32) {
        self.board.part(id).busy = times;
    }

    /// The next `frames` frames of output `id` show a refresh after the one promised.
    pub fn be_late(&self, id: OutputId, frames: u32) {
        self.board.part(id).late = frames;
    }

    /// The next `frames` frames of output `id` never show, though it takes them: one that the core asks about is told as
    /// failed [`GIVES_UP_AFTER`] later.
    pub fn lose(&self, id: OutputId, frames: u32) {
        self.board.part(id).lost = frames;
    }

    /// Output `id`'s screen says that it may tell a frame shown as late as [`GIVES_UP_AFTER`] after, as a real one
    /// does, which knows no better: [`Player::wake`] has it heard before. Or it says the very time again.
    pub fn say_late_when_it_tells(&self, id: OutputId, late: bool) {
        self.board.part(id).says_late = late;
    }

    /// Wakes the core, which hears every screen.
    pub fn wake(&self) {
        self.board.wake();
    }

    /// Another program takes the display that shows output `id`, or gives it back, and the core is woken.
    pub fn take_back(&self, id: OutputId, taken: bool) {
        let mut part = self.board.part(id);
        part.away = taken;
        part.back = !taken;
        drop(part);
        if !taken {
            self.board.wake();
        }
    }

    /// Something else takes the plane output `id`'s frames show on, or gives it back: every frame is
    /// refused meanwhile.
    pub fn take_plane(&self, id: OutputId, taken: bool) {
        self.board.part(id).plane_taken = taken;
    }

    /// The monitors refuse every mode asked from now on, or take them again.
    pub fn refuse_modes(&self, refuse: bool) {
        *self.board.refuses_modes.borrow_mut() = refuse;
    }

    /// Unplugs output `id`'s connector, and wakes the core.
    pub fn unplug(&self, id: OutputId) {
        self.board.part(id).unplugged = true;
        self.board.wake();
    }

    /// The last frames output `id`'s screen took, 64 at most, each with the refresh it shows at.
    pub fn shown(&self, id: OutputId) -> Vec<(FrameId, RefreshAt)> {
        self.board.part(id).shown.iter().copied().collect()
    }
}

impl Backend for PlayedScreens {
    fn start(&mut self, wake: Box<dyn Fn() + Send>) {
        *self.board.wake.borrow_mut() = Some(wake);
    }

    fn open(
        &mut self,
        id: OutputId,
        mode: Mode,
        now: Duration,
    ) -> Result<Box<dyn Screen>, Refused> {
        self.board.takes_a_mode()?;
        Ok(Box::new(PlayedScreen {
            id,
            identity: crate::identity(id),
            mode,
            timing: Timing::new(&mode, now, 0),
            waiting: None,
            to_tell: Vec::new(),
            to_fail: Vec::new(),
            board: Rc::clone(&self.board),
        }))
    }
}

impl Board {
    fn takes_a_mode(&self) -> Result<(), Refused> {
        let refuses: Ref<'_, bool> = self.refuses_modes.borrow();
        if *refuses {
            return Err(Refused("the monitor has no such mode".to_owned()));
        }
        Ok(())
    }
}

impl PlayedScreen {
    /// `last`, or the refresh its own last frame shows at if that is later: the core does not know of a
    /// frame shown late that it did not ask about.
    fn after_its_own(&self, last: RefreshAt) -> RefreshAt {
        self.waiting.map_or(last, |own| later(last, own))
    }
}

#[derive(Debug)]
struct PlayedScreen {
    id: OutputId,
    identity: Identity,
    mode: Mode,
    timing: Timing,
    /// The refresh its last frame shows at.
    waiting: Option<RefreshAt>,
    /// The frames to tell shown, each at the refresh it does show at.
    to_tell: Vec<(FrameId, RefreshAt)>,
    /// The frames to tell failed, and when.
    to_fail: Vec<(FrameId, Duration)>,
    board: Rc<Board>,
}

impl Screen for PlayedScreen {
    fn identity(&self) -> &Identity {
        &self.identity
    }

    fn timing(&self) -> &Timing {
        &self.timing
    }

    fn test(&self, _mode: Mode) -> Result<(), Refused> {
        self.board.takes_a_mode()
    }

    fn set_mode(&mut self, mode: Mode, now: Duration, last: RefreshAt) {
        self.timing
            .follow(&self.mode, &mode, now, self.after_its_own(last));
        self.mode = mode;
    }

    fn show(&mut self, frame: Show) -> Result<RefreshAt, NotShown> {
        let refused = |why: &str| Err(NotShown::Refused(Refused(why.to_owned())));
        let mut part = self.board.part(self.id);
        if part.unplugged {
            return refused("its connector is unplugged");
        }
        if part.away {
            return Err(NotShown::Away);
        }
        if part.plane_taken {
            return refused("its plane is taken");
        }
        if part.refuses > 0 {
            part.refuses -= 1;
            return refused("the kernel refuses the frame");
        }
        if part.busy > 0 {
            part.busy -= 1;
            return Err(NotShown::Busy);
        }
        if self.waiting.is_some_and(|waiting| waiting.at > frame.now) {
            return Err(NotShown::Busy);
        }
        let last = self.after_its_own(frame.last);
        // The refresh aimed at may have shown the frame before, late.
        let aimed = match self.waiting {
            Some(before) if frame.aimed.seq <= before.seq => {
                self.timing.reachable(frame.ready, last, false)
            }
            _ => frame.aimed,
        };
        let promised = self.timing.present(frame.ready, aimed, last);
        let shown = if part.late > 0 {
            part.late -= 1;
            let missed = promised.at.saturating_add(Duration::from_nanos(1));
            self.timing.present(missed, promised, promised)
        } else {
            promised
        };
        self.waiting = Some(shown);
        if part.lost > 0 {
            part.lost -= 1;
            if frame.tell {
                let at = frame.now.saturating_add(GIVES_UP_AFTER);
                self.to_fail.push((frame.frame, at));
            }
            return Ok(promised);
        }
        if frame.tell {
            self.to_tell.push((frame.frame, shown));
        }
        if part.shown.len() == REMEMBERED {
            part.shown.pop_front();
        }
        part.shown.push_back((frame.frame, shown));
        Ok(promised)
    }

    fn next_news(&self) -> Option<Duration> {
        let late = match self.board.part(self.id).says_late {
            true => GIVES_UP_AFTER,
            false => Duration::ZERO,
        };
        let shown = self.to_tell.iter().map(|(_, shown)| shown.at + late);
        let failed = self.to_fail.iter().map(|(_, at)| *at);
        shown.chain(failed).min()
    }

    fn news(&mut self, now: Duration) -> Option<News> {
        let mut part = self.board.part(self.id);
        if part.unplugged {
            self.to_tell.clear();
            self.to_fail.clear();
            return (!std::mem::replace(&mut part.told_unplugged, true)).then_some(News::Lost);
        }
        if std::mem::take(&mut part.back) {
            return Some(News::Back);
        }
        if let Some(place) = self.to_fail.iter().position(|(_, at)| *at <= now) {
            let (frame, _) = self.to_fail.remove(place);
            return Some(News::Failed { frame });
        }
        crate::take_shown(&mut self.to_tell, now)
    }
}
