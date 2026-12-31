//! `wp_linux_drm_syncobj_v1`, a protocol module in Yuna's own shape
//! ([the rules](../../../../docs/rules/protocol-modules.md)): the points that clients give with their
//! buffers, on timelines of theirs.
//!
//! A buffer comes with two points: its client reaches the first once the buffer is drawn, Yuna the second
//! once it no longer reads it. Both belong to the commit that attaches the buffer, and to no other. The
//! first is waited for as the commit is asked ([`ExplicitSync::pre_commit`]). The second is a [`Release`],
//! held by whoever may still read the buffer: the commit while it waits, then the surface while it shows
//! it, and each frame that reads it. Once nobody holds it, whatever became of the commit, its point is
//! handed out to be reached ([`ExplicitSync::take_given_back`]).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt;
use std::rc::Rc;

use rustc_hash::FxHashMap;
use yuna_surfaces::UpdateNumber;
use yuna_wayland::drm_syncobj::{
    ManagerError, PointKind, SyncobjSurfaceError, SyncobjSurfaceRequest,
};
use yuna_wayland::{ObjectHandle, ObjectId, ProtocolError};

/// A place on a timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Point<T> {
    pub timeline: T,
    pub value: u64,
}

/// What a commit does to its surface's buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Attached {
    /// Nothing.
    Nothing,
    /// It takes it off.
    Removed,
    /// A buffer that carries points.
    Dmabuf,
    /// Another kind of buffer.
    Other,
}

/// The commit that a client asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Asked {
    pub number: UpdateNumber,
    /// For a synchronised subsurface, the surface above it whose commit takes this one, and which: the
    /// nearest that is not synchronised itself. None once a commit took it.
    pub taken_by: Option<(ObjectId, UpdateNumber)>,
}

/// The points to reach, of the buffers that nobody reads any more.
type GivenBack<T> = Rc<RefCell<Vec<Point<T>>>>;

/// A buffer's release point: dropped, it is to be reached.
pub(crate) struct Release<T> {
    point: Option<Point<T>>,
    given_back: GivenBack<T>,
}

impl<T> Drop for Release<T> {
    fn drop(&mut self) {
        self.given_back.borrow_mut().extend(self.point.take());
    }
}

impl<T: fmt::Debug> fmt::Debug for Release<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Release").field(&self.point).finish()
    }
}

/// The release point of the buffer that a commit attaches; none if it carries no points.
type Held<T> = Option<Rc<Release<T>>>;

/// What the module keeps of a surface, from its first object until the surface goes.
#[derive(Debug)]
struct Record<T> {
    /// Its `wp_linux_drm_syncobj_surface_v1`, while it has one.
    object: Option<ObjectId>,
    /// The points given since the last commit.
    acquire: Option<Point<T>>,
    release: Option<Point<T>>,
    /// What each commit not applied yet attaches, the oldest first: of the commits that change the
    /// buffer alone, and that can still show it.
    waiting: VecDeque<(Asked, Held<T>)>,
    /// That of the buffer shown.
    shown: Held<T>,
}

impl<T> Default for Record<T> {
    fn default() -> Self {
        Record {
            object: None,
            acquire: None,
            release: None,
            waiting: VecDeque::new(),
            shown: None,
        }
    }
}

impl<T> Record<T> {
    /// Every commit asked is on its way to show.
    fn taken(&mut self) {
        for (commit, _) in &mut self.waiting {
            commit.taken_by = None;
        }
    }
}

/// The points of every client, on timelines `T`.
#[derive(Debug)]
pub(crate) struct ExplicitSync<T> {
    by_surface: FxHashMap<ObjectId, Record<T>>,
    /// The surface of each `wp_linux_drm_syncobj_surface_v1`, that may have gone before it.
    surface_of: FxHashMap<ObjectId, ObjectId>,
    /// Each `wp_linux_drm_syncobj_timeline_v1`'s.
    timelines: FxHashMap<ObjectId, T>,
    given_back: GivenBack<T>,
}

impl<T> Default for ExplicitSync<T> {
    fn default() -> Self {
        ExplicitSync {
            by_surface: FxHashMap::default(),
            surface_of: FxHashMap::default(),
            timelines: FxHashMap::default(),
            given_back: GivenBack::default(),
        }
    }
}

