//! A finger, or several, that an agent puts on its seat's touchscreen
//! ([the rules](../../../../docs/rules/touch.md)), as the programs read them by `wl_touch`: through the
//! compositor, through MCP, and through `yuna msg call`. `session_lock.rs` holds the lock's part, and
//! `crates/yuna-seat` the rules alone.

use serde_json::json;
use yuna_clock::ClockMode;
use yuna_core::{AGENT_SEAT, Compositor, Error, FingerPlace, OutputMode, TouchStep};
use yuna_types::WindowId;

use crate::input_client::{InputClient, InputEvent};
use crate::input_net::{EXTENT, NOTHING, NOWHERE, SEAT, Scene, menu, told};
use crate::mcp::Mcp;
use crate::seats::{open, settle, windows_of};
use crate::{agents_compositor, assert_rests};

/// A seat with a touchscreen, whose one output is at `scale`.
fn scene(scale: f64) -> Scene {
    let mut compositor = agents_compositor();
    compositor
        .set_seat_has_touch(true)
        .expect("no program came yet");
    let mode = OutputMode::new(EXTENT.0, EXTENT.1, 60.0, scale).expect("a mode");
    let output = compositor.add_output(mode).expect("an output");
    Scene {
        compositor,
        seat: AGENT_SEAT,
        output,
    }
}

/// A program that reads touch, and its window.
fn program(scene: &mut Scene) -> (InputClient, WindowId) {
    let (mut program, window) = scene.program();
    program.take_touch(SEAT);
    scene.lines(&mut program);
    (program, window)
}

impl Scene {
    /// Finger `finger` at `(dx, dy)` past the point 10 units inside `window`'s corner.
    fn finger(&self, finger: u32, window: WindowId, by: (f64, f64)) -> FingerPlace {
        let (x, y) = self.place(window, by);
        FingerPlace {
            finger,
            output: Some(self.output),
            x,
            y,
        }
    }

    fn touch(&mut self, step: TouchStep<'_>) {
        self.compositor.touch(step).expect("a touch");
    }
}

/// Why `step` is refused, with nothing done.
fn refusal(compositor: &mut Compositor, step: TouchStep<'_>) -> String {
    let before = compositor.fingers();
    match compositor.touch(step) {
        Err(Error::Refused(why)) => {
            assert_eq!(compositor.fingers(), before, "{why}");
            why
        }
        other => panic!("{step:?}: {other:?}"),
    }
}

/// Down, slide past the window's edge, lift: the program reads the places in its window, in its own
/// units, whatever the output's scale.
#[test]
fn a_finger_slides_and_is_lifted() {
    for scale in [1.0, 1.5] {
        let mut scene = scene(scale);
        let (mut program, window) = program(&mut scene);
        scene.touch(TouchStep::Down(&[scene.finger(0, window, (0.0, 0.0))]));
        let [down] = &scene.compositor.fingers()[..] else {
            panic!("one finger");
        };
        assert_eq!((down.window, down.heard), (Some(window), true));
        assert_eq!(down.surface_position, Some((10.0, 10.0)));
        scene.touch(TouchStep::Move(&[scene.finger(0, window, (32.5, 5.0))]));
        // Off the window, on its own places still.
        scene.touch(TouchStep::Move(&[scene.finger(0, window, (-15.0, 0.0))]));
        scene.touch(TouchStep::Up(&[0]));
        assert_eq!(
            scene.lines(&mut program),
            [
                "finger 0 on window 0 at 10,10",
                "touch frame",
                "finger 0 at 42.5,15",
                "touch frame",
                "finger 0 at -5,10",
                "touch frame",
                "finger 0 lifted",
                "touch frame",
            ]
        );
        assert_eq!(scene.compositor.fingers(), []);
        // The pointer never moved.
        assert_eq!(scene.compositor.pointer().output, None);
    }
}

/// Two fingers that open a pinch: each step of both is one frame, whichever ends first.
#[test]
fn a_pinch_is_read_one_frame_a_step() {
    let mut scene = scene(1.5);
    let (mut program, window) = program(&mut scene);
    let both = |scene: &Scene, apart: f64| {
        [
            scene.finger(4, window, (100.0 - apart, 50.0)),
            scene.finger(9, window, (100.0 + apart, 50.0)),
        ]
    };
    scene.touch(TouchStep::Down(&both(&scene, 10.0)));
    scene.touch(TouchStep::Move(&both(&scene, 40.0)));
    scene.touch(TouchStep::Up(&[9, 4]));
    assert_eq!(
        scene.lines(&mut program),
        [
            "finger 0 on window 0 at 100,60",
            "finger 1 on window 0 at 120,60",
            "touch frame",
            "finger 0 at 70,60",
            "finger 1 at 150,60",
            "touch frame",
            "finger 1 lifted",
            "finger 0 lifted",
            "touch frame",
        ]
    );
}

