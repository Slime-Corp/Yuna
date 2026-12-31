//! `color-management-v1`, a protocol module in Yuna's own shape
//! ([the rules](../../../../docs/rules/protocol-modules.md)): what each output announces, what each
//! surface declares, and the descriptions that clients make or are given.
//!
//! A description belongs to its object: once that goes, only the surfaces that use it keep what it
//! describes. An object of an output or a surface that went stays, inert, until its client destroys it.

use std::sync::Arc;

use rustc_hash::FxHashMap;
use yuna_colour::description::{
    Chromaticities, Description, Luminances, NamedPrimaries, Params, ParamsError, TransferFunction,
    sdr_description,
};
use yuna_surfaces::{Buffered, UpdateNumber};
use yuna_types::OutputId;
use yuna_wayland::colour::{
    Cause, CreatorError, CreatorRequest, DescriptionError, DescriptionEvent, DescriptionInterface,
    DescriptionRequest, Feature, FeedbackError, FeedbackRequest, InformationEvent, ManagerError,
    ManagerEvent, ManagerRequest, ObjectKind, OutputRequest, PERCEPTUAL_INTENT, SurfaceError,
    SurfaceRequest,
};
use yuna_wayland::{NewObject, ObjectHandle, ObjectId, ProtocolError};

/// An image description record: a description and its identity, which no other record ever
/// has, so that clients can tell copies apart from new ones.
#[derive(Debug, PartialEq, Eq)]
pub struct Record {
    /// Never 0, never reused.
    pub identity: u64,
    /// What it describes.
    pub description: Description,
}

/// What this module reads of the core.
pub(crate) trait ColourView {
    /// The output that a client's `wl_output` tells of; none once Yuna removed it.
    fn output_of(&self, output: &ObjectId) -> Option<OutputId>;

    /// What `output` announces, while Yuna has it.
    fn output_record(&self, output: OutputId) -> Option<Arc<Record>>;

    /// The output whose colours `surface` had best use.
    fn preferred_output(&self, surface: &ObjectId) -> Preferred;

    /// The number of the commit that will take what `surface`'s requests write now; none once the
    /// surface goes.
    fn next_commit(&self, surface: &ObjectId) -> Option<UpdateNumber>;
}

/// The colours that a surface had best use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Preferred {
    /// An output's.
    Output(Arc<Record>),
    /// The seat has no output.
    NoOutput,
    /// The surface is gone.
    NoSurface,
}

/// What a request changes, for the core to apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ColourChange {
    /// Ends the client.
    PostError(ProtocolError),
    /// Tells a new `wp_image_description_v1` what became of it.
    Tell {
        description: ObjectId,
        event: DescriptionEvent,
    },
}

/// What the module keeps of a surface: the description its client set, if any, double-buffered, and
/// whether it has a `wp_color_management_surface_v1`, of which at most one may live. Made by
/// `get_surface`, dropped with the surface. The intent is always perceptual, the one Yuna lists.
#[derive(Debug, Default)]
struct ColourSurface {
    description: Buffered<Option<Arc<Record>>>,
    has_object: bool,
}

/// A `wp_color_management_surface_feedback_v1`.
#[derive(Debug)]
struct Feedback {
    surface: ObjectId,
    /// The identity it was last told, or would have been when it was made.
    told: u64,
}

/// A `wp_image_description_v1`.
#[derive(Debug)]
enum ImageDescription {
    Ready {
        record: Arc<Record>,
        /// Whether `get_information` is allowed: for an output's or a preferred description,
        /// not for one a client made.
        information: bool,
    },
    Failed,
}

