use std::cell::{Cell, RefCell};

use super::*;

const SURFACE: u32 = 3;

/// A core with one surface, which has committed `commits` times, and at most one output.
struct FakeView {
    commits: Cell<u64>,
    surface_lives: Cell<bool>,
    output: RefCell<Option<Arc<Record>>>,
}

impl FakeView {
    fn new(output: Option<Arc<Record>>) -> FakeView {
        FakeView {
            commits: Cell::new(0),
            surface_lives: Cell::new(true),
            output: RefCell::new(output),
        }
    }
}

impl ColourView for FakeView {
    fn output_of(&self, _: &ObjectId) -> Option<OutputId> {
        self.output.borrow().is_some().then_some(OutputId(1))
    }

    fn output_record(&self, _: OutputId) -> Option<Arc<Record>> {
        self.output.borrow().clone()
    }

    fn preferred_output(&self, _: &ObjectId) -> Preferred {
        if !self.surface_lives.get() {
            return Preferred::NoSurface;
        }
        let output = self.output.borrow().clone();
        output.map_or(Preferred::NoOutput, Preferred::Output)
    }

    fn next_commit(&self, _: &ObjectId) -> Option<UpdateNumber> {
        let next = UpdateNumber(self.commits.get() + 1);
        self.surface_lives.get().then_some(next)
    }
}

fn object(id: u32) -> ObjectHandle {
    ObjectHandle::synthetic(1, id, 3)
}

fn new<I>(id: u32) -> NewObject<I> {
    NewObject::new(object(id))
}

fn surface() -> ObjectId {
    object(SURFACE).id().clone()
}

fn error_of(change: Option<ColourChange>) -> (u32, u32) {
    match change {
        Some(ColourChange::PostError(error)) => (error.object.protocol_id(), error.code),
        other => panic!("an error, not {other:?}"),
    }
}

fn identity_of(change: Option<ColourChange>) -> u64 {
    match change {
        Some(ColourChange::Tell {
            event: DescriptionEvent::Ready { identity },
            ..
        }) => identity,
        other => panic!("a description that is ready, not {other:?}"),
    }
}

/// Makes the description `id` as a client does, with a creator that the request ends.
fn described(module: &mut Colour, view: &FakeView, id: u32) -> u64 {
    let creator = object(900);
    let make = ManagerRequest::CreateParametricCreator { id: new(900) };
    assert_eq!(module.handle_manager_request(view, &object(2), make), None);
    for set in [
        CreatorRequest::SetTransferFunction(2),
        CreatorRequest::SetNamedPrimaries(1),
    ] {
        assert_eq!(module.handle_creator_request(&creator, set), None);
    }
    let create = CreatorRequest::Create { id: new(id) };
    let identity = identity_of(module.handle_creator_request(&creator, create));
    module.object_destroyed(view, ObjectKind::Creator, creator.id());
    identity
}

fn surface_object(module: &mut Colour, view: &FakeView, id: u32) -> Option<ColourChange> {
    let get = ManagerRequest::GetSurface {
        id: new(id),
        surface: surface(),
    };
    module.handle_manager_request(view, &object(2), get)
}

fn set(module: &mut Colour, view: &FakeView, id: u32, description: u32) -> Option<ColourChange> {
    let request = SurfaceRequest::SetImageDescription {
        description: object(description).id().clone(),
        render_intent: PERCEPTUAL_INTENT,
    };
    module.handle_surface_request(view, &object(id), request)
}

fn apply(module: &mut Colour, view: &FakeView) {
    let commit = view.commits.get() + 1;
    view.commits.set(commit);
    module.surface_applied(&surface(), || UpdateNumber(commit));
}

#[test]
fn a_surface_keeps_what_a_description_gone_described() {
    let (mut module, view) = (Colour::default(), FakeView::new(None));
    surface_object(&mut module, &view, 10);
    described(&mut module, &view, 20);
    assert_eq!(set(&mut module, &view, 10, 20), None);
    module.object_destroyed(&view, ObjectKind::Description, object(20).id());
    assert_eq!(module.declared(&surface()), None, "not committed yet");
    apply(&mut module, &view);
    assert!(module.declared(&surface()).is_some());

    // Its object gone, the surface has none from its next commit on, and may have another object.
    module.object_destroyed(&view, ObjectKind::Surface, object(10).id());
    assert!(module.declared(&surface()).is_some());
    apply(&mut module, &view);
    assert_eq!(module.declared(&surface()), None);
    assert_eq!(surface_object(&mut module, &view, 11), None);
    assert_eq!(error_of(surface_object(&mut module, &view, 12)), (2, 1));
}

