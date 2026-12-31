use std::cell::Cell;

use yuna_wayland::NewObject;

use super::*;

const SURFACE: u32 = 3;
const VIEWPORT: u32 = 4;

/// A core where every surface has committed as many times.
struct FakeView {
    commits: Cell<u64>,
}

impl ViewporterView for FakeView {
    fn next_commit(&self, _: &ObjectId) -> Option<UpdateNumber> {
        Some(UpdateNumber(self.commits.get() + 1))
    }
}

fn object(id: u32) -> ObjectHandle {
    ObjectHandle::synthetic(1, id, 1)
}

fn get(module: &mut Viewporter, viewport: u32, surface: u32) -> Option<ProtocolError> {
    let request = ViewporterRequest::GetViewport {
        id: NewObject::new(object(viewport)),
        surface: object(surface).id().clone(),
    };
    module.handle_request(&object(2), request)
}

fn with_viewport() -> (Viewporter, FakeView) {
    let mut module = Viewporter::default();
    assert_eq!(get(&mut module, VIEWPORT, SURFACE), None);
    let view = FakeView {
        commits: Cell::new(0),
    };
    (module, view)
}

fn source(x: f64, y: f64, width: f64, height: f64) -> ViewportRequest {
    ViewportRequest::SetSource {
        x,
        y,
        width,
        height,
    }
}

fn destination(width: i32, height: i32) -> ViewportRequest {
    ViewportRequest::SetDestination { width, height }
}

/// The code of the error that `request` is, if it is one.
fn ask(module: &mut Viewporter, view: &FakeView, request: ViewportRequest) -> Option<u32> {
    let error = module.handle_viewport_request(view, &object(VIEWPORT), request)?;
    assert_eq!(&error.object, object(VIEWPORT).id());
    Some(error.code)
}

/// The surface commits, and its commit applies.
fn commit(module: &mut Viewporter, view: &FakeView) -> Option<Viewport> {
    view.commits.set(view.commits.get() + 1);
    let commit = UpdateNumber(view.commits.get());
    module.surface_applied(object(SURFACE).id(), || commit)
}

#[test]
fn a_viewport_applies_with_its_surfaces_commit() {
    let (mut module, view) = with_viewport();
    assert_eq!(ask(&mut module, &view, source(1.5, 0.0, 10.0, 20.0)), None);
    assert_eq!(ask(&mut module, &view, destination(30, 40)), None);
    let asked = Viewport {
        source: Some(Source {
            x: 1.5,
            y: 0.0,
            width: 10.0,
            height: 20.0,
        }),
        destination: Some((30, 40)),
    };
    assert_eq!(module.pending(object(SURFACE).id()), asked);
    let before = module.surface_applied(object(SURFACE).id(), || UpdateNumber(0));
    assert_eq!(before, Some(Viewport::default()));
    assert_eq!(commit(&mut module, &view), Some(asked));

    let unset = source(-1.0, -1.0, -1.0, -1.0);
    assert_eq!(ask(&mut module, &view, unset), None);
    assert_eq!(ask(&mut module, &view, destination(-1, -1)), None);
    assert_eq!(commit(&mut module, &view), Some(Viewport::default()));
}

#[test]
fn a_nonsense_value_is_an_error_and_changes_nothing() {
    let (mut module, view) = with_viewport();
    let bad_value = Some(ViewportError::BadValue as u32);
    for request in [
        source(-1.0, 0.0, 1.0, 1.0),
        source(0.0, -0.5, 1.0, 1.0),
        source(0.0, 0.0, 0.0, 1.0),
        source(0.0, 0.0, 1.0, -1.0),
        source(-1.0, -1.0, -1.0, 1.0),
        destination(0, 1),
        destination(1, 0),
        destination(-1, 1),
        destination(i32::MIN, i32::MIN),
    ] {
        assert_eq!(ask(&mut module, &view, request), bad_value, "{request:?}");
    }
    assert_eq!(module.pending(object(SURFACE).id()), Viewport::default());
}