/// The colours that outputs announce and surfaces declare: every client's objects, by object, and what
/// each surface declared. Bounded by the objects and the surfaces alive.
#[derive(Debug, Default)]
pub(crate) struct Colour {
    /// How many records were made: the last one's identity.
    records: u64,
    /// The output of each `wp_color_management_output_v1`; none when it was gone already.
    outputs: FxHashMap<ObjectId, Option<OutputId>>,
    feedbacks: FxHashMap<ObjectId, Feedback>,
    creators: FxHashMap<ObjectId, Params>,
    descriptions: FxHashMap<ObjectId, ImageDescription>,
    /// The surface of each `wp_color_management_surface_v1`.
    surface_objects: FxHashMap<ObjectId, ObjectId>,
    surfaces: FxHashMap<ObjectId, ColourSurface>,
    /// The SDR record of surfaces whose seat has no output, made when first needed.
    sdr: Option<Arc<Record>>,
    /// The information asked during the dispatch, told after it.
    pending_information: Vec<(ObjectId, Arc<Record>)>,
}

/// What a client that binds the manager at `version` is told that Yuna offers.
pub(crate) fn offer(version: u32) -> impl Iterator<Item = ManagerEvent> {
    let features = [
        Feature::Parametric,
        Feature::SetPrimaries,
        Feature::SetLuminances,
        Feature::SetMasteringDisplayPrimaries,
    ];
    let curves = TransferFunction::ALL.into_iter();
    let curves = curves.filter(move |curve| version >= curve.since());
    std::iter::once(ManagerEvent::SupportedIntent(PERCEPTUAL_INTENT))
        .chain(features.map(ManagerEvent::SupportedFeature))
        .chain(curves.map(|curve| ManagerEvent::SupportedTransferFunction(curve.wire())))
        .chain(NamedPrimaries::ALL.map(|named| ManagerEvent::SupportedPrimaries(named.wire())))
        .chain([ManagerEvent::Done])
}

/// Everything that `description` holds, as a client that asks for its information is told it.
pub(crate) fn information(description: &Description) -> Vec<InformationEvent> {
    let Luminances {
        min,
        max,
        reference,
    } = description.luminances;
    let (target_min, target_max) = description.target_luminance;
    let named = description.named_primaries;
    let max_cll = description.max_cll.map(InformationEvent::TargetMaxCll);
    let max_fall = description.max_fall.map(InformationEvent::TargetMaxFall);
    [InformationEvent::Primaries(description.primaries.values())]
        .into_iter()
        .chain(named.map(|named| InformationEvent::NamedPrimaries(named.wire())))
        .chain([
            InformationEvent::TransferFunction(description.transfer_function.wire()),
            InformationEvent::Luminances {
                min,
                max,
                reference,
            },
            InformationEvent::TargetPrimaries(description.target_primaries.values()),
            InformationEvent::TargetLuminance {
                min: target_min,
                max: target_max,
            },
        ])
        .chain(max_cll)
        .chain(max_fall)
        .chain([InformationEvent::Done])
        .collect()
}

impl Colour {
    /// A new record of `description`, with an identity never used before.
    pub(crate) fn record(&mut self, description: Description) -> Arc<Record> {
        // Never 0, which is invalid in the protocol.
        self.records += 1;
        Arc::new(Record {
            identity: self.records,
            description,
        })
    }

    /// What `surface` is told to prefer; none once it is gone.
    fn preferred(&mut self, view: &impl ColourView, surface: &ObjectId) -> Option<Arc<Record>> {
        match view.preferred_output(surface) {
            Preferred::Output(record) => Some(record),
            Preferred::NoSurface => None,
            Preferred::NoOutput => {
                if self.sdr.is_none() {
                    self.sdr = Some(self.record(sdr_description()));
                }
                self.sdr.clone()
            }
        }
    }

