use std::cell::Cell;

use yuna_wayland::NewObject;

use super::*;

const OUTPUT: OutputId = OutputId(7);
const SIZE: (u32, u32) = (640, 360);

/// A core with one output, whose `wl_output` is object 90, and one buffer that fits, object 91.
struct Core {
    has_output: Cell<bool>,
    /// The clients of the frames it has, each with its session.
    frames: Vec<(ClientId, ObjectId)>,
}

impl ImageCaptureView for Core {
    type Buffer = ();

    fn output_of(&self, output: &ObjectId) -> Option<OutputId> {
        (output.protocol_id() == 90 && self.has_output.get()).then_some(OUTPUT)
    }

    fn output_size(&self, output: OutputId) -> Option<(u32, u32)> {
        (output == OUTPUT && self.has_output.get()).then_some(SIZE)
    }

    fn frame_buffer(&self, buffer: &ObjectId, size: (u32, u32)) -> Option<()> {
        (buffer.protocol_id() == 91 && size == SIZE).then_some(())
    }

    fn frames_held(&self, client: &ClientId, counts: &dyn Fn(&ObjectId) -> bool) -> Held {
        let frames = self.frames.iter().filter(|(_, session)| counts(session));
        Held::count(client, frames.map(|(client, _)| client))
    }
}

fn core() -> Core {
    Core {
        has_output: Cell::new(true),
        frames: Vec::new(),
    }
}

type Change = ImageCaptureChange<()>;

fn object(client: u64, id: u32) -> ObjectHandle {
    ObjectHandle::synthetic(client, id, 1)
}

fn id(client: u64, id: u32) -> ObjectId {
    object(client, id).id().clone()
}

/// Makes the source `source` of the output, for `client`.
fn source(captures: &mut ImageCapture, core: &Core, client: u64, source: u32) {
    let request = SourceManagerRequest::CreateSource {
        id: NewObject::new(object(client, source)),
        output: id(client, 90),
    };
    captures.handle_source_manager_request(core, request);
}

/// Asks the session `session` of the source 10, with `options`.
fn session(
    captures: &mut ImageCapture,
    core: &Core,
    (client, session): (u64, u32),
    options: u32,
) -> Option<Change> {
    let request = ManagerRequest::CreateSession {
        id: NewObject::new(object(client, session)),
        source: id(client, 10),
        options,
    };
    captures.handle_manager_request(core, &object(client, 2), request)
}

fn frame(captures: &mut ImageCapture, session: u32, frame: u32) -> Option<Change> {
    let id = NewObject::new(object(1, frame));
    captures.handle_session_request(&object(1, session), SessionRequest::CreateFrame { id })
}

fn ask(
    captures: &mut ImageCapture,
    core: &Core,
    frame: u32,
    request: FrameRequest,
) -> Option<Change> {
    captures.handle_frame_request(core, &object(1, frame), request)
}

fn attach(buffer: u32) -> FrameRequest {
    let buffer = id(1, buffer);
    FrameRequest::AttachBuffer { buffer }
}

/// A session, the object 20, of client 1.
fn with_a_session(core: &Core) -> ImageCapture {
    let mut captures = ImageCapture::default();
    source(&mut captures, core, 1, 10);
    let began = session(&mut captures, core, (1, 20), 0);
    let expected = ImageCaptureChange::Began {
        session: id(1, 20),
        size: Some(SIZE),
        over: false,
    };
    assert_eq!(began, Some(expected));
    captures
}

/// The object and the code of a refusal.
fn refused(change: Option<Change>) -> (ObjectId, u32) {
    match change {
        Some(ImageCaptureChange::Refused(error)) => (error.object, error.code),
        change => panic!("not refused: {change:?}"),
    }
}

fn failed(frame: u32, reason: FailureReason) -> Option<Change> {
    Some(ImageCaptureChange::Failed(id(1, frame), reason))
}

#[test]
fn a_frame_asks_its_output_once_whatever_its_client_lets_go() {
    let core = core();
    let mut captures = with_a_session(&core);
    assert_eq!(frame(&mut captures, 20, 30), None);
    assert_eq!(ask(&mut captures, &core, 30, attach(91)), None);
    let asked = ask(&mut captures, &core, 30, FrameRequest::Capture);
    let expected = FrameAsked {
        frame: id(1, 30),
        session: id(1, 20),
        client: object(1, 30).client().clone(),
        output: OUTPUT,
        buffer: id(1, 91),
        with_pointer: false,
    };
    assert_eq!(asked, Some(ImageCaptureChange::Capture(expected, ())));

    // The session goes, and leaves its frame.
    let gone: Option<Change> = captures.object_destroyed(ObjectKind::Session, &id(1, 20));
    assert_eq!(gone, Some(ImageCaptureChange::SessionGone(id(1, 20))));
    let gone: Option<Change> = captures.object_destroyed(ObjectKind::Frame, &id(1, 30));
    assert_eq!(gone, Some(ImageCaptureChange::FrameGone(id(1, 30))));
    let gone: Option<Change> = captures.object_destroyed(ObjectKind::Source, &id(1, 10));
    assert_eq!((gone, captures.records()), (None, 0));
}

