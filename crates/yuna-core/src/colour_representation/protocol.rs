//! `color-representation-v1`, a protocol module in Yuna's own shape
//! ([the rules](../../../../docs/rules/protocol-modules.md)): what each surface's client says of how the
//! codes of its buffers stand for colours.
//!
//! It is double-buffered: what a request writes applies with the surface's next commit. Its values are
//! checked as they come, and that they go with the format of the buffer as a commit is asked
//! ([`ColourRepresentation::pre_commit`]).

use rustc_hash::FxHashMap;
use yuna_colour::video::{ChromaSite, Matrix, Range, VideoCoding};
use yuna_surfaces::{Buffered, UpdateNumber};
use yuna_wayland::colour_representation::{
    ManagerError, ManagerEvent, ManagerRequest, RepresentationError, RepresentationRequest,
};
use yuna_wayland::{ObjectHandle, ObjectId, ProtocolError};

/// The one alpha mode offered, which holds where none is set: the colours are multiplied by the alpha
/// as they are encoded.
const PREMULTIPLIED_ELECTRICAL: u32 = 0;

/// What codes stand for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Codes {
    /// Red, green and blue as they are.
    Colours,
    /// Luma and chroma.
    Video(Matrix, Range),
}

/// The coefficients and ranges offered, each with its numbers on the wire: those of KWin, which programs
/// are tried against.
const OFFERED: [((u32, u32), Codes); 7] = {
    const FULL: u32 = 1;
    const LIMITED: u32 = 2;
    [
        ((1, FULL), Codes::Colours),
        ((4, LIMITED), Codes::Video(Matrix::Bt601, Range::Limited)),
        ((4, FULL), Codes::Video(Matrix::Bt601, Range::Full)),
        ((2, LIMITED), Codes::Video(Matrix::Bt709, Range::Limited)),
        ((2, FULL), Codes::Video(Matrix::Bt709, Range::Full)),
        ((6, LIMITED), Codes::Video(Matrix::Bt2020, Range::Limited)),
        ((6, FULL), Codes::Video(Matrix::Bt2020, Range::Full)),
    ]
};

/// What a client that binds the manager is told.
pub(crate) fn offer() -> impl Iterator<Item = ManagerEvent> {
    let pairs =
        OFFERED.map(
            |((coefficients, range), _)| ManagerEvent::SupportedCoefficientsAndRange {
                coefficients,
                range,
            },
        );
    std::iter::once(ManagerEvent::SupportedAlphaMode(PREMULTIPLIED_ELECTRICAL))
        .chain(pairs)
        .chain([ManagerEvent::Done])
}

/// What a surface's buffer holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Contents {
    /// It has no buffer.
    Nothing,
    /// Red, green and blue.
    Colours,
    /// Luma and chroma.
    Video,
}

/// What this module reads of the core.
pub(crate) trait RepresentationView {
    /// The number of the commit that will take what `surface`'s requests write now; none once the
    /// surface goes.
    fn next_commit(&self, surface: &ObjectId) -> Option<UpdateNumber>;
}

/// What a client says of its surface.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Said {
    codes: Option<Codes>,
    site: Option<ChromaSite>,
}

impl Said {
    fn goes_with(&self, contents: Contents) -> bool {
        match contents {
            Contents::Nothing => true,
            Contents::Colours => {
                self.site.is_none() && !matches!(self.codes, Some(Codes::Video(..)))
            }
            Contents::Video => self.codes != Some(Codes::Colours),
        }
    }
}

/// What the module keeps of a surface, from its first object until the surface goes.
#[derive(Debug, Default)]
struct Record {
    /// Its `wp_color_representation_surface_v1`, while it has one.
    object: Option<ObjectId>,
    said: Buffered<Said>,
    /// The last commit whose contents are known, and these.
    contents: Option<(UpdateNumber, Contents)>,
}

impl Record {
    /// What its last commit applied says of its picture.
    fn coding(&self) -> VideoCoding {
        let said = self.said.current();
        VideoCoding {
            codes: match said.codes {
                Some(Codes::Video(matrix, range)) => Some((matrix, range)),
                Some(Codes::Colours) | None => None,
            },
            site: said.site,
        }
    }
}

/// What every client says of its surfaces.
#[derive(Debug, Default)]
pub(crate) struct ColourRepresentation {
    by_surface: FxHashMap<ObjectId, Record>,
    /// The surface of each `wp_color_representation_surface_v1`, that may have gone before it.
    surface_of: FxHashMap<ObjectId, ObjectId>,
}