    pub(crate) fn handle_manager_request(
        &mut self,
        view: &impl ColourView,
        object: &ObjectHandle,
        request: ManagerRequest,
    ) -> Option<ColourChange> {
        let refused = |error: ManagerError, message| {
            Some(ColourChange::PostError(
                error.on(object.id().clone(), message),
            ))
        };
        match request {
            ManagerRequest::Destroy => None,
            ManagerRequest::GetOutput { id, output } => {
                // Inert from the start when the output is gone already.
                let output = view.output_of(&output);
                self.outputs.insert(id.id().clone(), output);
                None
            }
            ManagerRequest::GetSurface { id, surface } => {
                let record = self.surfaces.entry(surface.clone()).or_default();
                if std::mem::replace(&mut record.has_object, true) {
                    return refused(
                        ManagerError::SurfaceExists,
                        "the surface has a colour management surface already",
                    );
                }
                self.surface_objects.insert(id.id().clone(), surface);
                None
            }
            ManagerRequest::GetSurfaceFeedback { id, surface } => {
                // What it would be told first: a change from it is what it is told later.
                let told = self.preferred(view, &surface);
                let told = told.map_or(0, |record| record.identity);
                let feedback = Feedback { surface, told };
                self.feedbacks.insert(id.id().clone(), feedback);
                None
            }
            ManagerRequest::CreateParametricCreator { id } => {
                self.creators.insert(id.id().clone(), Params::default());
                None
            }
            ManagerRequest::CreateIccCreator => refused(
                ManagerError::UnsupportedFeature,
                "Yuna does not take ICC profiles",
            ),
            ManagerRequest::CreateWindowsScrgb | ManagerRequest::CreateWindowsBt2100 => refused(
                ManagerError::UnsupportedFeature,
                "Yuna does not list Windows' descriptions",
            ),
            // Yuna makes no reference: one can only come from another protocol, which Yuna does not
            // offer.
            ManagerRequest::GetImageDescription { id } => {
                Some(self.failed(&id, Cause::Unsupported, "Yuna knows no reference"))
            }
        }
    }

    pub(crate) fn handle_output_request(
        &mut self,
        view: &impl ColourView,
        object: &ObjectHandle,
        request: OutputRequest,
    ) -> Option<ColourChange> {
        let OutputRequest::GetImageDescription { id } = request else {
            return None;
        };
        // Inert once Yuna removed the output, at once, not when its global goes.
        let output = self.outputs.get(object.id()).copied().flatten();
        Some(match output.and_then(|output| view.output_record(output)) {
            Some(record) => self.ready(&id, record, true),
            None => self.failed(&id, Cause::NoOutput, "the output is gone"),
        })
    }

    pub(crate) fn handle_surface_request(
        &mut self,
        view: &impl ColourView,
        object: &ObjectHandle,
        request: SurfaceRequest,
    ) -> Option<ColourChange> {
        let refused = |error: SurfaceError, message| {
            Some(ColourChange::PostError(
                error.on(object.id().clone(), message),
            ))
        };
        if request == SurfaceRequest::Destroy {
            return None;
        }
        let surface = self.surface_objects.get(object.id());
        let surface = surface.filter(|surface| self.surfaces.contains_key(surface));
        let Some(surface) = surface.cloned() else {
            return refused(SurfaceError::Inert, "the surface is gone");
        };
        let described = match request {
            SurfaceRequest::SetImageDescription {
                description,
                render_intent,
            } => {
                let Some(ImageDescription::Ready { record, .. }) =
                    self.descriptions.get(&description)
                else {
                    return refused(
                        SurfaceError::ImageDescription,
                        "the description is not ready",
                    );
                };
                if render_intent != PERCEPTUAL_INTENT {
                    return refused(
                        SurfaceError::RenderIntent,
                        "Yuna lists the perceptual intent alone",
                    );
                }
                Some(record.clone())
            }
            SurfaceRequest::UnsetImageDescription | SurfaceRequest::Destroy => None,
        };
        self.describe(view, &surface, described);
        None
    }

    /// `surface` has `described` for its description from its next commit on.
    fn describe(
        &mut self,
        view: &impl ColourView,
        surface: &ObjectId,
        described: Option<Arc<Record>>,
    ) {
        if let Some(record) = self.surfaces.get_mut(surface)
            && let Some(commit) = view.next_commit(surface)
        {
            *record.description.pending_mut() = described;
            record.description.commit(commit);
        }
    }

