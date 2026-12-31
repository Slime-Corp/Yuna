//! `wp_viewporter`, a protocol module in Yuna's own shape
//! ([the rules](../../../../docs/rules/protocol-modules.md)): the viewport of each surface, which part
//! of its buffer it shows and how large it is.
//!
//! A viewport is double-buffered: what a request writes applies with the surface's next commit. Its
//! values are checked as they come, its source's size as a commit is asked ([`Viewporter::pre_commit`]),
//! and that its source lies in the buffer once a commit applied ([`Viewporter::check_applied`]): only
//! then is the buffer known.

use std::collections::HashMap;

use yuna_surfaces::{Buffered, UpdateNumber};
use yuna_wayland::viewporter::{
    ViewportError, ViewportRequest, ViewporterError, ViewporterRequest,
};
use yuna_wayland::{ObjectHandle, ObjectId, ProtocolError};

/// What this module reads of the core.
pub(crate) trait ViewporterView {
    /// The number of the commit that will take what `surface`'s requests write now; none once the
    /// surface goes.
    fn next_commit(&self, surface: &ObjectId) -> Option<UpdateNumber>;
}

/// The part of its buffer that a surface shows, in surface units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Source {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Source {
    fn is_within(&self, width: f64, height: f64) -> bool {
        self.x + self.width <= width && self.y + self.height <= height
    }

    fn has_whole_size(&self) -> bool {
        self.width.fract() == 0.0 && self.height.fract() == 0.0
    }
}

/// How a surface shows its buffer: whole and at its own size where nothing is set.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Viewport {
    pub source: Option<Source>,
    /// The surface's size, in the units of its client.
    pub destination: Option<(i32, i32)>,
}

/// What the module keeps of a surface, from its first viewport until the surface goes.
#[derive(Debug, Default)]
struct Record {
    /// Its `wp_viewport`, while it has one.
    object: Option<ObjectId>,
    state: Buffered<Viewport>,
}

/// The viewports of every client.
#[derive(Debug, Default)]
pub(crate) struct Viewporter {
    by_surface: HashMap<ObjectId, Record>,
    /// The surface of each `wp_viewport`, that may have gone before it.
    surface_of: HashMap<ObjectId, ObjectId>,
}

impl Viewporter {
    /// A protocol error, if the request is one.
    pub(crate) fn handle_request(
        &mut self,
        object: &ObjectHandle,
        request: ViewporterRequest,
    ) -> Option<ProtocolError> {
        let ViewporterRequest::GetViewport { id, surface } = request else {
            return None;
        };
        let record = self.by_surface.entry(surface.clone()).or_default();
        if record.object.is_some() {
            return Some(
                ViewporterError::ViewportExists
                    .on(object.id().clone(), "the surface has a viewport already"),
            );
        }
        record.object = Some(id.id().clone());
        self.surface_of.insert(id.id().clone(), surface);
        None
    }

    /// A protocol error, if the request is one.
    pub(crate) fn handle_viewport_request(
        &mut self,
        view: &impl ViewporterView,
        object: &ObjectHandle,
        request: ViewportRequest,
    ) -> Option<ProtocolError> {
        let error = |error: ViewportError, why| Some(error.on(object.id().clone(), why));
        match request {
            // `object_destroyed` follows at once.
            ViewportRequest::Destroy => return None,
            ViewportRequest::SetSource {
                x,
                y,
                width,
                height,
            } => {
                let unset = [x, y, width, height] == [-1.0; 4];
                if !unset && (x < 0.0 || y < 0.0 || width <= 0.0 || height <= 0.0) {
                    return error(
                        ViewportError::BadValue,
                        "a source needs a size above 0 and a corner that is not negative",
                    );
                }
            }
            ViewportRequest::SetDestination { width, height } => {
                let unset = (width, height) == (-1, -1);
                if !unset && (width <= 0 || height <= 0) {
                    return error(
                        ViewportError::BadValue,
                        "a destination needs a size above 0",
                    );
                }
            }
        }
        // A second viewport of a surface has none: its client is being ended for it.
        let surface = self.surface_of.get(object.id())?;
        let Some(record) = self.by_surface.get_mut(surface) else {
            return error(ViewportError::NoSurface, "the surface was destroyed");
        };
        let pending = record.state.pending_mut();
        match request {
            ViewportRequest::Destroy => {}
            ViewportRequest::SetSource {
                x,
                y,
                width,
                height,
            } => {
                pending.source = (width > 0.0).then_some(Source {
                    x,
                    y,
                    width,
                    height,
                });
            }
            ViewportRequest::SetDestination { width, height } => {
                pending.destination = (width > 0).then_some((width, height));
            }
        }
        if let Some(commit) = view.next_commit(surface) {
            record.state.commit(commit);
        }
        None
    }

    /// A `wp_viewport` went, by request or with its client: its surface has none from its next commit
    /// on.
    pub(crate) fn object_destroyed(&mut self, view: &impl ViewporterView, object: &ObjectId) {
        let Some(surface) = self.surface_of.remove(object) else {
            return;
        };
        if let Some(record) = self.by_surface.get_mut(&surface) {
            record.object = None;
            *record.state.pending_mut() = Viewport::default();
            if let Some(commit) = view.next_commit(&surface) {
                record.state.commit(commit);
            }
        }
    }

    /// What `surface`'s requests wrote, for its next commit.
    pub(crate) fn pending(&self, surface: &ObjectId) -> Viewport {
        let record = self.by_surface.get(surface);
        record.map_or_else(Viewport::default, |record| *record.state.pending())
    }

    /// The client of `surface` asks for a commit: a protocol error, if it is one.
    pub(crate) fn pre_commit(&self, surface: &ObjectId) -> Option<ProtocolError> {
        let record = self.by_surface.get(surface)?;
        let pending = record.state.pending();
        if pending.destination.is_some() || pending.source?.has_whole_size() {
            return None;
        }
        Some(ViewportError::BadSize.on(
            record.object.clone()?,
            "without a destination, a source needs a whole size",
        ))
    }

    /// The state of `surface` applied through its commit `commit`, asked only for a surface that has
    /// had a viewport: how it shows its buffer now. None for the others.
    pub(crate) fn surface_applied(
        &mut self,
        surface: &ObjectId,
        commit: impl FnOnce() -> UpdateNumber,
    ) -> Option<Viewport> {
        let record = self.by_surface.get_mut(surface)?;
        record.state.apply_through(commit());
        Some(*record.state.current())
    }

    /// A commit of `surface` applied, and its buffer was taken: a protocol error, if the source is out
    /// of it. `buffer` gives the buffer's size in surface units, `None` without a buffer; it is asked
    /// only for a surface with a source.
    pub(crate) fn check_applied(
        &self,
        surface: &ObjectId,
        buffer: impl FnOnce() -> Option<(f64, f64)>,
    ) -> Option<ProtocolError> {
        let record = self.by_surface.get(surface)?;
        let source = record.state.current().source?;
        let object = record.object.as_ref()?;
        let (width, height) = buffer()?;
        (!source.is_within(width, height)).then(|| {
            ViewportError::OutOfBuffer.on(object.clone(), "the source reaches out of the buffer")
        })
    }

    pub(crate) fn surface_destroyed(&mut self, surface: &ObjectId) {
        self.by_surface.remove(surface);
    }

    /// How many surfaces and objects it keeps a record of.
    pub(crate) fn records(&self) -> (usize, usize) {
        (self.by_surface.len(), self.surface_of.len())
    }
}

#[cfg(test)]
mod tests;