impl ColourRepresentation {
    /// A protocol error, if the request is one.
    pub(crate) fn handle_manager_request(
        &mut self,
        object: &ObjectHandle,
        request: ManagerRequest,
    ) -> Option<ProtocolError> {
        let ManagerRequest::GetSurface { id, surface } = request else {
            return None;
        };
        let record = self.by_surface.entry(surface.clone()).or_default();
        if record.object.is_some() {
            return Some(ManagerError::SurfaceExists.on(
                object.id().clone(),
                "the surface has a colour representation already",
            ));
        }
        record.object = Some(id.id().clone());
        self.surface_of.insert(id.id().clone(), surface);
        None
    }

    /// A protocol error, if the request is one.
    pub(crate) fn handle_request(
        &mut self,
        view: &impl RepresentationView,
        object: &ObjectHandle,
        request: RepresentationRequest,
    ) -> Option<ProtocolError> {
        let error = |error: RepresentationError, why| Some(error.on(object.id().clone(), why));
        // `object_destroyed` follows at once.
        if request == RepresentationRequest::Destroy {
            return None;
        }
        // A second object of a surface has none: its client is being ended for it.
        let surface = self.surface_of.get(object.id())?;
        let Some(record) = self.by_surface.get_mut(surface) else {
            return error(RepresentationError::Inert, "the surface was destroyed");
        };
        match request {
            RepresentationRequest::Destroy => {}
            // The one that holds already.
            RepresentationRequest::SetAlphaMode(PREMULTIPLIED_ELECTRICAL) => return None,
            RepresentationRequest::SetAlphaMode(_) => {
                return error(
                    RepresentationError::AlphaMode,
                    "the alpha mode is not offered",
                );
            }
            RepresentationRequest::SetCoefficientsAndRange {
                coefficients,
                range,
            } => {
                let asked = |&&(numbers, _): &&(_, Codes)| numbers == (coefficients, range);
                let Some(&(_, codes)) = OFFERED.iter().find(asked) else {
                    return error(
                        RepresentationError::Coefficients,
                        "the coefficients are not offered with this range",
                    );
                };
                record.said.pending_mut().codes = Some(codes);
            }
            RepresentationRequest::SetChromaLocation(location) => {
                // H.273's numbers, plus 1.
                let number = location.checked_sub(1);
                let site = number.and_then(|number| ChromaSite::ALL.get(number as usize));
                let Some(&site) = site else {
                    return error(
                        RepresentationError::ChromaLocation,
                        "no such location of the chroma",
                    );
                };
                record.said.pending_mut().site = Some(site);
            }
        }
        if let Some(commit) = view.next_commit(surface) {
            record.said.commit(commit);
        }
        None
    }

    /// A `wp_color_representation_surface_v1` went, by request or with its client: its surface's client says
    /// nothing from its next commit on.
    pub(crate) fn object_destroyed(&mut self, view: &impl RepresentationView, object: &ObjectId) {
        let Some(surface) = self.surface_of.remove(object) else {
            return;
        };
        if let Some(record) = self.by_surface.get_mut(&surface) {
            record.object = None;
            *record.said.pending_mut() = Said::default();
            if let Some(commit) = view.next_commit(&surface) {
                record.said.commit(commit);
            }
        }
    }

    /// The client of `surface` asks for the commit `commit`, which leaves `attached` in it, or what was there
    /// if none: a protocol error, if what it says does not go with it. Both are asked only for a surface that
    /// has had an object.
    ///
    /// What was there is known from the surface's last commit alone. With one between, no client is ended
    /// for it: a window's commit takes what its synchronised subsurface attached and did not commit yet.
    /// What was there before the first object is not looked for either: a commit of it may wait.
    pub(crate) fn pre_commit(
        &mut self,
        surface: &ObjectId,
        commit: impl FnOnce() -> UpdateNumber,
        attached: impl FnOnce() -> Option<Contents>,
    ) -> Option<ProtocolError> {
        let record = self.by_surface.get_mut(surface)?;
        let commit = commit();
        let last = record
            .contents
            .filter(|(last, _)| last.0 + 1 == commit.0)
            .map(|(_, contents)| contents);
        let contents = attached().or(last);
        record.contents = contents.map(|contents| (commit, contents));
        if record.said.pending().goes_with(contents?) {
            return None;
        }
        Some(RepresentationError::PixelFormat.on(
            record.object.clone()?,
            "what is set does not go with the buffer's format",
        ))
    }

    /// The state of `surface` applied through its commit `commit`, asked only for a surface that has
    /// had an object: what its client says of its picture now. None for the others.
    pub(crate) fn surface_applied(
        &mut self,
        surface: &ObjectId,
        commit: impl FnOnce() -> UpdateNumber,
    ) -> Option<VideoCoding> {
        let record = self.by_surface.get_mut(surface)?;
        record.said.apply_through(commit());
        Some(record.coding())
    }

    /// What the client of `surface` says of the picture that it shows. For the check of the scene.
    pub(crate) fn applied(&self, surface: &ObjectId) -> VideoCoding {
        let record = self.by_surface.get(surface);
        record.map(Record::coding).unwrap_or_default()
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
