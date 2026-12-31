use std::cell::Cell;
use std::collections::HashMap;

use yuna_wayland::NewObject;

use super::*;

/// A core with outputs, whose `wl_output` is the object of the same number.
struct FakeView {
    outputs: HashMap<OutputId, (u32, u32)>,
    with_role: Vec<ObjectId>,
    with_buffer: Vec<ObjectId>,
    serial: Cell<u32>,
}

impl SessionLockView for FakeView {
    fn has_other_role(&self, surface: &ObjectId) -> bool {
        self.with_role.contains(surface)
    }

    fn has_buffer(&self, surface: &ObjectId) -> bool {
        self.with_buffer.contains(surface)
    }

    fn output_of(&self, output: &ObjectId) -> Option<OutputId> {
        let id = OutputId(u64::from(output.protocol_id()));
        self.outputs.contains_key(&id).then_some(id)
    }

    fn size_of(&self, output: OutputId) -> Option<(u32, u32)> {
        self.outputs.get(&output).copied()
    }

    fn next_serial(&self) -> Serial {
        self.serial.set(self.serial.get() + 1);
        Serial(self.serial.get())
    }
}

const FIRST: OutputId = OutputId(1);
const SECOND: OutputId = OutputId(2);

fn two_outputs() -> FakeView {
    FakeView {
        outputs: HashMap::from([(FIRST, (1920, 1080)), (SECOND, (1280, 720))]),
        with_role: Vec::new(),
        with_buffer: Vec::new(),
        serial: Cell::new(0),
    }
}

fn object(client: u64, id: u32) -> ObjectHandle {
    ObjectHandle::synthetic(client, id, 1)
}

fn id(client: u64, id: u32) -> ObjectId {
    ObjectId::synthetic(client, id)
}

/// `client` asks a lock, its object `lock`.
fn ask(module: &mut SessionLock, client: u64, lock: u32) -> Vec<SessionLockChange> {
    module.handle_manager_request(ManagerRequest::Lock {
        id: NewObject::new(object(client, lock)),
    })
}

/// The surface `surface` of `client` asked on `output` of its lock `lock`, its object one more than
/// the surface's.
fn ask_surface(
    module: &mut SessionLock,
    view: &FakeView,
    (client, lock): (u64, u32),
    surface: u32,
    output: OutputId,
) -> Vec<SessionLockChange> {
    module.handle_lock_request(
        view,
        &object(client, lock),
        LockRequest::GetLockSurface {
            id: NewObject::new(object(client, surface + 1)),
            surface: id(client, surface),
            output: id(client, u32::try_from(output.0).expect("a small number")),
        },
    )
}

fn error_of(changes: &[SessionLockChange]) -> Option<u32> {
    changes.iter().find_map(|change| match change {
        SessionLockChange::PostError(error) => Some(error.code),
        _ => None,
    })
}

fn configures(changes: &[SessionLockChange]) -> Vec<Configure> {
    let told = changes.iter().filter_map(|change| match change {
        SessionLockChange::Configure { configure, .. } => Some(*configure),
        _ => None,
    });
    told.collect()
}

fn attached(width: i32, height: i32) -> CommitAsked {
    CommitAsked {
        buffer: BufferAsked::Attached(Some((width, height))),
        scale: 1,
        is_turned: false,
        source: None,
        destination: None,
    }
}

fn acknowledge(
    module: &mut SessionLock,
    view: &FakeView,
    object_of: ObjectHandle,
    serial: Serial,
) -> Vec<SessionLockChange> {
    module.handle_surface_request(
        view,
        &object_of,
        LockSurfaceRequest::AckConfigure { serial },
    )
}

/// Client 1 holds the lock, its object 10, with the surface 20 shown on the first output.
fn locked_with_a_surface(view: &FakeView) -> SessionLock {
    let mut module = SessionLock::default();
    assert_eq!(ask(&mut module, 1, 10), [SessionLockChange::Lock]);
    let told = configures(&ask_surface(&mut module, view, (1, 10), 20, FIRST));
    assert_eq!((told[0].width, told[0].height), (1920, 1080));
    assert!(acknowledge(&mut module, view, object(1, 21), told[0].serial).is_empty());
    assert_eq!(module.pre_commit(&id(1, 20), attached(1920, 1080)), None);
    module.surface_applied(&id(1, 20), true, true);
    module
}

