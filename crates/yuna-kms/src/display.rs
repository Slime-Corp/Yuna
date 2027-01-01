//! The backend of the monitors: [`Display`], on the kernel's calls
//! ([the rules](../../../docs/rules/driving-monitors.md)).
//!
//! A monitor that is driven has a CRTC and its primary plane to itself, and a picture on that plane. What is asked of the
//! kernel is in `state.rs`, one monitor's life in `screen.rs`, what to drive when not all fits in `fitting.rs`.
//!
//! The first commit sets every property of every object, and so does the first after another program had the display: what
//! that one left would show. Those after it touch only what they change.

mod fitting;
mod screen;
mod state;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::rc::Rc;
use std::time::Duration;

use rustix::event::epoll;
use rustix::io::Errno;
use yuna_output::{Backend, Changed, Identity, Mode, Refused, Screen, Wanted};
use yuna_types::OutputId;

use crate::edid;
use crate::hotplugs::Hotplugs;
use crate::kernel::{
    BlobId, Commit, Connection, ConnectorId, Event, Framebuffer, FramebufferId, Kernel, Object,
    PlaneLayout, Request,
};
use crate::uapi::{DRM_MODE_FLAG_INTERLACE, ModeInfo};
use screen::MonitorScreen;
use state::{Drive, Known, Scope, Way};

/// Makes the buffers that the monitors' pictures are in.
pub trait Buffers: fmt::Debug {
    /// A black one of `size`, that the display can show.
    fn make(&mut self, size: (u32, u32)) -> Result<Buffer, Refused>;
}

/// A buffer of pixels, all its planes in one file.
#[derive(Debug)]
pub struct Buffer {
    /// Its memory.
    pub file: OwnedFd,
    /// Its format, by its four characters.
    pub format: u32,
    /// How its pixels lie; none when only the driver knows.
    pub modifier: Option<u64>,
    /// How many bytes from a row to the next, and where the first begins, of each of its planes.
    pub planes: Vec<(u32, u32)>,
}

/// A display device, whose monitors are screens. Its clones are the same one.
pub struct Display<K> {
    card: Rc<RefCell<Held<K>>>,
    /// The file that is readable when it has something to tell, apart from `card` so that it can be lent.
    file: Option<Rc<OwnedFd>>,
}

impl<K> Clone for Display<K> {
    fn clone(&self) -> Display<K> {
        Display {
            card: Rc::clone(&self.card),
            file: self.file.clone(),
        }
    }
}

impl<K> fmt::Debug for Display<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Display").finish_non_exhaustive()
    }
}

/// What the display's screens share.
struct Held<K> {
    kernel: K,
    buffers: Box<dyn Buffers>,
    /// What tells of the monitors plugged in, if anything does.
    hotplugs: Option<Box<dyn Hotplugs>>,
    known: Known,
    /// What is driven, by its output.
    driven: BTreeMap<OutputId, Driven>,
    /// Which CRTC and plane the monitors last found to fit are to have.
    planned: Vec<(ConnectorId, Way)>,
    /// Whether the kernel's whole state is Yuna's: else the next commit sets all of it.
    ours: bool,
    /// Whether another program has the display.
    away: bool,
    /// What may have changed of the monitors since the core was told.
    changed: Option<Changed>,
    /// Whether the connectors were asked what is plugged in them: the kernel tells of each change since.
    is_probed: bool,
    /// The last token given.
    tokens: u64,
    /// Wakes the core, for a screen's news that it does not expect.
    wake: Option<Box<dyn Fn() + Send>>,
}

/// A monitor that is driven.
#[derive(Debug)]
struct Driven {
    drive: Drive,
    /// Who its monitor is: another may come in its place.
    identity: Identity,
    light: Light,
    /// The mode that it is to have, while `drive` has not got it: it could not be asked of the kernel.
    wanted: Option<Mode>,
    /// Its clock began anew: what was learnt of it is past. The screen takes it back.
    restarted: bool,
    /// The flips that the kernel told and that the screen has not heard of yet.
    flips: Vec<Flip>,
    /// Whether its connector lost its monitor.
    unplugged: bool,
    /// Whether the display came back, and the screen has not told it yet.
    back: bool,
}

/// What the kernel makes of a [`Driven`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Light {
    /// It drives it so.
    Lit,
    /// It drives it, and may not as asked: it is to be asked again before the next frame.
    Doubtful,
    /// It refused, or was not asked yet: the monitor is off, and takes nothing from the others.
    Dark,
}

