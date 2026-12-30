//! The virtual screens: nothing refuses, and a promise is always kept.

use std::time::Duration;

use yuna_output::{
    Backend, Identity, Mode, News, NotShown, RefreshAt, Refused, Screen, Show, Timing,
};
use yuna_types::{FrameId, OutputId};

/// The backend whose screens exist by being asked for.
#[derive(Debug, Default)]
pub struct VirtualScreens;

impl Backend for VirtualScreens {
    /// Its screens' news come at the times they give: they wake nobody.
    fn start(&mut self, _wake: Box<dyn Fn() + Send>) {}

    fn open(
        &mut self,
        id: OutputId,
        mode: Mode,
        now: Duration,
    ) -> Result<Box<dyn Screen>, Refused> {
        Ok(Box::new(VirtualScreen {
            identity: crate::identity(id),
            mode,
            timing: Timing::new(&mode, now, 0),
            to_tell: Vec::new(),
        }))
    }
}

#[derive(Debug)]
struct VirtualScreen {
    identity: Identity,
    mode: Mode,
    timing: Timing,
    /// The frames to tell shown, each at the refresh it was promised: those of the refreshes to come, one
    /// or two.
    to_tell: Vec<(FrameId, RefreshAt)>,
}

impl Screen for VirtualScreen {
    fn identity(&self) -> &Identity {
        &self.identity
    }

    fn timing(&self) -> &Timing {
        &self.timing
    }

    fn test(&self, _mode: Mode) -> Result<(), Refused> {
        Ok(())
    }

    fn set_mode(&mut self, mode: Mode, now: Duration, last: RefreshAt) {
        self.timing.follow(&self.mode, &mode, now, last);
        self.mode = mode;
    }

    fn show(&mut self, frame: Show) -> Result<RefreshAt, NotShown> {
        let promised = self.timing.present(frame.ready, frame.aimed, frame.last);
        if frame.tell {
            self.to_tell.push((frame.frame, promised));
        }
        Ok(promised)
    }

    fn next_news(&self) -> Option<Duration> {
        self.to_tell.iter().map(|(_, promised)| promised.at).min()
    }

    fn news(&mut self, now: Duration) -> Option<News> {
        crate::take_shown(&mut self.to_tell, now)
    }
}