#[test]
fn what_cannot_be_used_is_refused_of_a_surface() {
    let (mut module, view) = (Colour::default(), FakeView::new(None));
    surface_object(&mut module, &view, 10);
    let failed = ManagerRequest::GetImageDescription { id: new(20) };
    let told = module.handle_manager_request(&view, &object(2), failed);
    assert!(matches!(
        told,
        Some(ColourChange::Tell {
            event: DescriptionEvent::Failed {
                cause: Cause::Unsupported,
                ..
            },
            ..
        })
    ));
    assert_eq!(error_of(set(&mut module, &view, 10, 20)), (10, 1));
    described(&mut module, &view, 21);
    let saturation = SurfaceRequest::SetImageDescription {
        description: object(21).id().clone(),
        render_intent: 2,
    };
    let refused = module.handle_surface_request(&view, &object(10), saturation);
    assert_eq!(error_of(refused), (10, 0));

    view.surface_lives.set(false);
    module.surface_destroyed(&surface());
    let destroy = module.handle_surface_request(&view, &object(10), SurfaceRequest::Destroy);
    assert_eq!(destroy, None);
    assert_eq!(error_of(set(&mut module, &view, 10, 21)), (10, 2));
}

#[test]
fn a_preference_is_told_once_and_never_of_a_surface_gone() {
    let mut module = Colour::default();
    let first = module.record(sdr_description());
    let view = FakeView::new(Some(first));
    let get = ManagerRequest::GetSurfaceFeedback {
        id: new(10),
        surface: surface(),
    };
    module.handle_manager_request(&view, &object(2), get);
    assert_eq!(module.preferences_changed(&view), []);

    // Its output goes: colours that no output has, the same each time.
    view.output.replace(None);
    let changed = module.preferences_changed(&view);
    let [(told, identity)] = &changed[..] else {
        panic!("one change, not {changed:?}");
    };
    assert_eq!((told, *identity), (object(10).id(), 2));
    assert_eq!(module.preferences_changed(&view), []);
    let preferred = FeedbackRequest::GetPreferred { id: new(20) };
    let asked = module.handle_feedback_request(&view, &object(10), preferred.clone());
    assert_eq!(identity_of(asked), 2);

    let second = module.record(sdr_description());
    view.output.replace(Some(second));
    view.surface_lives.set(false);
    assert_eq!(module.preferences_changed(&view), []);
    let asked = module.handle_feedback_request(&view, &object(10), preferred);
    assert_eq!(error_of(asked), (10, 0));
}

#[test]
fn an_output_gives_information_and_a_client_none() {
    let mut module = Colour::default();
    let record = module.record(sdr_description());
    let view = FakeView::new(Some(record.clone()));
    let get = ManagerRequest::GetOutput {
        id: new(10),
        output: object(4).id().clone(),
    };
    module.handle_manager_request(&view, &object(2), get);
    let objects: Vec<_> = module.objects_of(OutputId(1)).collect();
    assert_eq!(objects, [object(10).id()]);
    assert_eq!(module.objects_of(OutputId(2)).count(), 0);

    let ask = |id| OutputRequest::GetImageDescription { id: new(id) };
    module.handle_output_request(&view, &object(10), ask(20));
    let information = || DescriptionRequest::GetInformation { id: new(30) };
    let asked = module.handle_description_request(&object(20), information());
    assert_eq!(asked, None);
    let pending = module.take_pending_information();
    assert_eq!(pending, [(object(30).id().clone(), record)]);
    assert_eq!(module.take_pending_information(), []);

    described(&mut module, &view, 21);
    let refused = module.handle_description_request(&object(21), information());
    assert_eq!(error_of(refused), (21, 1));

    view.output.replace(None);
    let gone = module.handle_output_request(&view, &object(10), ask(22));
    assert!(matches!(
        gone,
        Some(ColourChange::Tell {
            event: DescriptionEvent::Failed {
                cause: Cause::NoOutput,
                ..
            },
            ..
        })
    ));
    let refused = module.handle_description_request(&object(22), information());
    assert_eq!(error_of(refused), (22, 0));
}

#[test]
fn nothing_is_kept_of_objects_and_surfaces_gone() {
    let (mut module, view) = (Colour::default(), FakeView::new(None));
    surface_object(&mut module, &view, 10);
    let feedback = ManagerRequest::GetSurfaceFeedback {
        id: new(11),
        surface: surface(),
    };
    let output = ManagerRequest::GetOutput {
        id: new(12),
        output: object(4).id().clone(),
    };
    for request in [feedback, output] {
        module.handle_manager_request(&view, &object(2), request);
    }
    described(&mut module, &view, 20);
    set(&mut module, &view, 10, 20);

    module.surface_destroyed(&surface());
    for (kind, id) in [
        (ObjectKind::Surface, 10),
        (ObjectKind::Feedback, 11),
        (ObjectKind::Output, 12),
        (ObjectKind::Description, 20),
    ] {
        module.object_destroyed(&view, kind, object(id).id());
    }
    let kept = [
        module.surfaces.len(),
        module.surface_objects.len(),
        module.feedbacks.len(),
        module.outputs.len(),
        module.creators.len(),
        module.descriptions.len(),
        module.pending_information.len(),
    ];
    assert_eq!(kept, [0; 7]);
}