    pub(crate) fn handle_feedback_request(
        &mut self,
        view: &impl ColourView,
        object: &ObjectHandle,
        request: FeedbackRequest,
    ) -> Option<ColourChange> {
        let FeedbackRequest::GetPreferred { id } = request else {
            return None;
        };
        let surface = self.feedbacks.get(object.id());
        let surface = surface.map(|feedback| feedback.surface.clone());
        let record = surface.and_then(|surface| self.preferred(view, &surface));
        Some(match record {
            Some(record) => self.ready(&id, record, true),
            None => ColourChange::PostError(
                FeedbackError::Inert.on(object.id().clone(), "the surface is gone"),
            ),
        })
    }

    pub(crate) fn handle_creator_request(
        &mut self,
        object: &ObjectHandle,
        request: CreatorRequest,
    ) -> Option<ColourChange> {
        let params = self.creators.get_mut(object.id())?;
        let set = match request {
            CreatorRequest::Create { id } => match std::mem::take(params).create() {
                Ok(description) => {
                    let record = self.record(description);
                    return Some(self.ready(&id, record, false));
                }
                Err(error @ ParamsError::Unusable) => {
                    return Some(self.failed(&id, Cause::Unsupported, error.message()));
                }
                Err(error) => Err(error),
            },
            CreatorRequest::SetTransferFunction(tf) => {
                params.set_transfer_function(tf, object.version())
            }
            CreatorRequest::SetPowerCurve => Err(ParamsError::UnsupportedFeature),
            CreatorRequest::SetNamedPrimaries(primaries) => params.set_named_primaries(primaries),
            CreatorRequest::SetPrimaries(values) => {
                params.set_primaries(Chromaticities::from_values(values))
            }
            CreatorRequest::SetLuminances {
                min,
                max,
                reference,
            } => params.set_luminances(Luminances {
                min,
                max,
                reference,
            }),
            CreatorRequest::SetMasteringPrimaries(values) => {
                params.set_target_primaries(Chromaticities::from_values(values))
            }
            CreatorRequest::SetMasteringLuminance { min, max } => {
                params.set_target_luminance(min, max)
            }
            CreatorRequest::SetMaxCll(max_cll) => {
                params.set_max_cll(max_cll);
                Ok(())
            }
            CreatorRequest::SetMaxFall(max_fall) => {
                params.set_max_fall(max_fall);
                Ok(())
            }
        };
        let error = set.err()?;
        let code = match error {
            ParamsError::IncompleteSet => CreatorError::IncompleteSet,
            ParamsError::AlreadySet => CreatorError::AlreadySet,
            ParamsError::UnsupportedFeature => CreatorError::UnsupportedFeature,
            ParamsError::InvalidTf => CreatorError::InvalidTf,
            ParamsError::InvalidPrimariesNamed => CreatorError::InvalidPrimariesNamed,
            ParamsError::InvalidLuminance | ParamsError::Unusable => CreatorError::InvalidLuminance,
        };
        Some(ColourChange::PostError(
            code.on(object.id().clone(), error.message()),
        ))
    }

    pub(crate) fn handle_description_request(
        &mut self,
        object: &ObjectHandle,
        request: DescriptionRequest,
    ) -> Option<ColourChange> {
        let DescriptionRequest::GetInformation { id } = request else {
            return None;
        };
        let (error, message) = match self.descriptions.get(object.id()) {
            Some(ImageDescription::Ready {
                record,
                information: true,
            }) => {
                let asked = (id.id().clone(), record.clone());
                self.pending_information.push(asked);
                return None;
            }
            Some(ImageDescription::Ready { .. }) => (
                DescriptionError::NoInformation,
                "a client's own description gives no information",
            ),
            Some(ImageDescription::Failed) | None => {
                (DescriptionError::NotReady, "the description failed")
            }
        };
        Some(ColourChange::PostError(
            error.on(object.id().clone(), message),
        ))
    }