/// A finger put down focuses the window under it, and the others stay with theirs.
#[test]
fn a_finger_focuses_its_window() {
    let mut scene = scene(1.0);
    let (mut first, one) = program(&mut scene);
    let (mut second, two) = program(&mut scene);
    settle(&mut scene.compositor);
    scene.forget(&mut [&mut first, &mut second]);
    assert_eq!(scene.compositor.keyboard_window(), Some(two));
    scene.touch(TouchStep::Down(&[scene.finger(0, one, (0.0, 0.0))]));
    settle(&mut scene.compositor);
    assert_eq!(scene.compositor.keyboard_window(), Some(one));
    scene.touch(TouchStep::Down(&[scene.finger(1, two, (0.0, 0.0))]));
    settle(&mut scene.compositor);
    assert_eq!(scene.compositor.keyboard_window(), Some(two));
    let touches = |lines: Vec<String>| -> Vec<String> {
        let mut lines = lines;
        lines.retain(|line| line.contains("finger") || line.contains("touch"));
        lines
    };
    for (program, finger) in [(&mut first, 0), (&mut second, 1)] {
        let told = touches(scene.lines(program));
        let down = format!("finger {finger} on window 0 at 10,10");
        assert_eq!(told, [down.as_str(), "touch frame"]);
    }
}

/// A finger opens a menu with its press; one put elsewhere closes it.
#[test]
fn a_menu_opens_by_a_finger_and_closes_by_another() {
    let mut scene = scene(1.0);
    let (mut program, window) = program(&mut scene);
    scene.touch(TouchStep::Down(&[scene.finger(0, window, (0.0, 0.0))]));
    program.roundtrip(&mut scene.compositor);
    let pressed = program
        .take_events()
        .into_iter()
        .find_map(|event| match event {
            InputEvent::TouchDown { serial, .. } => Some(serial),
            _ => None,
        });
    scene.touch(TouchStep::Up(&[0]));
    let popup = menu(&mut scene, &mut program, (100, 100), pressed);
    settle(&mut scene.compositor);
    assert!(!program.client.popup(popup).done);
    scene.lines(&mut program);
    scene.touch(TouchStep::Down(&[scene.finger(0, window, (100.0, 100.0))]));
    let lines = scene.lines(&mut program);
    assert_eq!(lines, ["finger 0 on popup 0 at 10,10", "touch frame"]);
    assert!(!program.client.popup(popup).done);
    let nowhere = FingerPlace {
        finger: 1,
        output: Some(scene.output),
        x: NOWHERE.0,
        y: NOWHERE.1,
    };
    scene.touch(TouchStep::Down(&[nowhere]));
    scene.lines(&mut program);
    assert!(program.client.popup(popup).done);
}

/// Of two fingers put down at once, the first closes the menu that the second is over: the second is
/// then on the window beneath.
#[test]
fn a_finger_that_closes_a_menu_bares_what_the_next_is_put_on() {
    let mut scene = scene(1.0);
    let (mut program, window) = program(&mut scene);
    let (mut other, elsewhere) = self::program(&mut scene);
    scene.touch(TouchStep::Down(&[scene.finger(0, window, (0.0, 0.0))]));
    program.roundtrip(&mut scene.compositor);
    let pressed = program
        .take_events()
        .into_iter()
        .find_map(|event| match event {
            InputEvent::TouchDown { serial, .. } => Some(serial),
            _ => None,
        });
    scene.touch(TouchStep::Up(&[0]));
    let popup = menu(&mut scene, &mut program, (100, 100), pressed);
    settle(&mut scene.compositor);
    scene.forget(&mut [&mut program, &mut other]);
    let both = [
        scene.finger(0, elsewhere, (0.0, 0.0)),
        scene.finger(1, window, (100.0, 100.0)),
    ];
    scene.touch(TouchStep::Down(&both));
    let lines = scene.lines(&mut program);
    assert!(program.client.popup(popup).done);
    let on_window = "finger 1 on window 0 at 110,110".to_owned();
    assert!(lines.contains(&on_window), "{lines:?}");
}

