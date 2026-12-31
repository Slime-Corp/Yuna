use yuna_wayland::ObjectHandle;

use super::*;

const SURFACE: u32 = 3;
const OBJECT: u32 = 4;
/// Two timelines, by their object: each is its number.
const TIMELINES: [u32; 2] = [5, 6];

fn object(id: u32) -> ObjectHandle {
    ObjectHandle::synthetic(1, id, 1)
}

fn id(id: u32) -> ObjectId {
    object(id).id().clone()
}

/// A module that knows the two timelines, and a surface with its object.
fn with_surface() -> ExplicitSync<u32> {
    let mut module = ExplicitSync::default();
    for timeline in TIMELINES {
        module.timeline_created(id(timeline), timeline);
    }
    let error = module.surface_object_created(&object(2), &id(OBJECT), id(SURFACE));
    assert_eq!(error, None);
    module
}

/// The code of the error that giving the point is, if it is one.
fn give(
    module: &mut ExplicitSync<u32>,
    kind: PointKind,
    (timeline, point): (u32, u64),
) -> Option<u32> {
    let request = SyncobjSurfaceRequest::SetPoint {
        kind,
        timeline: id(timeline),
        point,
    };
    let error = module.handle_surface_request(&object(OBJECT), request)?;
    assert_eq!(error.object, id(OBJECT));
    Some(error.code)
}

fn commit(
    module: &mut ExplicitSync<u32>,
    attached: Attached,
    number: u64,
) -> Result<Option<(u32, u64)>, u32> {
    module
        .pre_commit(&id(SURFACE), attached, || UpdateNumber(number))
        .map(|point| point.map(|point| (point.timeline, point.value)))
        .map_err(|error| {
            assert_eq!(error.object, id(OBJECT));
            error.code
        })
}

/// Commits a buffer drawn once the first timeline is at `number`, given back by the second at `number`.
fn commit_buffer(module: &mut ExplicitSync<u32>, number: u64) {
    assert_eq!(
        give(module, PointKind::Acquire, (TIMELINES[0], number)),
        None
    );
    assert_eq!(
        give(module, PointKind::Release, (TIMELINES[1], number)),
        None
    );
    assert_eq!(
        commit(module, Attached::Dmabuf, number),
        Ok(Some((TIMELINES[0], number)))
    );
}

fn apply(module: &mut ExplicitSync<u32>, number: u64) {
    module.surface_applied(&id(SURFACE), || UpdateNumber(number));
}

/// The points given back since the last call, all on the second timeline.
fn given_back(module: &ExplicitSync<u32>) -> Vec<u64> {
    let points = module.take_given_back().into_iter();
    points
        .map(|point| {
            assert_eq!(point.timeline, TIMELINES[1]);
            point.value
        })
        .collect()
}

#[test]
fn a_buffer_is_given_back_once_its_surface_and_every_frame_let_it_go() {
    let mut module = with_surface();
    commit_buffer(&mut module, 1);
    assert!(module.hold_shown(&id(SURFACE)).is_none(), "not applied yet");
    apply(&mut module, 1);
    let frame = module.hold_shown(&id(SURFACE));
    assert!(frame.is_some());

    // A commit without a buffer keeps it.
    assert_eq!(commit(&mut module, Attached::Nothing, 2), Ok(None));
    apply(&mut module, 2);
    commit_buffer(&mut module, 3);
    assert_eq!(given_back(&module), [0; 0], "its commit waits");
    apply(&mut module, 3);
    assert_eq!(given_back(&module), [0; 0], "a frame reads it");
    drop(frame);
    assert_eq!(given_back(&module), [1]);
    assert_eq!(given_back(&module), [0; 0], "once");

    assert_eq!(commit(&mut module, Attached::Removed, 4), Ok(None));
    apply(&mut module, 4);
    assert_eq!(given_back(&module), [3]);
}