impl<T: Clone + PartialEq> ExplicitSync<T> {
    /// A client asks `manager` for `object`, that gives the points of `surface`'s buffers: a protocol
    /// error, if there is one already.
    pub(crate) fn surface_object_created(
        &mut self,
        manager: &ObjectHandle,
        object: &ObjectId,
        surface: ObjectId,
    ) -> Option<ProtocolError> {
        let record = self.by_surface.entry(surface.clone()).or_default();
        if record.object.is_some() {
            return Some(ManagerError::SurfaceExists.on(
                manager.id().clone(),
                "the surface has a synchronisation object already",
            ));
        }
        record.object = Some(object.clone());
        self.surface_of.insert(object.clone(), surface);
        None
    }

    /// `object` names `timeline`, a client's.
    pub(crate) fn timeline_created(&mut self, object: ObjectId, timeline: T) {
        self.timelines.insert(object, timeline);
    }

    /// The client destroyed `object`, or left: the points given on its timeline stand.
    pub(crate) fn timeline_destroyed(&mut self, object: &ObjectId) {
        self.timelines.remove(object);
    }

    /// A protocol error, if the request is one.
    pub(crate) fn handle_surface_request(
        &mut self,
        object: &ObjectHandle,
        request: SyncobjSurfaceRequest,
    ) -> Option<ProtocolError> {
        let SyncobjSurfaceRequest::SetPoint {
            kind,
            timeline,
            point,
        } = request
        else {
            // `surface_object_destroyed` follows at once.
            return None;
        };
        // A second object of a surface has none: its client is being ended for it.
        let surface = self.surface_of.get(object.id())?;
        let Some(record) = self.by_surface.get_mut(surface) else {
            return Some(
                SyncobjSurfaceError::NoSurface.on(object.id().clone(), "the surface was destroyed"),
            );
        };
        // One not taken ends its client, before it asks anything of it.
        let timeline = self.timelines.get(&timeline)?.clone();
        let point = Some(Point {
            timeline,
            value: point,
        });
        match kind {
            PointKind::Acquire => record.acquire = point,
            PointKind::Release => record.release = point,
        }
        None
    }

    /// The `wp_linux_drm_syncobj_surface_v1` `object` went, by request or with its client: the points it
    /// gave since the last commit go with it, those committed stand.
    pub(crate) fn surface_object_destroyed(&mut self, object: &ObjectId) {
        let Some(surface) = self.surface_of.remove(object) else {
            return;
        };
        if let Some(record) = self.by_surface.get_mut(&surface) {
            record.object = None;
            record.acquire = None;
            record.release = None;
        }
    }

    /// The client of `surface` asks for `commit`, asked only for a surface that has had an object, and which
    /// does `attached` to its buffer: the point to wait for, none if the buffer carries none; or a protocol
    /// error.
    pub(crate) fn pre_commit(
        &mut self,
        surface: &ObjectId,
        attached: Attached,
        commit: impl FnOnce() -> Asked,
    ) -> Result<Option<Point<T>>, ProtocolError> {
        let Some(record) = self.by_surface.get_mut(surface) else {
            return Ok(None);
        };
        let mut commit = commit();
        if commit.taken_by.is_none() {
            // This commit takes what waited for one above, and shows it.
            record.taken();
        }
        let points = (record.acquire.take(), record.release.take());
        // A window's commit takes what its synchronised subsurface attached and did not commit yet
        // (`docs/debt.md`): the points are that buffer's, shown already.
        let taken_early = attached == Attached::Nothing
            && commit.taken_by.is_some()
            && points.0.is_some()
            && points.1.is_some();
        let attached = if taken_early {
            // It shows: the next commit does not replace it.
            commit.taken_by = None;
            Attached::Dmabuf
        } else {
            attached
        };
        let points = match &record.object {
            Some(object) => {
                checked(points, attached).map_err(|(error, why)| error.on(object.clone(), why))?
            }
            None => None,
        };
        if attached == Attached::Nothing {
            return Ok(None);
        }
        let (acquire, release) = points.unzip();
        let held = release.map(|point| {
            Rc::new(Release {
                point: Some(point),
                given_back: Rc::clone(&self.given_back),
            })
        });
        // A synchronised subsurface's image that no commit above has taken never shows.
        let is_replaced = |(before, _): &mut (Asked, Held<T>)| {
            commit.taken_by.is_some() && before.taken_by == commit.taken_by
        };
        record.waiting.pop_back_if(is_replaced);
        record.waiting.push_back((commit, held));
        Ok(acquire.filter(|_| !taken_early))
    }