/// The window under a finger closes, then its program goes: each is told, or nobody is, and the finger
/// is down on nothing until it is lifted.
#[test]
fn a_finger_outlives_its_window_and_its_program() {
    let mut scene = scene(1.0);
    let (mut program, window) = program(&mut scene);
    scene.touch(TouchStep::Down(&[scene.finger(0, window, (0.0, 0.0))]));
    scene.lines(&mut program);
    program.client.close(0);
    program.client.state.windows[0].surface.destroy();
    let lines = scene.lines(&mut program);
    let lifted = lines.iter().filter(|line| *line == "finger 0 lifted");
    assert_eq!(lifted.count(), 1, "{lines:?}");
    let [down] = &scene.compositor.fingers()[..] else {
        panic!("one finger");
    };
    assert_eq!((down.window, down.heard), (None, false));
    let again = scene.window(&mut program);
    scene.touch(TouchStep::Down(&[scene.finger(1, again, (0.0, 0.0))]));
    drop(program);
    settle(&mut scene.compositor);
    scene.touch(TouchStep::Up(&[0, 1]));
    assert_eq!(scene.compositor.fingers(), []);
}

/// Every refusal leaves the fingers as they were, those that the call names first included, and tells
/// the programs nothing.
#[test]
fn a_call_is_done_whole_or_not_at_all() {
    let mut scene = scene(1.0);
    let (mut program, window) = program(&mut scene);
    let at = |finger: u32| scene.finger(finger, window, (0.0, 0.0));
    let (zero, one, two) = (at(0), at(1), at(2));
    let off = FingerPlace { x: 5_000.0, ..one };
    let nan = FingerPlace { y: f64::NAN, ..one };
    let many: Vec<FingerPlace> = (1..=u32::try_from(yuna_core::MAX_FINGERS).expect("a few"))
        .map(|finger| FingerPlace { finger, ..one })
        .collect();
    scene.touch(TouchStep::Down(&[zero]));
    scene.lines(&mut program);
    for (step, why) in [
        (TouchStep::Down(&[one, zero]), "finger 0 is down already"),
        (TouchStep::Down(&[one, one]), "finger 1 is named twice"),
        (TouchStep::Down(&[two, off]), "is off output"),
        (TouchStep::Down(&[nan]), "is off output"),
        (TouchStep::Down(&many), "16 fingers down at most"),
        (TouchStep::Down(&[]), "no finger"),
        (TouchStep::Move(&[zero, one]), "finger 1 is not down"),
        (TouchStep::Up(&[0, 1]), "finger 1 is not down"),
    ] {
        let refused = refusal(&mut scene.compositor, step);
        assert!(refused.contains(why), "{step:?}: {refused}");
    }
    assert_eq!(scene.lines(&mut program), NOTHING);
    scene.touch(TouchStep::Cancel);
    assert_eq!(scene.lines(&mut program), ["touch cancelled"]);
    let refused = refusal(&mut scene.compositor, TouchStep::Cancel);
    assert!(refused.contains("no finger"), "{refused}");
}

/// A seat has no touchscreen unless its maker asks, before its first program: `wl_seat` announces
/// none, and a touch is refused with what to do.
#[test]
fn a_seat_has_a_touchscreen_only_if_asked() {
    let mut with = scene(1.0);
    let (program, _) = with.program();
    assert!(program.is_told_of_touch(SEAT));

    let mut scene = Scene::new();
    let (program, window) = scene.program();
    assert!(!program.is_told_of_touch(SEAT));
    let finger = [scene.finger(0, window, (0.0, 0.0))];
    let refused = refusal(&mut scene.compositor, TouchStep::Down(&finger));
    assert!(refused.contains("--touch"), "{refused}");
    let late = scene.compositor.set_seat_has_touch(true);
    assert!(matches!(late, Err(Error::Refused(_))), "{late:?}");
}

/// A program that reads no touch is told nothing, and the caller is told that.
#[test]
fn a_program_that_reads_no_touch_is_not_heard() {
    let mut scene = scene(1.0);
    let (mut program, window) = scene.program();
    scene.touch(TouchStep::Down(&[scene.finger(0, window, (0.0, 0.0))]));
    let [down] = &scene.compositor.fingers()[..] else {
        panic!("one finger");
    };
    assert_eq!((down.window, down.heard), (Some(window), false));
    assert_eq!(told(&mut program), NOTHING);
    // One that begins to read hears of the next touch, not of this one's end.
    program.take_touch(SEAT);
    scene.lines(&mut program);
    scene.touch(TouchStep::Move(&[scene.finger(0, window, (5.0, 5.0))]));
    assert_eq!(scene.lines(&mut program), NOTHING);
    assert!(!scene.compositor.fingers()[0].heard);
    scene.touch(TouchStep::Up(&[0]));
    assert_eq!(scene.lines(&mut program), NOTHING);
}

