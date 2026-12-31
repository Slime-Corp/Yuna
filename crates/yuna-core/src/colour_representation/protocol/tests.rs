use std::cell::Cell;

use yuna_wayland::NewObject;

use super::*;

const SURFACE: u32 = 3;
const REPRESENTATION: u32 = 4;
const BT709_LIMITED: RepresentationRequest = RepresentationRequest::SetCoefficientsAndRange {
    coefficients: 2,
    range: 2,
};
const COLOURS: RepresentationRequest = RepresentationRequest::SetCoefficientsAndRange {
    coefficients: 1,
    range: 1,
};
const TOP_LEFT: RepresentationRequest = RepresentationRequest::SetChromaLocation(3);

/// A core where every surface has committed as many times.
struct FakeView {
    commits: Cell<u64>,
}

impl RepresentationView for FakeView {
    fn next_commit(&self, _: &ObjectId) -> Option<UpdateNumber> {
        Some(UpdateNumber(self.commits.get() + 1))
    }
}

fn object(id: u32) -> ObjectHandle {
    ObjectHandle::synthetic(1, id, 1)
}

fn get(module: &mut ColourRepresentation, representation: u32) -> Option<ProtocolError> {
    let request = ManagerRequest::GetSurface {
        id: NewObject::new(object(representation)),
        surface: object(SURFACE).id().clone(),
    };
    module.handle_manager_request(&object(2), request)
}

/// The module and its core, with an object for a surface.
fn with_object() -> (ColourRepresentation, FakeView) {
    let mut module = ColourRepresentation::default();
    let view = FakeView {
        commits: Cell::new(0),
    };
    assert_eq!(get(&mut module, REPRESENTATION), None);
    (module, view)
}

/// The code of `error`, which is about the surface's object, if there is one.
fn code_of(error: Option<ProtocolError>) -> Option<u32> {
    let error = error?;
    assert_eq!(&error.object, object(REPRESENTATION).id());
    Some(error.code)
}

fn ask(
    module: &mut ColourRepresentation,
    view: &FakeView,
    request: RepresentationRequest,
) -> Option<u32> {
    code_of(module.handle_request(view, &object(REPRESENTATION), request))
}

/// The surface commits, attaching `attached`: the code of the error that it is, if it is one.
fn attach(
    module: &mut ColourRepresentation,
    view: &FakeView,
    attached: Option<Contents>,
) -> Option<u32> {
    let commit = view.next_commit(object(SURFACE).id()).expect("a number");
    view.commits.set(commit.0);
    code_of(module.pre_commit(object(SURFACE).id(), || commit, || attached))
}

/// The surface commits, and its commit applies.
fn commit(module: &mut ColourRepresentation, view: &FakeView) -> Option<VideoCoding> {
    view.commits.set(view.commits.get() + 1);
    applied(module, view)
}

/// What holds with the last commit.
fn applied(module: &mut ColourRepresentation, view: &FakeView) -> Option<VideoCoding> {
    let commit = UpdateNumber(view.commits.get());
    module.surface_applied(object(SURFACE).id(), || commit)
}

#[test]
fn what_is_said_applies_with_the_surfaces_commit() {
    let (mut module, view) = with_object();
    assert_eq!(ask(&mut module, &view, BT709_LIMITED), None);
    assert_eq!(ask(&mut module, &view, TOP_LEFT), None);
    assert_eq!(applied(&mut module, &view), Some(VideoCoding::default()));
    let said = VideoCoding {
        codes: Some((Matrix::Bt709, Range::Limited)),
        site: Some(ChromaSite::ALL[2]),
    };
    assert_eq!(commit(&mut module, &view), Some(said));
    assert_eq!(commit(&mut module, &view), Some(said), "it stays");
}

#[test]
fn every_pair_offered_is_taken_and_no_other() {
    let (mut module, view) = with_object();
    for coefficients in 0..10 {
        for range in 0..4 {
            let pair = (coefficients, range);
            let offered = offer().any(|event| {
                event
                    == ManagerEvent::SupportedCoefficientsAndRange {
                        coefficients,
                        range,
                    }
            });
            let request = RepresentationRequest::SetCoefficientsAndRange {
                coefficients,
                range,
            };
            let refused = Some(RepresentationError::Coefficients as u32);
            let expected = if offered { None } else { refused };
            assert_eq!(ask(&mut module, &view, request), expected, "{pair:?}");
        }
    }
}

