//! What a card can drive at once, and what a monitor's pictures go through.
//!
//! A card has fewer CRTCs than connectors, each able to drive some of them, and two modes that it takes one at a time may
//! ask too much together. So all that is wanted is tested in one request; when the kernel refuses it, less is tried: every
//! monitor at the same size, near 60 Hz; then the same without the last one; and so on down to one.

use yuna_output::{Changed, Identity, Mode, Refused, Wanted};
use yuna_types::OutputId;

use super::state::{Drive, Scope, Way};
use super::{Driven, Held, Light, refused};
use crate::kernel::{Commit, ConnectorId, FramebufferId, Kernel};
use crate::uapi::ModeInfo;

/// The rate that every monitor and every cable takes, in hertz.
const SAFE_RATE: f64 = 60.0;

/// A monitor wanted, found.
struct Found {
    connector: ConnectorId,
    wanted: Wanted,
    mode: ModeInfo,
    /// The same size at the rate nearest to [`SAFE_RATE`].
    safe: (Mode, ModeInfo),
    /// A picture of that size.
    picture: FramebufferId,
}

impl<K: Kernel> Held<K> {
    /// [`yuna_output::Backend::fitting`].
    pub(super) fn fitting(&mut self, wanted: Vec<Wanted>, leaving: &[OutputId]) -> Vec<Wanted> {
        if self.away {
            tracing::warn!("another program has the display: no monitor can be driven");
            return Vec::new();
        }
        let mut found = Vec::new();
        for wanted in wanted {
            match self.find_with_picture(&wanted) {
                Ok(one) => found.push(one),
                Err(why) => tracing::warn!(wanted.monitor, %why, "a monitor is left dark"),
            }
        }
        let pictures: Vec<FramebufferId> = found.iter().map(|one| one.picture).collect();
        let fits = self.most_that_fits(found, leaving);
        for picture in pictures {
            self.forget(picture);
        }
        fits
    }

    fn most_that_fits(&mut self, mut found: Vec<Found>, leaving: &[OutputId]) -> Vec<Wanted> {
        // Another program may take the display meanwhile: nothing is known of what fits then.
        while !found.is_empty() && !self.away {
            if self.fits(&found, leaving) {
                return found.into_iter().map(|one| one.wanted).collect();
            }
            let safe = found.iter().map(|one| Found {
                connector: one.connector,
                wanted: Wanted {
                    monitor: one.wanted.monitor.clone(),
                    mode: one.safe.0,
                },
                mode: one.safe.1,
                ..*one
            });
            let safe: Vec<Found> = safe.collect();
            if self.fits(&safe, leaving) {
                tracing::warn!("not every rate fits at once: the monitors run near 60 Hz");
                return safe.into_iter().map(|one| one.wanted).collect();
            }
            if let Some(last) = found.pop() {
                let monitor = last.wanted.monitor;
                tracing::warn!(monitor, "a monitor too many for the card: it stays dark");
            }
        }
        Vec::new()
    }

    /// Whether `found` can be driven beside what is already; if so, what each is to go through is kept for its opening.
    fn fits(&mut self, found: &[Found], leaving: &[OutputId]) -> bool {
        let connectors: Vec<ConnectorId> = found.iter().map(|one| one.connector).collect();
        let Some(ways) = self.ways(&connectors, leaving) else {
            return false;
        };
        let more = found.iter().zip(&ways).map(|(one, way)| Drive {
            connector: one.connector,
            crtc: way.crtc,
            plane: way.plane,
            mode: one.mode,
            picture: one.picture,
        });
        let mut drives = self.drives_beside(&connectors, leaving);
        drives.extend(more);
        let test = Commit::Test { may_go_dark: true };
        let done = self.change(Scope::All, &drives, test);
        match self.note(done) {
            Ok(()) => {
                self.planned = connectors.into_iter().zip(ways).collect();
                true
            }
            Err(why) => {
                tracing::debug!(monitors = drives.len(), %why, "the kernel refuses this many");
                false
            }
        }
    }

    fn find_with_picture(&mut self, wanted: &Wanted) -> Result<Found, Refused> {
        let (connector, monitor, modes) = self.find(&wanted.monitor)?;
        let all = || monitor.modes.iter().copied().zip(modes.iter().copied());
        let mode = all().find(|(mode, _)| *mode == wanted.mode);
        let (mode, info) = mode.ok_or_else(no_such_mode)?;
        let same_size = all()
            .filter(|(it, _)| (it.width(), it.height()) == (mode.width(), mode.height()))
            .min_by(|(a, _), (b, _)| {
                let far = |mode: &Mode| (mode.rate() - SAFE_RATE).abs();
                far(a).total_cmp(&far(b))
            });
        Ok(Found {
            connector,
            wanted: wanted.clone(),
            mode: info,
            safe: same_size.unwrap_or((mode, info)),
            picture: self.picture(&info)?,
        })
    }