/// A monitor that is plugged in, its connector, and the kernel's own of each of its modes.
type Plugged = (ConnectorId, yuna_output::Monitor, Vec<ModeInfo>);

/// A flip, as the kernel tells it.
#[derive(Debug, Clone, Copy)]
struct Flip {
    token: u64,
    at: Duration,
}

impl<K: Kernel + 'static> Display<K> {
    /// On `kernel`, the pictures in buffers that `buffers` makes. Refused when the driver has no atomic calls, or lacks a
    /// property that Yuna cannot do without.
    pub fn on(kernel: K, buffers: Box<dyn Buffers>) -> Result<Display<K>, Refused> {
        let driver = kernel.driver().map_err(refused("its driver has no name"))?;
        kernel
            .ask_for_atomic()
            .map_err(|why| Refused(format!("its driver, {driver}, has no atomic calls: {why}")))?;
        let known = Known::of(&kernel).map_err(refused("it does not say what it has"))?;
        let file = kernel
            .file()
            .map(|file| file.try_clone_to_owned())
            .transpose()
            .map_err(|why| Refused(why.to_string()))?
            .map(Rc::new);
        let card = Held {
            kernel,
            buffers,
            hotplugs: None,
            known,
            driven: BTreeMap::new(),
            planned: Vec::new(),
            ours: false,
            away: false,
            changed: None,
            is_probed: false,
            tokens: 0,
            wake: None,
        };
        Ok(Display {
            card: Rc::new(RefCell::new(card)),
            file,
        })
    }

    /// Has `hotplugs` tell when a monitor is plugged in or out: the display then looks at its connectors by itself.
    pub fn follow(mut self, hotplugs: Box<dyn Hotplugs>) -> Result<Display<K>, Refused> {
        let both = || -> rustix::io::Result<OwnedFd> {
            let both = epoll::create(epoll::CreateFlags::CLOEXEC)?;
            let (data, flags) = (epoll::EventData::new_u64(0), epoll::EventFlags::IN);
            if let Some(file) = &self.file {
                epoll::add(&both, file, data, flags)?;
            }
            epoll::add(&both, hotplugs.file(), data, flags)?;
            Ok(both)
        };
        let both = both().map_err(refused("the monitors plugged in are not watched"))?;
        self.file = Some(Rc::new(both));
        self.card.borrow_mut().hotplugs = Some(hotplugs);
        Ok(self)
    }

    /// Looks at the connectors again: a monitor may have come or left, or its link may have failed, which the kernel asks
    /// to light again. The screens of those that left say so, and the core is told that the monitors changed.
    pub fn look_again(&mut self) {
        self.card.borrow_mut().look_again();
    }

    /// The display is Yuna's again, after another program had it: each monitor is driven as it was, black, and its
    /// screen says that it is back. One that the kernel refuses is tried again with its next frame.
    pub fn come_back(&mut self) {
        let mut card = self.card.borrow_mut();
        (card.away, card.ours) = (false, false);
        if let Err(why) = card.light_all() {
            tracing::error!(%why, "not every monitor is lit again");
        }
        for driven in card.driven.values_mut() {
            driven.back = true;
        }
        card.tell(Changed::Anew);
    }
}

/// The reason `why`, and the kernel's own.
fn refused(why: &'static str) -> impl Fn(Errno) -> Refused {
    move |error| Refused(format!("{why}: {error}"))
}

impl<K: Kernel> Held<K> {
    /// [`Display::look_again`].
    fn look_again(&mut self) {
        self.find_unplugged();
        self.tell(Changed::Anew);
        if self.away {
            // All is lit again once it is back.
            return;
        }
        for id in self.badly_linked() {
            if let Err(why) = self.light(id) {
                tracing::error!(output = id.0, %why, "a monitor whose link failed stays dark");
            }
        }
    }

    /// Every monitor that is plugged in and that Yuna can drive: as the kernel last saw them, or with `probe` as they
    /// answer now, which takes time. Then the connectors of which nothing is known, as they are not read.
    fn plugged(&self, probe: bool) -> (Vec<Plugged>, Vec<ConnectorId>) {
        let connectors = match self.kernel.resources() {
            Ok(resources) => resources.connectors,
            Err(why) => {
                tracing::error!(%why, "the card does not say what its connectors are");
                let driven = self.driven.values();
                return (Vec::new(), driven.map(|it| it.drive.connector).collect());
            }
        };
        let mut unread = Vec::new();
        let read = connectors.into_iter().filter_map(|id| {
            self.monitor(id, probe).unwrap_or_else(|why| {
                tracing::warn!(connector = id.0, %why, "a connector is not read");
                // It is gone, or there and silent.
                unread.extend((why != Errno::NOENT).then_some(id));
                None
            })
        });
        (read.collect(), unread)
    }