#[test]
fn a_surface_has_one_viewport_at_a_time() {
    let (mut module, view) = with_viewport();
    let error = get(&mut module, 5, SURFACE).expect("an error");
    assert_eq!(&error.object, object(2).id());
    assert_eq!(error.code, ViewporterError::ViewportExists as u32);

    module.object_destroyed(&view, object(VIEWPORT).id());
    assert_eq!(get(&mut module, 6, SURFACE), None);
}

#[test]
fn a_viewport_destroyed_leaves_its_surface_at_its_next_commit() {
    let (mut module, view) = with_viewport();
    ask(&mut module, &view, destination(30, 40));
    commit(&mut module, &view);
    module.object_destroyed(&view, object(VIEWPORT).id());
    let shown = module.surface_applied(object(SURFACE).id(), || UpdateNumber(view.commits.get()));
    assert_eq!(shown.and_then(|it| it.destination), Some((30, 40)));
    assert_eq!(commit(&mut module, &view), Some(Viewport::default()));
}

#[test]
fn a_viewport_whose_surface_went_can_only_go() {
    let (mut module, view) = with_viewport();
    module.surface_destroyed(object(SURFACE).id());
    let no_surface = Some(ViewportError::NoSurface as u32);
    assert_eq!(ask(&mut module, &view, destination(1, 1)), no_surface);
    assert_eq!(
        ask(&mut module, &view, source(0.0, 0.0, 1.0, 1.0)),
        no_surface
    );
    // A value that is an error of its own comes first.
    let bad_value = Some(ViewportError::BadValue as u32);
    assert_eq!(ask(&mut module, &view, destination(0, 0)), bad_value);
    module.object_destroyed(&view, object(VIEWPORT).id());
    assert_eq!(module.records(), (0, 0));
}

/// The code of the error that the surface's last commit applied is, with a buffer of this size.
fn check(module: &Viewporter, buffer: Option<(f64, f64)>) -> Option<u32> {
    let error = module.check_applied(object(SURFACE).id(), || buffer)?;
    assert_eq!(&error.object, object(VIEWPORT).id());
    Some(error.code)
}

#[test]
fn a_source_of_a_size_not_whole_needs_a_destination() {
    let (mut module, view) = with_viewport();
    let buffer = Some((200.0, 100.0));
    let bad_size = Some(ViewportError::BadSize as u32);
    ask(&mut module, &view, source(0.5, 0.0, 23.25, 100.0));
    assert_eq!(check(&module, buffer), None, "not applied yet");
    commit(&mut module, &view);
    assert_eq!(check(&module, buffer), bad_size);
    assert_eq!(check(&module, None), bad_size);

    ask(&mut module, &view, destination(23, 100));
    commit(&mut module, &view);
    assert_eq!(check(&module, buffer), None);
    ask(&mut module, &view, destination(-1, -1));
    ask(&mut module, &view, source(0.5, 0.0, 23.0, 100.0));
    commit(&mut module, &view);
    assert_eq!(check(&module, buffer), None);
}

#[test]
fn a_source_out_of_the_buffer_is_an_error_once_applied() {
    let (mut module, view) = with_viewport();
    let out_of_buffer = Some(ViewportError::OutOfBuffer as u32);
    let small = Some((100.0, 50.0));
    ask(&mut module, &view, source(50.0, 0.0, 50.5, 50.0));
    ask(&mut module, &view, destination(10, 10));
    assert_eq!(check(&module, small), None, "not applied yet");
    commit(&mut module, &view);
    assert_eq!(check(&module, Some((100.5, 50.0))), None);
    assert_eq!(check(&module, None), None);
    assert_eq!(check(&module, small), out_of_buffer);

    // Of the two errors that it then is, the one that says more.
    ask(&mut module, &view, destination(-1, -1));
    commit(&mut module, &view);
    assert_eq!(check(&module, small), out_of_buffer);
}