    /// Finds the monitor named `name`, its modes with the kernel's own.
    fn find(&self, name: &str) -> Result<super::Plugged, Refused> {
        let plugged = self.plugged(false);
        let plugged = plugged.map_err(refused("the card does not say what its connectors are"))?;
        let mut plugged = plugged.into_iter();
        let found = plugged.find(|(_, monitor, _)| monitor.identity.name == name);
        found.ok_or_else(|| Refused(format!("there is no monitor {name}")))
    }

    /// A free CRTC and its primary plane for each of `connectors`, all at once; none when there are not enough. Those of
    /// `leaving` are free.
    fn ways(&self, connectors: &[ConnectorId], leaving: &[OutputId]) -> Option<Vec<Way>> {
        let reach = connectors.iter().map(|it| self.ways_of(*it, leaving));
        let reach: Option<Vec<Vec<Way>>> = reach.collect();
        let mut taken: Vec<Way> = Vec::new();
        choose(&reach?, &mut taken).then_some(taken)
    }

    /// Every free CRTC that can drive `connector`, with each primary plane that it can show; the one that it has, if it
    /// is driven already.
    fn ways_of(&self, connector: ConnectorId, leaving: &[OutputId]) -> Option<Vec<Way>> {
        let mut driven = self.driven.values().filter(|driven| !driven.unplugged);
        if let Some(driven) = driven.find(|driven| driven.drive.connector == connector) {
            return Some(vec![driven.drive.way().1]);
        }
        let encoders = self.kernel.connector(connector, false).ok()?.encoders;
        let reach = encoders
            .iter()
            .filter_map(|id| self.kernel.encoder(*id).ok());
        let reach = reach.fold(0, |all, crtcs| all | crtcs.0);
        let reach = crate::kernel::Crtcs(reach);
        let crtcs = self.known.crtcs.iter().enumerate();
        let ways = crtcs
            .filter(|(at, _)| reach.has(*at))
            .flat_map(|(at, crtc)| {
                let planes = self.known.primaries.iter();
                let planes = planes.filter(move |(_, crtcs)| crtcs.has(at));
                planes.map(|(plane, _)| Way {
                    crtc: *crtc,
                    plane: *plane,
                })
            })
            .filter(|way| self.is_free(*way, leaving));
        Some(ways.collect())
    }

    /// Opens output `id` on the monitor wanted: it is lit, black.
    pub(super) fn open(&mut self, id: OutputId, wanted: &Wanted) -> Result<Identity, Refused> {
        let (connector, monitor, modes) = self.find(&wanted.monitor)?;
        let mut driven = self.driven.values();
        if driven.any(|driven| driven.drive.connector == connector) {
            return Err(Refused("its monitor is driven already".to_owned()));
        }
        let at = monitor.modes.iter().position(|mode| *mode == wanted.mode);
        let mode = modes[at.ok_or_else(no_such_mode)?];
        let planned = self
            .planned
            .iter()
            .position(|(theirs, _)| *theirs == connector);
        let planned = planned.map(|at| self.planned.swap_remove(at).1);
        let way = match planned.filter(|way| self.is_free(*way, &[])) {
            Some(way) => way,
            None => *self
                .ways(&[connector], &[])
                .and_then(|ways| ways.first().copied())
                .as_ref()
                .ok_or_else(|| Refused("the card drives no more monitors at once".to_owned()))?,
        };
        let drive = Drive {
            connector,
            crtc: way.crtc,
            plane: way.plane,
            mode,
            picture: self.picture(&mode)?,
        };
        let driven = Driven {
            drive,
            identity: monitor.identity.clone(),
            light: Light::Dark,
            wanted: None,
            restarted: false,
            flips: Vec::new(),
            unplugged: false,
            back: false,
        };
        let (changed, dark) = (self.changed.take(), self.dark());
        self.driven.insert(id, driven);
        if let Err(why) = self.light(id) {
            self.driven.remove(&id);
            self.forget(drive.picture);
            // The core is told of this refusal by the answer: asked to look again, it would ask for the same, without end.
            if self.changed == Some(Changed::Refused) && self.dark() == dark {
                self.changed = None;
            }
            self.changed = self.changed.max(changed);
            return Err(refused("the kernel does not light it")(why));
        }
        self.changed = self.changed.max(changed);
        Ok(monitor.identity)
    }

    /// The outputs whose monitors are dark.
    fn dark(&self) -> Vec<OutputId> {
        let driven = self.driven.iter();
        let dark = driven.filter(|(_, driven)| driven.light == Light::Dark);
        dark.map(|(id, _)| *id).collect()
    }