/// Several commits that applied at once, one that a synchronised subsurface's next one took the place
/// of, and those of a surface that goes: each buffer comes back, though it never showed.
#[test]
fn a_buffer_that_never_shows_is_given_back() {
    let mut module = with_surface();
    for number in 1..=3 {
        commit_buffer(&mut module, number);
    }
    apply(&mut module, 3);
    assert_eq!(given_back(&module), [1, 2]);

    let points = [(PointKind::Acquire, 0), (PointKind::Release, 1)];
    for release in [4, 5] {
        for (kind, timeline) in points {
            assert_eq!(
                give(&mut module, kind, (TIMELINES[timeline], release)),
                None
            );
        }
        assert!(commit(&mut module, Attached::Dmabuf, 4).is_ok());
    }
    assert_eq!(given_back(&module), [4]);

    module.surface_destroyed(&id(SURFACE));
    let mut left = given_back(&module);
    left.sort_unstable();
    assert_eq!(left, [3, 5]);
}

#[test]
fn a_commit_gives_both_points_with_a_buffer_and_none_without() {
    const ACQUIRE: (PointKind, (u32, u64)) = (PointKind::Acquire, (TIMELINES[0], 7));
    const RELEASE: (PointKind, (u32, u64)) = (PointKind::Release, (TIMELINES[1], 7));
    let same = |value| (PointKind::Release, (TIMELINES[0], value));
    use SyncobjSurfaceError as E;
    let cases = [
        (vec![ACQUIRE], Attached::Nothing, Some(E::NoBuffer)),
        (vec![RELEASE], Attached::Removed, Some(E::NoBuffer)),
        (vec![], Attached::Dmabuf, Some(E::NoAcquirePoint)),
        (vec![RELEASE], Attached::Dmabuf, Some(E::NoAcquirePoint)),
        (vec![ACQUIRE], Attached::Dmabuf, Some(E::NoReleasePoint)),
        (
            vec![ACQUIRE, RELEASE],
            Attached::Other,
            Some(E::UnsupportedBuffer),
        ),
        (
            vec![ACQUIRE, same(7)],
            Attached::Dmabuf,
            Some(E::ConflictingPoints),
        ),
        (vec![ACQUIRE, same(8)], Attached::Dmabuf, None),
        // Of two timelines, their places are not compared.
        (vec![ACQUIRE, RELEASE], Attached::Dmabuf, None),
        (vec![], Attached::Nothing, None),
        (vec![], Attached::Removed, None),
    ];
    for (points, attached, error) in cases {
        let mut module = with_surface();
        for (kind, at) in &points {
            assert_eq!(give(&mut module, *kind, *at), None);
        }
        let code = commit(&mut module, attached, 1).err();
        assert_eq!(code, error.map(|e| e as u32), "{points:?} {attached:?}");
    }
}

/// The points of an object that goes are of no commit, and its surface's next buffers carry none; those
/// committed stand, though their timeline's object went too.
#[test]
fn an_object_destroyed_leaves_the_points_committed() {
    let mut module = with_surface();
    commit_buffer(&mut module, 1);
    assert_eq!(
        give(&mut module, PointKind::Acquire, (TIMELINES[0], 2)),
        None
    );
    module.surface_object_destroyed(&id(OBJECT));
    for timeline in TIMELINES {
        module.timeline_destroyed(&id(timeline));
    }
    apply(&mut module, 1);
    assert_eq!(given_back(&module), [0; 0]);
    assert_eq!(commit(&mut module, Attached::Other, 2), Ok(None));
    apply(&mut module, 2);
    assert_eq!(given_back(&module), [1]);
    assert_eq!(module.records(), (1, 0, 0));
    module.surface_destroyed(&id(SURFACE));
    assert_eq!(module.records(), (0, 0, 0));
}

#[test]
fn a_surface_has_one_object_and_an_object_needs_its_surface() {
    let mut module = with_surface();
    let second = module.surface_object_created(&object(2), &id(9), id(SURFACE));
    let expected = (id(2), ManagerError::SurfaceExists as u32);
    assert_eq!(second.map(|e| (e.object, e.code)), Some(expected));

    module.surface_destroyed(&id(SURFACE));
    assert_eq!(
        give(&mut module, PointKind::Release, (TIMELINES[1], 1)),
        Some(SyncobjSurfaceError::NoSurface as u32)
    );
}