    /// An object of a client is destroyed, by request or as the client left.
    pub(crate) fn object_destroyed(
        &mut self,
        view: &impl ColourView,
        kind: ObjectKind,
        object: &ObjectId,
    ) {
        match kind {
            ObjectKind::Output => {
                self.outputs.remove(object);
            }
            ObjectKind::Feedback => {
                self.feedbacks.remove(object);
            }
            ObjectKind::Creator => {
                self.creators.remove(object);
            }
            ObjectKind::Description => {
                self.descriptions.remove(object);
            }
            ObjectKind::Surface => {
                let Some(surface) = self.surface_objects.remove(object) else {
                    return;
                };
                if let Some(record) = self.surfaces.get_mut(&surface) {
                    record.has_object = false;
                }
                self.describe(view, &surface, None);
            }
        }
    }

    /// The state of `surface` applied through its commit `commit`, asked only for a surface with a
    /// record, whose description applies with it.
    pub(crate) fn surface_applied(
        &mut self,
        surface: &ObjectId,
        commit: impl FnOnce() -> UpdateNumber,
    ) {
        if let Some(record) = self.surfaces.get_mut(surface) {
            record.description.apply_through(commit());
        }
    }

    /// `surface` is destroyed, and its record with it.
    pub(crate) fn surface_destroyed(&mut self, surface: &ObjectId) {
        self.surfaces.remove(surface);
    }

    /// What `surface` declared its colours to be, as its last commit applied made it current.
    pub(crate) fn declared(&self, surface: &ObjectId) -> Option<&Description> {
        let record = self.surfaces.get(surface)?.description.current().as_ref()?;
        Some(&record.description)
    }

    /// How many surfaces, and how many objects, it keeps a record of.
    pub(crate) fn records(&self) -> (usize, usize) {
        let objects = self.outputs.len()
            + self.feedbacks.len()
            + self.creators.len()
            + self.descriptions.len()
            + self.surface_objects.len();
        (self.surfaces.len(), objects)
    }

    /// The `wp_color_management_output_v1` of `output`, each to be told that its colours changed.
    pub(crate) fn objects_of(&self, output: OutputId) -> impl Iterator<Item = &ObjectId> {
        let objects = self.outputs.iter();
        objects.filter_map(move |(object, of)| (*of == Some(output)).then_some(object))
    }

    /// The feedback objects whose surface has other colours to prefer than they were told, each with
    /// the identity to tell it now. One whose surface is gone is told nothing.
    pub(crate) fn preferences_changed(&mut self, view: &impl ColourView) -> Vec<(ObjectId, u64)> {
        let mut changed = Vec::new();
        // Taken out, so that what they prefer can be asked.
        let mut feedbacks = std::mem::take(&mut self.feedbacks);
        for (object, feedback) in &mut feedbacks {
            if let Some(record) = self.preferred(view, &feedback.surface)
                && record.identity != feedback.told
            {
                feedback.told = record.identity;
                changed.push((object.clone(), record.identity));
            }
        }
        self.feedbacks = feedbacks;
        changed
    }

    /// Takes the information asked since it was last taken, each with the object to tell it.
    pub(crate) fn take_pending_information(&mut self) -> Vec<(ObjectId, Arc<Record>)> {
        std::mem::take(&mut self.pending_information)
    }

    /// Makes `new` a description of `record`, that can be used.
    fn ready(
        &mut self,
        new: &NewObject<DescriptionInterface>,
        record: Arc<Record>,
        information: bool,
    ) -> ColourChange {
        let identity = record.identity;
        let description = ImageDescription::Ready {
            record,
            information,
        };
        self.descriptions.insert(new.id().clone(), description);
        ColourChange::Tell {
            description: new.id().clone(),
            event: DescriptionEvent::Ready { identity },
        }
    }

    /// Makes `new` a description that nothing can use.
    fn failed(
        &mut self,
        new: &NewObject<DescriptionInterface>,
        cause: Cause,
        message: &'static str,
    ) -> ColourChange {
        let failed = ImageDescription::Failed;
        self.descriptions.insert(new.id().clone(), failed);
        ColourChange::Tell {
            description: new.id().clone(),
            event: DescriptionEvent::Failed { cause, message },
        }
    }
}

#[cfg(test)]
mod tests;