/// A finger that stays down wakes nothing.
#[test]
fn a_seat_at_rest_under_a_finger_does_not_wake() {
    let mut scene = scene(1.0);
    let (mut program, window) = program(&mut scene);
    scene.touch(TouchStep::Down(&[scene.finger(0, window, (0.0, 0.0))]));
    settle(&mut scene.compositor);
    scene.lines(&mut program);
    assert_rests(&mut scene.compositor);
}

/// Through MCP: a tap, a pinch of two fingers, and where each finger is, told; without a touchscreen,
/// what to do.
#[test]
fn an_agent_taps_and_pinches() {
    let mut mcp = Mcp::new(ClockMode::Manual);
    let create = |touch: bool| {
        json!({"action": "create", "width": 1920, "height": 1080, "rate": 60, "scale": 1.5,
               "touch": touch})
    };
    let created = mcp.call("seat", create(true));
    let seat = created["json"]["seat"].as_u64().expect("a handle");
    let mut program = InputClient::connect(mcp.server.compositor(), &format!("agent-{seat}"));
    open(&mut program, mcp.server.compositor());
    program.take_touch(&format!("agent-{seat}"));
    settle(mcp.server.compositor());
    program.roundtrip(mcp.server.compositor());
    program.take_events();
    let window = windows_of(mcp.server.compositor())[0].0;

    let tap = json!({"action": "tap", "seat": seat, "x": 100, "y": 80});
    let tapped = mcp.call("touch", tap);
    let finger = &tapped["json"]["fingers"][0];
    assert_eq!(finger["down"], json!(false), "{tapped}");
    assert_eq!(finger["window"], json!(window));
    assert_eq!(
        (&finger["x"], &finger["heard"]),
        (&json!(100.0), &json!(true))
    );
    assert!(tapped["json"]["call"].is_u64());
    program.roundtrip(mcp.server.compositor());
    // The window's corner is at (16, 16), and its program draws at a scale of 1.
    let corner = &finger["surface_position"];
    assert_eq!(corner, &json!({"x": 84.0, "y": 64.0}), "{tapped}");
    let tap = [
        "finger 0 on window 0 at 84,64",
        "touch frame",
        "finger 0 lifted",
        "touch frame",
    ];
    assert_eq!(told(&mut program), tap);

    let one = |action: &str, x: f64| json!({"action": action, "seat": seat, "x": x, "y": 80});
    mcp.call("touch", one("down", 100.0));
    mcp.call("touch", one("move", 130.5));
    mcp.call("touch", json!({"action": "up", "seat": seat}));
    program.roundtrip(mcp.server.compositor());
    let slide = [
        "finger 0 on window 0 at 84,64",
        "touch frame",
        "finger 0 at 114.5,64",
        "touch frame",
        "finger 0 lifted",
        "touch frame",
    ];
    assert_eq!(told(&mut program), slide);

    let step = |action: &str, left: f64, right: f64| {
        json!({"action": action, "seat": seat, "fingers": [
            {"finger": 0, "x": left, "y": 80}, {"finger": 1, "x": right, "y": 80}
        ]})
    };
    mcp.call("touch", step("down", 90.0, 110.0));
    let moved = mcp.call("touch", step("move", 60.0, 140.0));
    let fingers = moved["json"]["fingers"].as_array().expect("a list");
    assert_eq!(fingers.len(), 2, "{moved}");
    assert_eq!(fingers[1]["x"], json!(140.0));
    let up = json!({"action": "up", "seat": seat, "fingers": [{"finger": 1}]});
    let lifted = mcp.call("touch", up);
    let down = |index: usize| &lifted["json"]["fingers"][index]["down"];
    assert_eq!((down(0), down(1)), (&json!(true), &json!(false)));
    let got = mcp.call("touch", json!({"action": "get", "seat": seat}));
    assert_eq!(got["json"]["fingers"].as_array().map(Vec::len), Some(1));
    mcp.call("touch", json!({"action": "cancel", "seat": seat}));
    program.roundtrip(mcp.server.compositor());
    let pinch = [
        "finger 0 on window 0 at 74,64",
        "finger 1 on window 0 at 94,64",
        "touch frame",
        "finger 0 at 44,64",
        "finger 1 at 124,64",
        "touch frame",
        "finger 1 lifted",
        "touch frame",
        "touch cancelled",
    ];
    assert_eq!(told(&mut program), pinch);

    let mut mcp = Mcp::new(ClockMode::Manual);
    let created = mcp.call("seat", create(false));
    let seat = &created["json"]["seat"];
    let refused = mcp.call(
        "touch",
        json!({"action": "tap", "seat": seat, "x": 1, "y": 1}),
    );
    assert_eq!(refused["isError"], json!(true));
    let why = refused["content"][0]["text"].as_str().expect("why");
    assert!(why.contains("`seat create` with `touch` true"), "{why}");
}