#[test]
fn an_alpha_mode_or_a_location_that_does_not_exist_is_an_error() {
    let (mut module, view) = with_object();
    for mode in [1, 2, 3, u32::MAX] {
        let request = RepresentationRequest::SetAlphaMode(mode);
        let refused = Some(RepresentationError::AlphaMode as u32);
        assert_eq!(ask(&mut module, &view, request), refused, "{mode}");
    }
    let premultiplied = RepresentationRequest::SetAlphaMode(0);
    assert_eq!(ask(&mut module, &view, premultiplied), None);
    for location in [0, 7, u32::MAX] {
        let request = RepresentationRequest::SetChromaLocation(location);
        let refused = Some(RepresentationError::ChromaLocation as u32);
        assert_eq!(ask(&mut module, &view, request), refused, "{location}");
    }
    for location in 1..=6 {
        let request = RepresentationRequest::SetChromaLocation(location);
        assert_eq!(ask(&mut module, &view, request), None, "{location}");
    }
}

#[test]
fn what_is_said_goes_with_the_buffers_format() {
    let refused = Some(RepresentationError::PixelFormat as u32);
    use Contents::{Colours, Nothing, Video};
    for (request, wrong, right) in [
        (BT709_LIMITED, Colours, [Nothing, Video]),
        (TOP_LEFT, Colours, [Nothing, Video]),
        (COLOURS, Video, [Nothing, Colours]),
    ] {
        // With the buffer that comes with the commit.
        let (mut module, view) = with_object();
        ask(&mut module, &view, request);
        for contents in right {
            assert_eq!(attach(&mut module, &view, Some(contents)), None);
        }
        assert_eq!(attach(&mut module, &view, Some(wrong)), refused);
        // With that of the last commit.
        let (mut module, view) = with_object();
        assert_eq!(attach(&mut module, &view, Some(wrong)), None);
        assert_eq!(attach(&mut module, &view, None), None);
        ask(&mut module, &view, request);
        assert_eq!(attach(&mut module, &view, None), refused);
    }
}

/// A client is not ended for what Yuna does not know: what was there before the object, and what a commit
/// that it did not ask for took.
#[test]
fn contents_that_are_not_known_are_no_error() {
    let refused = Some(RepresentationError::PixelFormat as u32);
    let (mut module, view) = with_object();
    ask(&mut module, &view, BT709_LIMITED);
    assert_eq!(attach(&mut module, &view, None), None);
    assert_eq!(attach(&mut module, &view, Some(Contents::Colours)), refused);

    let (mut module, view) = with_object();
    assert_eq!(attach(&mut module, &view, Some(Contents::Colours)), None);
    ask(&mut module, &view, BT709_LIMITED);
    // Its parent's takes the video that it attached.
    view.commits.set(view.commits.get() + 1);
    assert_eq!(attach(&mut module, &view, None), None);
    assert_eq!(attach(&mut module, &view, None), None);
}

#[test]
fn a_surface_has_one_object_at_a_time() {
    let (mut module, view) = with_object();
    let error = get(&mut module, 5).expect("an error");
    assert_eq!(&error.object, object(2).id());
    assert_eq!(error.code, ManagerError::SurfaceExists as u32);

    module.object_destroyed(&view, object(REPRESENTATION).id());
    assert_eq!(get(&mut module, 6), None);
}

#[test]
fn an_object_destroyed_says_nothing_from_its_surfaces_next_commit_on() {
    let (mut module, view) = with_object();
    ask(&mut module, &view, BT709_LIMITED);
    let said = commit(&mut module, &view);
    module.object_destroyed(&view, object(REPRESENTATION).id());
    assert_eq!(applied(&mut module, &view), said);
    // It no longer has anything to go with.
    assert_eq!(attach(&mut module, &view, Some(Contents::Colours)), None);
    assert_eq!(applied(&mut module, &view), Some(VideoCoding::default()));
}

#[test]
fn an_object_whose_surface_went_can_only_go() {
    let (mut module, view) = with_object();
    module.surface_destroyed(object(SURFACE).id());
    let inert = Some(RepresentationError::Inert as u32);
    for request in [
        BT709_LIMITED,
        TOP_LEFT,
        RepresentationRequest::SetAlphaMode(0),
    ] {
        assert_eq!(ask(&mut module, &view, request), inert);
    }
    assert_eq!(
        ask(&mut module, &view, RepresentationRequest::Destroy),
        None
    );
    module.object_destroyed(&view, object(REPRESENTATION).id());
    assert_eq!(module.records(), (0, 0));
}