    /// Whether no output uses `way`, but for those of `leaving`.
    fn is_free(&self, way: Way, leaving: &[OutputId]) -> bool {
        let mut driven = self.driven.iter().filter(|(id, _)| !leaving.contains(id));
        driven.all(|(_, driven)| driven.drive.crtc != way.crtc && driven.drive.plane != way.plane)
    }

    /// Whether output `id`'s monitor can be driven at `mode` beside the others.
    pub(super) fn test(&mut self, id: OutputId, name: &str, mode: Mode) -> Result<(), Refused> {
        if self.away {
            return Err(Refused("another program has the display".to_owned()));
        }
        let mode = self.kernels(name, mode)?;
        let Some(driven) = self.driven.get(&id) else {
            return Err(Refused("its monitor is not driven".to_owned()));
        };
        let old = driven.drive;
        // The picture that it has serves at another rate.
        let is_resized = mode.size() != old.mode.size();
        let other = is_resized.then(|| self.picture(&mode)).transpose()?;
        let asked = Drive {
            mode,
            picture: other.unwrap_or(old.picture),
            ..old
        };
        let mut drives = self.drives_beside(&[old.connector], &[]);
        drives.push(asked);
        let test = Commit::Test { may_go_dark: true };
        let done = self.change(Scope::All, &drives, test);
        if let Some(picture) = other {
            self.forget(picture);
        }
        done.map_err(refused("the kernel refuses the mode"))
    }

    /// Drives output `id`'s monitor, named `name`, at `mode`. One refused stays what it is to be driven at, and is tried
    /// again with each frame ([`Held::relight`]).
    pub(super) fn set_mode(&mut self, id: OutputId, name: &str, mode: Mode) -> Result<(), Refused> {
        let Some(driven) = self.driven.get_mut(&id) else {
            return Ok(());
        };
        let old = driven.drive.mode;
        driven.wanted = Some(mode);
        if driven.light == Light::Lit {
            driven.light = Light::Doubtful;
        }
        let mode = self.kernels(name, mode)?;
        // What it shows stays there at another rate.
        let is_resized = mode.size() != old.size();
        let picture = is_resized.then(|| self.picture(&mode)).transpose()?;
        let Some(driven) = self.driven.get_mut(&id) else {
            return Ok(());
        };
        let before = picture.map(|new| std::mem::replace(&mut driven.drive.picture, new));
        (driven.drive.mode, driven.wanted) = (mode, None);
        let done = self.light(id);
        // Shown no more, or kept by the plane that shows it still.
        if let Some(before) = before {
            self.forget(before);
        }
        done.map_err(refused("the kernel refuses the mode"))
    }

    /// Lights output `id`'s monitor, which is not driven as it is to be.
    pub(super) fn relight(&mut self, id: OutputId, name: &str) -> Result<(), Refused> {
        match self.driven.get(&id).and_then(|driven| driven.wanted) {
            Some(mode) => self.set_mode(id, name, mode),
            None => self
                .light(id)
                .map_err(refused("the kernel does not light it")),
        }
    }

    /// The kernel's own of `mode`, of the monitor named `name`.
    fn kernels(&self, name: &str, mode: Mode) -> Result<ModeInfo, Refused> {
        let (_, monitor, modes) = self.find(name)?;
        let at = monitor.modes.iter().position(|it| *it == mode);
        Ok(modes[at.ok_or_else(no_such_mode)?])
    }

    /// Drives output `id`'s monitor no more: it goes dark.
    pub(super) fn close(&mut self, id: OutputId) {
        let Some(driven) = self.driven.remove(&id) else {
            return;
        };
        if self.ours {
            let done = self.change(Scope::One(driven.drive.way()), &[], Commit::Settle);
            if let Err(why) = self.note(done) {
                tracing::warn!(output = id.0, %why, "a monitor is not turned off");
                // What is left of it goes with the next commit, which sets everything.
                self.ours = false;
            }
        }
        self.forget(driven.drive.picture);
    }
}

fn no_such_mode() -> Refused {
    Refused("the monitor has no such mode".to_owned())
}

/// Picks one of each of `reach`, no CRTC nor plane twice, after those of `taken`. Says whether it could.
fn choose(reach: &[Vec<Way>], taken: &mut Vec<Way>) -> bool {
    let Some(ways) = reach.get(taken.len()) else {
        return true;
    };
    for way in ways {
        if taken
            .iter()
            .any(|it| it.crtc == way.crtc || it.plane == way.plane)
        {
            continue;
        }
        taken.push(*way);
        if choose(reach, taken) {
            return true;
        }
        taken.pop();
    }
    false
}
