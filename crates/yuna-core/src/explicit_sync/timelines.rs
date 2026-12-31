//! The timelines that clients share: the kernel's DRM synchronisation objects, which a GPU's render node
//! takes from any program.
//!
//! A timeline is a counter that only goes up. A program names a place on it, a *point*, before a GPU has
//! done the work that reaches it, or before that work was even asked.

#![expect(
    unsafe_code,
    reason = "the kernel's calls on synchronisation objects, which rustix has no function for"
)]

use std::fs::{self, File};
use std::io;
use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;
use std::rc::Rc;

use rustix::event::{EventfdFlags, eventfd};
use rustix::ioctl::{Opcode, Updater, ioctl, opcode};

/// What takes clients' timelines, each named by a number of its own: the kernel, but in the tests, which
/// open no GPU.
pub trait TimelineDevice {
    /// Takes the timeline that `file` names, until it is forgotten; an error if it names none.
    fn import(&self, file: OwnedFd) -> io::Result<u32>;

    /// Lets a timeline go. Called once for each taken.
    fn forget(&self, timeline: u32);

    /// A descriptor readable once `timeline` has reached `point`, whether what reaches it was asked yet
    /// or not.
    fn reached(&self, timeline: u32, point: u64) -> io::Result<OwnedFd>;

    /// Has `timeline` reach `point`.
    fn reach(&self, timeline: u32, point: u64) -> io::Result<()>;
}

/// A client's timeline, let go once nothing names it.
pub(crate) struct Timeline {
    device: Rc<dyn TimelineDevice>,
    number: u32,
}

impl Timeline {
    pub(crate) fn import(device: &Rc<dyn TimelineDevice>, file: OwnedFd) -> io::Result<Timeline> {
        Ok(Timeline {
            number: device.import(file)?,
            device: Rc::clone(device),
        })
    }

    /// See [`TimelineDevice::reached`].
    pub(crate) fn reached(&self, point: u64) -> io::Result<OwnedFd> {
        self.device.reached(self.number, point)
    }

    /// See [`TimelineDevice::reach`].
    pub(crate) fn reach(&self, point: u64) -> io::Result<()> {
        self.device.reach(self.number, point)
    }
}

impl PartialEq for Timeline {
    fn eq(&self, other: &Timeline) -> bool {
        self.number == other.number
    }
}

impl std::fmt::Debug for Timeline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Timeline").field(&self.number).finish()
    }
}

impl Drop for Timeline {
    fn drop(&mut self) {
        self.device.forget(self.number);
    }
}

/// A GPU's render node, whose timelines tell when they reach a point.
#[derive(Debug)]
pub(crate) struct RenderNode(File);

/// `struct drm_get_cap`, of `linux/drm.h` as all those below.
#[repr(C)]
struct GetCap {
    capability: u64,
    value: u64,
}

/// `struct drm_syncobj_handle`, as before Linux gave it a `point`, which a file that names a timeline has
/// no use for: the kernel takes the shorter one, the rest as zeros.
#[repr(C)]
struct SyncobjHandle {
    handle: u32,
    flags: u32,
    fd: RawFd,
    pad: u32,
}

/// `struct drm_syncobj_destroy`.
#[repr(C)]
struct SyncobjDestroy {
    handle: u32,
    pad: u32,
}

/// `struct drm_syncobj_timeline_array`: `handles` and `points` are the addresses of as many as `count`.
#[repr(C)]
struct SyncobjTimelineArray {
    handles: u64,
    points: u64,
    count: u32,
    flags: u32,
}

/// `struct drm_syncobj_eventfd`.
#[repr(C)]
struct SyncobjEventfd {
    handle: u32,
    flags: u32,
    point: u64,
    fd: RawFd,
    pad: u32,
}

/// `DRM_CAP_SYNCOBJ_TIMELINE`.
const TIMELINES: u64 = 0x14;

const GET_CAP: Opcode = opcode::read_write::<GetCap>(b'd', 0x0C);
const SYNCOBJ_DESTROY: Opcode = opcode::read_write::<SyncobjDestroy>(b'd', 0xC0);
const SYNCOBJ_FD_TO_HANDLE: Opcode = opcode::read_write::<SyncobjHandle>(b'd', 0xC2);
const SYNCOBJ_TIMELINE_SIGNAL: Opcode = opcode::read_write::<SyncobjTimelineArray>(b'd', 0xCD);
const SYNCOBJ_EVENTFD: Opcode = opcode::read_write::<SyncobjEventfd>(b'd', 0xCF);