    /// A commit of a surface above `surface` takes what `surface` committed, before the one named in
    /// [`Asked::taken_by`]: it is to show, whatever `surface` commits next.
    pub(crate) fn taken_from_above(&mut self, surface: &ObjectId) {
        if let Some(record) = self.by_surface.get_mut(surface) {
            record.taken();
        }
    }

    /// Whether it keeps a record of no surface.
    pub(crate) fn has_no_surface(&self) -> bool {
        self.by_surface.is_empty()
    }

    /// The state of `surface` applied through its commit `commit`, asked only for a surface that has had
    /// an object: the buffers shown before, and those that never were, are held by the surface no more.
    pub(crate) fn surface_applied(
        &mut self,
        surface: &ObjectId,
        commit: impl FnOnce() -> UpdateNumber,
    ) {
        let Some(record) = self.by_surface.get_mut(surface) else {
            return;
        };
        if record.waiting.is_empty() {
            return;
        }
        let commit = commit();
        while let Some((_, held)) = record.waiting.pop_front_if(|(of, _)| of.number <= commit) {
            record.shown = held;
        }
    }

    /// Holds the release point of the buffer that `surface` shows, if it has one.
    pub(crate) fn hold_shown(&self, surface: &ObjectId) -> Held<T> {
        self.by_surface.get(surface)?.shown.clone()
    }

    /// `surface` is destroyed: none of its commits applies any more.
    pub(crate) fn surface_destroyed(&mut self, surface: &ObjectId) {
        self.by_surface.remove(surface);
    }

    /// The points to reach now, of the buffers that nobody holds any more.
    pub(crate) fn take_given_back(&self) -> Vec<Point<T>> {
        std::mem::take(&mut self.given_back.borrow_mut())
    }

    /// How many surfaces, objects of theirs and timelines it keeps a record of.
    pub(crate) fn records(&self) -> (usize, usize, usize) {
        let surfaces = self.by_surface.len();
        (surfaces, self.surface_of.len(), self.timelines.len())
    }
}

/// The two points that a commit that does `attached` gives, the acquire point first: both with a new
/// buffer, none without; or why they are an error.
#[expect(
    clippy::type_complexity,
    reason = "two points and an error, named nowhere else"
)]
fn checked<T: PartialEq>(
    points: (Option<Point<T>>, Option<Point<T>>),
    attached: Attached,
) -> Result<Option<(Point<T>, Point<T>)>, (SyncobjSurfaceError, &'static str)> {
    if matches!(attached, Attached::Nothing | Attached::Removed) {
        return match points {
            (None, None) => Ok(None),
            _ => Err((
                SyncobjSurfaceError::NoBuffer,
                "a point was given with no buffer",
            )),
        };
    }
    let (acquire, release) = match points {
        (Some(acquire), Some(release)) => (acquire, release),
        (None, _) => {
            return Err((
                SyncobjSurfaceError::NoAcquirePoint,
                "a buffer was given with no acquire point",
            ));
        }
        (_, None) => {
            return Err((
                SyncobjSurfaceError::NoReleasePoint,
                "a buffer was given with no release point",
            ));
        }
    };
    if attached == Attached::Other {
        return Err((
            SyncobjSurfaceError::UnsupportedBuffer,
            "points were given with a buffer that is no dmabuf",
        ));
    }
    if acquire.timeline == release.timeline && release.value <= acquire.value {
        return Err((
            SyncobjSurfaceError::ConflictingPoints,
            "the release point is not after the acquire point",
        ));
    }
    Ok(Some((acquire, release)))
}

#[cfg(test)]
mod tests;