#[test]
fn the_session_is_locked_from_the_request_and_its_locker_told_once() {
    let mut module = SessionLock::default();
    assert!(!module.is_locked());
    ask(&mut module, 1, 10);
    assert!(module.is_locked());
    assert_eq!(module.awaited(), module.number());
    let told = module.shown_everywhere();
    assert_eq!(
        told,
        Some(SessionLockChange::SendLockEvent {
            object: id(1, 10),
            event: LockEvent::Locked,
        })
    );
    assert_eq!(module.awaited(), None);
    assert_eq!(module.shown_everywhere(), None);
}

#[test]
fn a_second_locker_is_refused_while_the_first_lives_and_changes_nothing() {
    let view = two_outputs();
    let mut module = locked_with_a_surface(&view);
    module.shown_everywhere();
    assert_eq!(
        ask(&mut module, 2, 10),
        [SessionLockChange::SendLockEvent {
            object: id(2, 10),
            event: LockEvent::Finished,
        }]
    );
    let made = ask_surface(&mut module, &view, (2, 10), 20, SECOND);
    assert_eq!(
        made,
        [SessionLockChange::AssignRole { surface: id(2, 20) }],
        "its surface is told no size"
    );
    assert_eq!(module.pre_commit(&id(2, 20), attached(3, 3)), None);
    assert!(module.surface_applied(&id(2, 20), true, true).is_empty());
    let unlock = module.handle_lock_request(&view, &object(2, 10), LockRequest::UnlockAndDestroy);
    assert_eq!(error_of(&unlock), Some(LockError::InvalidUnlock as u32));
    assert!(module.lock_destroyed(&id(2, 10)).is_empty());
    assert!(
        module
            .handle_lock_request(&view, &object(2, 11), LockRequest::Destroy)
            .is_empty()
    );
    assert_eq!(module.shown_on(FIRST), Some(&id(1, 20)));
}

#[test]
fn only_the_holder_unlocks_once_it_was_told() {
    let view = two_outputs();
    let mut module = locked_with_a_surface(&view);
    let early = module.handle_lock_request(&view, &object(1, 10), LockRequest::UnlockAndDestroy);
    assert_eq!(error_of(&early), Some(LockError::InvalidUnlock as u32));
    module.shown_everywhere();
    let changes = module.handle_lock_request(&view, &object(1, 10), LockRequest::UnlockAndDestroy);
    assert_eq!(changes.last(), Some(&SessionLockChange::Unlock));
    assert!(!module.is_locked());
    assert!(module.lock_destroyed(&id(1, 10)).is_empty());
    // Its surfaces are nobody's from then on.
    assert_eq!(module.pre_commit(&id(1, 20), attached(1, 1)), None);
}

#[test]
fn a_lock_given_up_before_it_was_told_unlocks_and_after_is_an_error() {
    let view = two_outputs();
    let mut module = locked_with_a_surface(&view);
    let changes = module.handle_lock_request(&view, &object(1, 10), LockRequest::Destroy);
    assert_eq!(changes.last(), Some(&SessionLockChange::Unlock));
    assert!(!module.is_locked());

    let mut module = locked_with_a_surface(&view);
    module.shown_everywhere();
    let changes = module.handle_lock_request(&view, &object(1, 10), LockRequest::Destroy);
    assert_eq!(error_of(&changes), Some(LockError::InvalidDestroy as u32));
    module.lock_destroyed(&id(1, 10));
    assert!(module.is_locked(), "its client's end leaves it locked");
}