    /// The monitor of connector `id`; none when there is none that Yuna can drive.
    fn monitor(&self, id: ConnectorId, probe: bool) -> rustix::io::Result<Option<Plugged>> {
        let connector = self.kernel.connector(id, probe)?;
        if connector.connection != Connection::Connected {
            return Ok(None);
        }
        let object = Object::Connector(id);
        let mut who = None;
        for (property, value) in self.kernel.properties(object)? {
            match self.kernel.property(property)?.name.as_str() {
                // A headset: no desktop is shown on it.
                "non-desktop" if value != 0 => return Ok(None),
                "EDID" if value != 0 => {
                    let bytes = self.kernel.blob(BlobId(value as u32));
                    // The kernel read the monitor again meanwhile, and has another: the connector is not gone.
                    let bytes = bytes.map_err(|why| match why {
                        Errno::NOENT => Errno::AGAIN,
                        why => why,
                    });
                    who = edid::Monitor::read(&bytes?);
                }
                _ => {}
            }
        }
        let mut known = connector.modes;
        known.retain(|mode| mode.flags & DRM_MODE_FLAG_INTERLACE == 0);
        known.sort_by_key(|mode| !mode.is_preferred());
        let (mut modes, mut infos) = (Vec::new(), Vec::new());
        for info in known {
            let Some(mode) = yunas(&info).filter(|mode| !modes.contains(mode)) else {
                continue;
            };
            modes.push(mode);
            infos.push(info);
        }
        if modes.is_empty() {
            tracing::warn!(connector.name, "a monitor has no mode that Yuna can drive");
            return Ok(None);
        }
        let (make, model, serial) = who.map_or_else(Default::default, |who| {
            (who.maker, who.model, who.serial.unwrap_or_default())
        });
        let monitor = yuna_output::Monitor {
            identity: Identity {
                name: connector.name,
                make,
                model,
                serial,
            },
            modes,
            millimetres: connector.millimetres,
        };
        Ok(Some((id, monitor, infos)))
    }

    /// A framebuffer, in a new black buffer of `mode`'s size.
    fn picture(&mut self, mode: &ModeInfo) -> Result<FramebufferId, Refused> {
        let size = (mode.hdisplay.into(), mode.vdisplay.into());
        let buffer = self.buffers.make(size)?;
        let file = buffer.file.as_fd();
        let handle = self
            .kernel
            .import(file)
            .map_err(refused("the display does not take the buffer"))?;
        let layouts = buffer.planes.iter().map(|(pitch, offset)| PlaneLayout {
            buffer: handle,
            pitch: *pitch,
            offset: *offset,
        });
        let made = self.kernel.add_framebuffer(&Framebuffer {
            size,
            format: buffer.format,
            modifier: buffer.modifier,
            layouts: layouts.collect(),
        });
        // The framebuffer keeps the memory; a handle left open would outlive Yuna with the display's file.
        if let Err(why) = self.kernel.close_buffer(handle) {
            tracing::error!(%why, "a buffer's handle stays open");
        }
        made.map_err(refused("the display does not show the buffer"))
    }

    fn forget(&self, picture: FramebufferId) {
        if let Err(why) = self.kernel.close_framebuffer(picture) {
            tracing::error!(%why, "a framebuffer stays open");
        }
    }

    /// Marks the driven monitors that left, one replaced by another included, and has the core hear of it.
    fn find_unplugged(&mut self) {
        // Asked anew: what the kernel last saw may be older than the event.
        let (plugged, unread) = self.plugged(true);
        self.is_probed = true;
        let mut has_left = false;
        for driven in self.driven.values_mut().filter(|driven| !driven.unplugged) {
            let mut there = plugged.iter();
            let is_unread = unread.contains(&driven.drive.connector);
            driven.unplugged = !is_unread
                && !there.any(|(connector, monitor, _)| {
                    *connector == driven.drive.connector && monitor.identity == driven.identity
                });
            has_left |= driven.unplugged;
        }
        if has_left {
            self.tell(Changed::Anew);
        }
    }

    /// Has the core look at the monitors again.
    fn tell(&mut self, changed: Changed) {
        self.changed = self.changed.max(Some(changed));
        self.wake();
    }