impl RenderNode {
    /// The render node whose device number is `major` and `minor`; none if it is not found, or if its
    /// driver or its kernel has no timelines that tell when they reach a point (Linux 6.6).
    pub(crate) fn open(major: u32, minor: u32) -> io::Result<Option<RenderNode>> {
        let number = rustix::fs::makedev(major, minor);
        let node = fs::read_dir(Path::new("/dev/dri"))?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| {
                fs::metadata(path)
                    .is_ok_and(|it| it.file_type().is_char_device() && it.rdev() == number)
            });
        let Some(node) = node else {
            return Ok(None);
        };
        let node = RenderNode(File::options().read(true).write(true).open(node)?);
        Ok(node.tells_points()?.then_some(node))
    }

    fn tells_points(&self) -> io::Result<bool> {
        let mut asked = GetCap {
            capability: TIMELINES,
            value: 0,
        };
        // SAFETY: the opcode is the kernel's for this structure, which holds no address.
        unsafe { ioctl(&self.0, Updater::<GET_CAP, _>::new(&mut asked)) }?;
        if asked.value == 0 {
            return Ok(false);
        }
        // No timeline is numbered 0: a kernel that knows the call answers that there is none.
        let unknown = self.tell(0, 0, &eventfd(0, EventfdFlags::CLOEXEC)?);
        Ok(unknown == Err(rustix::io::Errno::NOENT))
    }

    /// Has the kernel write in `told` once `timeline` has reached `point`.
    fn tell(&self, timeline: u32, point: u64, told: &OwnedFd) -> rustix::io::Result<()> {
        let mut asked = SyncobjEventfd {
            handle: timeline,
            // Reached, not only asked for.
            flags: 0,
            point,
            fd: told.as_raw_fd(),
            pad: 0,
        };
        // SAFETY: the opcode is the kernel's for this structure, which holds no address; the kernel
        // keeps its own hold of the descriptor's file.
        unsafe { ioctl(&self.0, Updater::<SYNCOBJ_EVENTFD, _>::new(&mut asked)) }
    }
}

impl TimelineDevice for RenderNode {
    fn import(&self, file: OwnedFd) -> io::Result<u32> {
        let mut asked = SyncobjHandle {
            handle: 0,
            flags: 0,
            fd: file.as_fd().as_raw_fd(),
            pad: 0,
        };
        // SAFETY: the opcode is the kernel's for this structure, which holds no address; a file of
        // another kind answers with an error.
        unsafe { ioctl(&self.0, Updater::<SYNCOBJ_FD_TO_HANDLE, _>::new(&mut asked)) }?;
        Ok(asked.handle)
    }

    fn forget(&self, timeline: u32) {
        let mut asked = SyncobjDestroy {
            handle: timeline,
            pad: 0,
        };
        // SAFETY: the opcode is the kernel's for this structure, which holds no address.
        let forgotten = unsafe { ioctl(&self.0, Updater::<SYNCOBJ_DESTROY, _>::new(&mut asked)) };
        if let Err(error) = forgotten {
            tracing::warn!(%error, "a client's timeline cannot be let go");
        }
    }

    fn reached(&self, timeline: u32, point: u64) -> io::Result<OwnedFd> {
        let told = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        self.tell(timeline, point, &told)?;
        Ok(told)
    }

    fn reach(&self, timeline: u32, point: u64) -> io::Result<()> {
        let mut asked = SyncobjTimelineArray {
            handles: std::ptr::from_ref(&timeline).expose_provenance() as u64,
            points: std::ptr::from_ref(&point).expose_provenance() as u64,
            count: 1,
            flags: 0,
        };
        // SAFETY: the opcode is the kernel's for this structure, whose two addresses are those of one
        // number each, alive and only read during the call.
        unsafe {
            ioctl(
                &self.0,
                Updater::<SYNCOBJ_TIMELINE_SIGNAL, _>::new(&mut asked),
            )
        }?;
        Ok(())
    }
}