#[test]
fn a_frame_refuses_what_the_protocol_does_not_allow() {
    let core = core();
    let damage = |x, y, width, height| FrameRequest::DamageBuffer {
        x,
        y,
        width,
        height,
    };
    let cases: [(&[FrameRequest], u32); 7] = [
        (&[FrameRequest::Capture], 1),
        (&[damage(-1, 0, 1, 1)], 2),
        (&[damage(0, -1, 1, 1)], 2),
        (&[damage(0, 0, 0, 1)], 2),
        (&[damage(0, 0, 1, -1)], 2),
        (&[attach(91), FrameRequest::Capture, attach(91)], 3),
        (
            &[attach(91), FrameRequest::Capture, FrameRequest::Capture],
            3,
        ),
    ];
    for (requests, code) in cases {
        let mut captures = with_a_session(&core);
        frame(&mut captures, 20, 30);
        let mut answer = None;
        for request in requests {
            answer = ask(&mut captures, &core, 30, request.clone());
        }
        assert_eq!(refused(answer), (id(1, 30), code), "{requests:?}");
    }
}

#[test]
fn a_session_has_one_frame_at_a_time_and_known_options_alone() {
    let core = core();
    let mut captures = with_a_session(&core);
    frame(&mut captures, 20, 30);
    let second = frame(&mut captures, 20, 31);
    assert_eq!(refused(second), (id(1, 20), 1));

    let mut captures = with_a_session(&core);
    frame(&mut captures, 20, 30);
    // Not captured: the core knows nothing of it.
    let gone: Option<Change> = captures.object_destroyed(ObjectKind::Frame, &id(1, 30));
    assert_eq!((gone, frame(&mut captures, 20, 31)), (None, None));

    let unknown = session(&mut captures, &core, (1, 21), PAINT_CURSORS | 2);
    assert_eq!(refused(unknown), (id(1, 2), 1));
}

#[test]
fn a_frame_that_cannot_be_had_fails_and_says_why() {
    let core = core();
    let mut captures = with_a_session(&core);
    frame(&mut captures, 20, 30);
    ask(&mut captures, &core, 30, attach(92));
    let answer = ask(&mut captures, &core, 30, FrameRequest::Capture);
    assert_eq!(answer, failed(30, FailureReason::BufferConstraints));

    // The session's output goes, then the session itself.
    for session_goes in [false, true] {
        let mut captures = with_a_session(&core);
        frame(&mut captures, 20, 30);
        ask(&mut captures, &core, 30, attach(91));
        if session_goes {
            let _: Option<Change> = captures.object_destroyed(ObjectKind::Session, &id(1, 20));
        } else {
            assert_eq!(captures.end_sessions_of(OUTPUT), [id(1, 20)]);
            assert_eq!(captures.end_sessions_of(OUTPUT), []);
        }
        let answer = ask(&mut captures, &core, 30, FrameRequest::Capture);
        assert_eq!(answer, failed(30, FailureReason::Stopped));
    }
}

#[test]
fn a_session_without_an_output_or_past_the_bounds_is_over_at_once() {
    let mut core = core();
    let over = |session, size| {
        Some(ImageCaptureChange::Began {
            session: id(1, session),
            size,
            over: true,
        })
    };
    let mut captures = with_a_session(&core);
    core.has_output.set(false);
    assert_eq!(session(&mut captures, &core, (1, 21), 0), over(21, None));
    core.has_output.set(true);

    // It counts for nothing; with the first, three others may live, one of them as an abandoned frame.
    core.frames.push((object(1, 1).client().clone(), id(1, 99)));
    // This one's session counts for it already.
    core.frames.push((object(1, 1).client().clone(), id(1, 20)));
    for allowed in [22, 23] {
        let began = session(&mut captures, &core, (1, allowed), 0);
        assert_ne!(began, over(allowed, Some(SIZE)));
    }
    let past = session(&mut captures, &core, (1, 24), 0);
    assert_eq!(past, over(24, Some(SIZE)));
    // Those over are not looked through again, however many their client keeps.
    let live: Vec<_> = captures.live.iter().map(|live| &live.session).collect();
    assert_eq!(live, [&id(1, 20), &id(1, 22), &id(1, 23)]);

    // Another client has its own places, until all are taken.
    source(&mut captures, &core, 2, 10);
    assert!(captures.has_room(&core, object(2, 1).client()));
    for client in 3..6 {
        for _ in 0..4 {
            let owner = object(client, 1).client().clone();
            core.frames.push((owner, id(client, 99)));
        }
    }
    assert!(!captures.has_room(&core, object(2, 1).client()));
}

#[test]
fn a_cursors_session_is_over_and_given_once() {
    let core = core();
    let mut captures = ImageCapture::default();
    let request = ManagerRequest::CreatePointerCursorSession {
        id: NewObject::new(object(1, 40)),
    };
    let made = captures.handle_manager_request(&core, &object(1, 2), request);
    assert_eq!(made, None);
    let mut ask = |session| -> Option<Change> {
        let id = NewObject::new(object(1, session));
        let request = CursorSessionRequest::GetCaptureSession { id };
        captures.handle_cursor_session_request(&object(1, 40), request)
    };
    let expected = ImageCaptureChange::Began {
        session: id(1, 41),
        size: None,
        over: true,
    };
    assert_eq!(ask(41), Some(expected));
    assert_eq!(refused(ask(42)), (id(1, 40), 1));
}