    /// The driven monitors whose link the kernel says to be bad: they are dark until lit again.
    fn badly_linked(&self) -> Vec<OutputId> {
        let driven = self.driven.iter().filter(|(_, driven)| !driven.unplugged);
        let bad = driven.filter(|(_, driven)| {
            state::has_bad_link(&self.kernel, driven.drive.connector).unwrap_or(false)
        });
        bad.map(|(id, _)| *id).collect()
    }

    /// What is to be driven, but for the monitors that left.
    fn drives(&self) -> Vec<Drive> {
        let there = self.driven.values().filter(|driven| !driven.unplugged);
        there.map(|driven| driven.drive).collect()
    }

    /// What is driven beside the monitors of `connectors` and the outputs of `leaving`: those that the kernel refuses count
    /// for nothing.
    fn drives_beside(&self, connectors: &[ConnectorId], leaving: &[OutputId]) -> Vec<Drive> {
        let there = self.driven.iter().filter(|(id, driven)| {
            !driven.unplugged
                && driven.light != Light::Dark
                && !connectors.contains(&driven.drive.connector)
                && !leaving.contains(id)
        });
        there.map(|(_, driven)| driven.drive).collect()
    }

    /// Has the kernel drive output `id`'s monitor as its `drive` says, and waits until it does. The others are left alone
    /// when the display is Yuna's already.
    fn light(&mut self, id: OutputId) -> Result<(), Errno> {
        if !self.ours {
            let done = self.light_all();
            let light = self.driven.get(&id).map(|driven| driven.light);
            return if light == Some(Light::Lit) {
                Ok(())
            } else {
                done
            };
        }
        let Some(driven) = self.driven.get(&id) else {
            return Ok(());
        };
        let (drive, was) = (driven.drive, driven.light);
        let done = self.change(Scope::One(drive.way()), &[drive], Commit::Settle);
        if self.note(done).is_err() && self.ours {
            if was != Light::Dark {
                // The kernel drives it still, as it did: it goes dark, and the others are left what it took.
                return self.light_all();
            }
            // Something else may be taken.
            self.tell(Changed::Refused);
        }
        if let Some(driven) = self.driven.get_mut(&id)
            && done.is_ok()
        {
            (driven.light, driven.restarted) = (Light::Lit, true);
        }
        done
    }

    /// Has the kernel drive every monitor, and nothing else, and waits until it does. One that left is left out: the
    /// kernel may refuse the others with it. When it refuses the whole all the same, it drives those that it takes, in
    /// their order, and why it refuses the others is given.
    fn light_all(&mut self) -> Result<(), Errno> {
        self.find_unplugged();
        let mut drives = self.drives();
        let done = self.change(Scope::All, &drives, Commit::Settle);
        let mut are_set = done;
        if done.is_err() && done != Err(Errno::ACCESS) {
            drives = self.those_that_fit(drives);
            are_set = self.change(Scope::All, &drives, Commit::Settle);
        }
        self.ours = are_set.is_ok();
        for driven in self.driven.values_mut() {
            let mut set = drives.iter();
            let is_set = set.any(|drive| drive.connector == driven.drive.connector);
            driven.light = match (self.ours && is_set, driven.wanted) {
                (true, None) => Light::Lit,
                (true, Some(_)) => Light::Doubtful,
                (false, _) => Light::Dark,
            };
            driven.restarted = true;
        }
        if self.note(are_set).is_err() || done.is_err() {
            // The kernel may take less, now or once the display is Yuna's again.
            self.tell(Changed::Refused);
        }
        are_set.and(done)
    }

    /// Those of `drives` that the kernel takes together, the first ones first.
    fn those_that_fit(&self, drives: Vec<Drive>) -> Vec<Drive> {
        let mut fit = Vec::new();
        for drive in drives {
            fit.push(drive);
            let test = Commit::Test { may_go_dark: true };
            if let Err(why) = self.change(Scope::All, &fit, test) {
                tracing::error!(connector = drive.connector.0, %why, "a monitor stays dark");
                fit.pop();
            }
        }
        fit
    }

    /// Takes note of who has the display, by what a commit gave.
    fn note(&mut self, done: Result<(), Errno>) -> Result<(), Errno> {
        if done == Err(Errno::ACCESS) {
            (self.away, self.ours) = (true, false);
        }
        done
    }

