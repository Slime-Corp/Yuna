use yuna_wayland::NewObject;

use super::*;

const OUTPUT: OutputId = OutputId(7);
const PART: PixelRect = PixelRect {
    x: 0,
    y: 0,
    width: 640,
    height: 360,
};

/// A core with one output, whose `wl_output` is object 90, and one buffer that fits, object 91.
struct Core {
    has_room: bool,
    takes_dmabufs: bool,
}

const CORE: Core = Core {
    has_room: true,
    takes_dmabufs: true,
};

impl WlrScreencopyView for Core {
    type Buffer = ();

    fn frame_source(&self, output: &ObjectId, _: Option<Region>) -> Option<(OutputId, PixelRect)> {
        (output.protocol_id() == 90).then_some((OUTPUT, PART))
    }

    fn copies_into_dmabufs(&self) -> bool {
        self.takes_dmabufs
    }

    fn frame_buffer(&self, buffer: &ObjectId, _: PixelRect) -> Option<()> {
        (buffer.protocol_id() == 91).then_some(())
    }

    fn has_room(&self, _: &ClientId) -> bool {
        self.has_room
    }
}

type Change = WlrScreencopyChange<()>;

fn object(id: u32) -> ObjectHandle {
    ObjectHandle::synthetic(1, id, 3)
}

fn id(id: u32) -> ObjectId {
    object(id).id().clone()
}

/// Asks the manager 2 for the frame `frame`, of `version`, of the output `output`.
fn capture(
    frames: &mut WlrScreencopy,
    core: &Core,
    (frame, version): (u32, u32),
    output: u32,
) -> [Option<FrameEvent>; 3] {
    let request = ManagerRequest::CaptureOutput {
        id: NewObject::new(ObjectHandle::synthetic(1, frame, version)),
        output: id(output),
        region: None,
        with_cursors: true,
    };
    match frames.handle_manager_request(core, &object(2), request) {
        Some(WlrScreencopyChange::Began(began, told)) if began == id(frame) => told,
        change => panic!("not begun: {change:?}"),
    }
}

fn copy(frames: &mut WlrScreencopy, core: &Core, frame: u32, buffer: u32) -> Option<Change> {
    let request = FrameRequest::Copy {
        buffer: id(buffer),
        with_damage: true,
    };
    frames.handle_frame_request(core, &object(frame), request)
}

fn refused(change: Option<Change>) -> (ObjectId, u32) {
    match change {
        Some(WlrScreencopyChange::Refused(error)) => (error.object, error.code),
        change => panic!("not refused: {change:?}"),
    }
}

#[test]
fn a_frame_is_told_what_its_version_knows() {
    let mut frames = WlrScreencopy::default();
    let buffer = FrameEvent::Buffer {
        format: 1,
        width: 640,
        height: 360,
        stride: 2560,
    };
    let dmabuf = FrameEvent::LinuxDmabuf {
        format: 0x3432_5258,
        width: 640,
        height: 360,
    };
    let told = capture(&mut frames, &CORE, (10, 2), 90);
    assert_eq!(told, [Some(buffer.clone()), None, None]);
    let told = capture(&mut frames, &CORE, (11, 3), 90);
    let done = Some(FrameEvent::BufferDone);
    assert_eq!(told, [Some(buffer.clone()), Some(dmabuf), done.clone()]);
    let without = Core {
        takes_dmabufs: false,
        ..CORE
    };
    let told = capture(&mut frames, &without, (12, 3), 90);
    assert_eq!(told, [Some(buffer), None, done]);
}

#[test]
fn a_frame_is_copied_once_into_a_buffer_that_fits() {
    let mut frames = WlrScreencopy::default();
    capture(&mut frames, &CORE, (10, 3), 90);
    let asked = CopyAsked {
        frame: id(10),
        client: object(10).client().clone(),
        region: CopiedRegion {
            manager: id(2),
            output: OUTPUT,
            part: PART,
            with_pointer: true,
        },
        buffer: id(91),
        with_damage: true,
    };
    let copied = copy(&mut frames, &CORE, 10, 91);
    assert_eq!(copied, Some(WlrScreencopyChange::Copy(asked, ())));
    assert_eq!(refused(copy(&mut frames, &CORE, 10, 91)), (id(10), 0));

    capture(&mut frames, &CORE, (11, 3), 90);
    assert_eq!(refused(copy(&mut frames, &CORE, 11, 92)), (id(11), 1));

    capture(&mut frames, &CORE, (12, 3), 90);
    let full = Core {
        has_room: false,
        ..CORE
    };
    let failed = copy(&mut frames, &full, 12, 91);
    assert_eq!(failed, Some(WlrScreencopyChange::Failed(id(12))));
}

/// One of an output that is gone fails as it is made, and again if it is copied, whatever the buffer.
#[test]
fn a_frame_of_nothing_fails() {
    let mut frames = WlrScreencopy::default();
    let told = capture(&mut frames, &CORE, (10, 3), 89);
    assert_eq!(told, [Some(FrameEvent::Failed), None, None]);
    let failed = copy(&mut frames, &CORE, 10, 92);
    assert_eq!(failed, Some(WlrScreencopyChange::Failed(id(10))));
}

#[test]
fn a_manager_is_over_with_the_last_of_it_and_its_frames() {
    let mut frames = WlrScreencopy::default();
    let gone = |frames: &mut WlrScreencopy, kind, object| -> Option<Change> {
        frames.object_destroyed(kind, &id(object))
    };
    let over = |frame, manager| Some(WlrScreencopyChange::Gone { frame, manager });
    capture(&mut frames, &CORE, (10, 3), 90);
    capture(&mut frames, &CORE, (11, 3), 90);
    copy(&mut frames, &CORE, 10, 91);
    let first = gone(&mut frames, ObjectKind::Frame, 10);
    assert_eq!(first, over(Some(id(10)), None));
    assert_eq!(gone(&mut frames, ObjectKind::Manager, 2), None);
    // It asked nothing, and was the last.
    let last = gone(&mut frames, ObjectKind::Frame, 11);
    assert_eq!((last, frames.records()), (over(None, Some(id(2))), 0));

    // The manager last.
    capture(&mut frames, &CORE, (10, 3), 90);
    assert_eq!(gone(&mut frames, ObjectKind::Frame, 10), None);
    let last = gone(&mut frames, ObjectKind::Manager, 2);
    assert_eq!((last, frames.records()), (over(None, Some(id(2))), 0));
    // One that made no frame left nothing to forget.
    assert_eq!(gone(&mut frames, ObjectKind::Manager, 3), None);
}