#[test]
fn a_dead_locker_leaves_the_session_locked_until_another_takes_over() {
    let view = two_outputs();
    let mut module = locked_with_a_surface(&view);
    module.shown_everywhere();
    let number = module.number();
    // The library destroys the objects in any order.
    module.lock_destroyed(&id(1, 10));
    assert!(module.lock_surface_destroyed(&id(1, 21)).is_empty());
    assert!(module.is_locked());
    assert_eq!(module.shown_on(FIRST), None);
    assert_eq!(module.keyboard_focus(), None);
    assert_eq!(module.awaited(), None);

    // One that takes over, then gives up, leaves it locked too.
    assert!(ask(&mut module, 2, 10).is_empty());
    assert_eq!((module.awaited(), module.number()), (number, number));
    let given_up = module.handle_lock_request(&view, &object(2, 10), LockRequest::Destroy);
    assert!(!given_up.contains(&SessionLockChange::Unlock));
    assert!(module.is_locked());

    ask(&mut module, 3, 10);
    module.shown_everywhere();
    module.handle_lock_request(&view, &object(3, 10), LockRequest::UnlockAndDestroy);
    assert!(!module.is_locked());
    ask(&mut module, 3, 11);
    assert_ne!(module.number(), number, "each lock has its own number");
}

#[test]
fn a_surface_with_a_role_a_buffer_or_a_taken_output_is_refused() {
    let mut view = two_outputs();
    let mut module = locked_with_a_surface(&view);
    let lock = (1, 10);
    let role = Some(LockError::Role as u32);
    assert_eq!(
        error_of(&ask_surface(&mut module, &view, lock, 20, SECOND)),
        role
    );
    view.with_role.push(id(1, 30));
    assert_eq!(
        error_of(&ask_surface(&mut module, &view, lock, 30, SECOND)),
        role
    );
    view.with_buffer.push(id(1, 40));
    assert_eq!(
        error_of(&ask_surface(&mut module, &view, lock, 40, SECOND)),
        Some(LockError::AlreadyConstructed as u32)
    );
    assert_eq!(
        error_of(&ask_surface(&mut module, &view, lock, 50, FIRST)),
        Some(LockError::DuplicateOutput as u32)
    );
    // Destroyed, it leaves its output to another.
    module.lock_surface_destroyed(&id(1, 21));
    assert_eq!(
        error_of(&ask_surface(&mut module, &view, lock, 50, FIRST)),
        None
    );
}

#[test]
fn a_surface_of_an_output_that_went_is_told_nothing() {
    let view = two_outputs();
    let mut module = locked_with_a_surface(&view);
    let changes = ask_surface(&mut module, &view, (1, 10), 30, OutputId(9));
    assert!(configures(&changes).is_empty() && error_of(&changes).is_none());
    assert_eq!(module.pre_commit(&id(1, 30), attached(1, 1)), None);

    module.output_removed(FIRST);
    assert_eq!(module.shown_on(FIRST), None);
    assert!(module.is_locked());
    assert!(acknowledge(&mut module, &view, object(1, 21), Serial(99)).is_empty());
}

#[test]
fn a_commit_must_follow_an_acknowledgement_with_a_buffer_of_that_size() {
    let view = two_outputs();
    let mut module = SessionLock::default();
    ask(&mut module, 1, 10);
    let told = configures(&ask_surface(&mut module, &view, (1, 10), 20, SECOND));
    let surface = id(1, 20);
    let commit = |module: &mut SessionLock, asked| {
        let change = module.pre_commit(&surface, asked);
        error_of(&Vec::from_iter(change))
    };
    let kept = CommitAsked {
        buffer: BufferAsked::Kept,
        ..attached(0, 0)
    };
    let early = Some(LockSurfaceError::CommitBeforeFirstAck as u32);
    assert_eq!(commit(&mut module, attached(1280, 720)), early);
    acknowledge(&mut module, &view, object(1, 21), told[0].serial);

    let null = Some(LockSurfaceError::NullBuffer as u32);
    assert_eq!(commit(&mut module, kept), null);
    let mismatch = Some(LockSurfaceError::DimensionsMismatch as u32);
    assert_eq!(commit(&mut module, attached(1280, 721)), mismatch);
    assert_eq!(commit(&mut module, attached(1280, 720)), None);
    assert_eq!(commit(&mut module, kept), None);
    let scaled = CommitAsked {
        scale: 2,
        ..attached(2560, 1440)
    };
    assert_eq!(commit(&mut module, scaled), None);
    let turned = CommitAsked {
        is_turned: true,
        ..attached(720, 1280)
    };
    assert_eq!(commit(&mut module, turned), None);
    let source = CommitAsked {
        source: Some((1280.0, 720.0)),
        ..attached(4000, 4000)
    };
    assert_eq!(commit(&mut module, source), None);
    let viewport = CommitAsked {
        destination: Some((1280, 720)),
        ..attached(1, 1)
    };
    assert_eq!(commit(&mut module, viewport), None);
    let removed = CommitAsked {
        buffer: BufferAsked::Removed,
        ..viewport
    };
    assert_eq!(commit(&mut module, removed), null);
}