    /// Commits, or tests, what `drives` ask of the objects of `scope`, those that they do not use being turned off.
    fn change(&self, scope: Scope, drives: &[Drive], commit: Commit) -> Result<(), Errno> {
        let mut modes = Vec::new();
        let done = state::request(&self.kernel, scope, drives, &mut modes)
            .and_then(|request| self.kernel.commit(&request, commit));
        for blob in modes {
            // The kernel keeps one that a property points to.
            if let Err(why) = self.kernel.destroy_blob(blob) {
                tracing::error!(%why, "a mode's blob stays");
            }
        }
        done
    }

    /// Has output `id`'s monitor shown its picture at the next refresh, told by a flip if asked: gives its token then.
    fn flip(&mut self, id: OutputId, tell: bool) -> Result<Option<u64>, Errno> {
        let drive = self.driven.get(&id).ok_or(Errno::NOENT)?.drive;
        let mut request = Request::new();
        let plane = Object::Plane(drive.plane);
        request.set(plane, self.known.picture, drive.picture.0.into());
        let token = tell.then(|| {
            self.tokens += 1;
            self.tokens
        });
        let commit = Commit::Show {
            token,
            may_go_dark: false,
        };
        let done = self.kernel.commit(&request, commit);
        self.note(done).map(|()| token)
    }

    /// Has output `by` hear of its flips at once; the core is woken for the others'.
    fn hear(&mut self, by: OutputId) {
        if self.read_flips().iter().any(|id| *id != by) {
            self.wake();
        }
    }

    /// Reads what the kernel has to tell, and gives each flip to the output that it is of: those are given.
    fn read_flips(&mut self) -> Vec<OutputId> {
        let events = self.kernel.events().unwrap_or_else(|why| {
            tracing::error!(%why, "the display's events are not read");
            Vec::new()
        });
        let mut of = Vec::new();
        for Event::Flipped {
            crtc, token, at, ..
        } in events
        {
            let mut driven = self.driven.iter_mut();
            if let Some((id, driven)) = driven.find(|(_, driven)| driven.drive.crtc == crtc) {
                driven.flips.push(Flip { token, at });
                of.push(*id);
            }
        }
        of
    }

    fn wake(&self) {
        if let Some(wake) = &self.wake {
            wake();
        }
    }
}

/// Yuna's mode for the kernel's `info`; none for one that Yuna has no use for.
fn yunas(info: &ModeInfo) -> Option<Mode> {
    let rate = f64::from(info.refresh_millihertz()?) / 1_000.0;
    Mode::new(info.hdisplay.into(), info.vdisplay.into(), rate).ok()
}

impl<K: Kernel + 'static> Backend for Display<K> {
    fn start(&mut self, wake: Box<dyn Fn() + Send>) {
        self.card.borrow_mut().wake = Some(wake);
    }

    fn open(
        &mut self,
        _id: OutputId,
        _mode: Mode,
        _now: Duration,
    ) -> Result<Box<dyn Screen>, Refused> {
        Err(Refused(
            "a display has the screens of its monitors alone".to_owned(),
        ))
    }

    fn file(&self) -> Option<BorrowedFd<'_>> {
        self.file.as_deref().map(AsFd::as_fd)
    }

    fn has_monitors(&self) -> bool {
        true
    }

    fn changed(&mut self) -> Option<Changed> {
        let mut card = self.card.borrow_mut();
        // For all the screens at once, or the first asked would wake the core for the others'; and for those closed since,
        // or the file would stay readable. The core asks each for its news next.
        card.read_flips();
        if card.hotplugs.as_mut().is_some_and(|it| it.have_come()) {
            // The core is here already: what is found wakes it no more.
            let wake = card.wake.take();
            card.look_again();
            card.wake = wake;
        }
        if card.away { None } else { card.changed.take() }
    }

    fn monitors(&mut self) -> Vec<yuna_output::Monitor> {
        let mut card = self.card.borrow_mut();
        let (plugged, _) = card.plugged(!card.is_probed);
        card.is_probed = true;
        plugged.into_iter().map(|(_, monitor, _)| monitor).collect()
    }

    fn fitting(&mut self, wanted: Vec<Wanted>, leaving: &[OutputId]) -> Vec<Wanted> {
        self.card.borrow_mut().fitting(wanted, leaving)
    }

    fn open_on(
        &mut self,
        id: OutputId,
        wanted: &Wanted,
        now: Duration,
    ) -> Result<Box<dyn Screen>, Refused> {
        let identity = self.card.borrow_mut().open(id, wanted)?;
        let card = Rc::clone(&self.card);
        let screen = MonitorScreen::new(id, identity, wanted.mode, now, card);
        Ok(Box::new(screen))
    }
}