#[test]
fn a_new_size_is_told_once_and_wanted_once_acknowledged() {
    let mut view = two_outputs();
    let mut module = locked_with_a_surface(&view);
    assert_eq!(module.output_configured(&view, FIRST), None, "same size");
    view.outputs.insert(FIRST, (800, 600));
    let told = module.output_configured(&view, FIRST);
    let told = configures(&Vec::from_iter(told));
    assert_eq!((told[0].width, told[0].height), (800, 600));
    // Until it acknowledges it, its client draws the old one.
    assert_eq!(module.pre_commit(&id(1, 20), attached(1920, 1080)), None);
    acknowledge(&mut module, &view, object(1, 21), told[0].serial);
    assert!(
        module
            .pre_commit(&id(1, 20), attached(1920, 1080))
            .is_some()
    );
    let again = acknowledge(&mut module, &view, object(1, 21), told[0].serial);
    assert_eq!(
        error_of(&again),
        Some(LockSurfaceError::InvalidSerial as u32)
    );
}

#[test]
fn a_client_that_acknowledges_nothing_is_told_a_bounded_number_of_sizes_then_the_last() {
    let mut view = two_outputs();
    let mut module = locked_with_a_surface(&view);
    let mut told = Vec::new();
    for width in 0..100 {
        view.outputs.insert(FIRST, (1000 + width, 600));
        told.extend(module.output_configured(&view, FIRST));
    }
    let told = configures(&told);
    assert_eq!(told.len(), MOST_UNACKNOWLEDGED);
    let owed = acknowledge(&mut module, &view, object(1, 21), told[0].serial);
    let owed = configures(&owed);
    assert_eq!((owed.len(), owed[0].width), (1, 1099));
}

#[test]
fn the_keyboard_is_on_the_surface_pressed_last_else_on_the_first_shown() {
    let view = two_outputs();
    let mut module = locked_with_a_surface(&view);
    let told = configures(&ask_surface(&mut module, &view, (1, 10), 30, SECOND));
    acknowledge(&mut module, &view, object(1, 31), told[0].serial);
    assert_eq!(module.keyboard_focus(), Some(&id(1, 20)));
    module.surface_pressed(&id(1, 30));
    assert_eq!(
        module.keyboard_focus(),
        Some(&id(1, 20)),
        "the other shows nothing yet"
    );
    module.surface_applied(&id(1, 30), true, true);
    assert_eq!(module.keyboard_focus(), Some(&id(1, 30)));
    module.lock_surface_destroyed(&id(1, 31));
    assert_eq!(module.keyboard_focus(), Some(&id(1, 20)));
}

/// The first shown, though another was made before it: a password being typed stays on one surface.
#[test]
fn the_keyboard_stays_on_the_first_shown_when_one_made_before_it_shows() {
    let view = two_outputs();
    let mut module = SessionLock::default();
    ask(&mut module, 1, 10);
    for (surface, output) in [(20, FIRST), (30, SECOND)] {
        let told = configures(&ask_surface(&mut module, &view, (1, 10), surface, output));
        acknowledge(&mut module, &view, object(1, surface + 1), told[0].serial);
    }
    assert_eq!(module.keyboard_focus(), None);
    module.surface_applied(&id(1, 30), true, true);
    assert_eq!(module.keyboard_focus(), Some(&id(1, 30)));
    module.surface_applied(&id(1, 20), true, true);
    assert_eq!(module.keyboard_focus(), Some(&id(1, 30)));
}
