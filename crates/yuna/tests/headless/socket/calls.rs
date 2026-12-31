//! The tools' calls through the IPC socket: a script does on an agent's seat what the agent does
//! through MCP, with the same tools, and nowhere else.

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_data_device::WlDataDevice;
use wayland_client::protocol::wl_data_device_manager::WlDataDeviceManager;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};

use super::*;
use crate::input_client::{InputClient, InputEvent};

/// The names of MCP's tools.
fn tools() -> Vec<String> {
    let tools = yuna_mcp::tool_definitions();
    let tools = tools.as_array().expect("a list of tools");
    tools
        .iter()
        .map(|tool| tool["name"].as_str().expect("a name").to_owned())
        .collect()
}

fn call(tool: &str, arguments: Value) -> String {
    json!({ "kind": "call", "tool": tool, "arguments": arguments }).to_string()
}

/// On the owner's seat, no tool runs: each is refused, whatever it asks, by the socket and by
/// `yuna msg call`, which exits with 1. The reads go on.
#[test]
fn every_tool_is_refused_on_the_owners_seat() {
    let yuna = Yuna::start_owners("owner-calls");
    let mut asker = Asker::connect(&yuna.socket);
    let tools = tools();
    assert_eq!(tools.len(), 15, "{tools:?}");
    for tool in &tools {
        for arguments in [json!({}), json!({ "action": "list" }), json!({ "seat": 1 })] {
            let refused = asker.ask(&call(tool, arguments));
            assert_reply_held("call", &refused);
            assert_eq!(refused["refused"]["reason"], "agent_seat_only", "{tool}");
        }
        let output =
            yuna.msg(&["call", tool, "--to", "/dev/null"][..if tool == "capture" { 4 } else { 2 }]);
        let said = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{tool}: {said}");
        assert!(said.contains("an agent's seat alone"), "{tool}: {said}");
    }
    let exits = asker.ask(r#"{"kind":"subscribe","kinds":["program_exited"]}"#);
    assert_eq!(exits["error"]["reason"], "invalid_value", "{exits}");
    assert_eq!(
        asker.ask(r#"{"kind":"version"}"#)["ok"]["protocol"],
        PROTOCOL
    );
    yuna.stop();
}

/// A script's call answers with what the tool answers MCP, its seat left out or given; a tool's
/// failure, a tool Yuna does not have, another seat and the seat's own making or closing are
/// refused, and the connection goes on.
#[test]
fn a_script_calls_the_tools_of_its_seat() {
    let yuna = Yuna::start("calls", &["--output", "640x480@60,1"], &[]);
    let mut asker = Asker::connect(&yuna.socket);
    let seat = asker.ask(&call("seat", json!({ "action": "list" })));
    let seat = &seat["ok"]["seats"][0];
    assert_eq!(seat["seat"], json!(AGENT_SEAT.0), "{seat}");
    assert_eq!(seat["yuna_socket"], json!(yuna.socket), "{seat}");
    assert_eq!(seat["socket"], json!(yuna.wayland), "{seat}");

    for arguments in [
        json!({ "action": "move", "output": 1, "x": 30, "y": 40 }),
        json!({ "action": "move", "output": 1, "x": 30, "y": 40, "seat": AGENT_SEAT.0 }),
    ] {
        let moved = asker.ask(&call("pointer", arguments));
        assert_eq!(moved["ok"]["pointer"]["x"], json!(30.0), "{moved}");
    }
    for (tool, arguments, reason) in [
        (
            "pointer",
            json!({ "action": "move", "seat": 9, "output": 1, "x": 1, "y": 1 }),
            "call_failed",
        ),
        ("pointer", json!({ "action": "fly" }), "call_failed"),
        ("seat", json!({ "action": "create" }), "call_failed"),
        (
            "seat",
            json!({ "action": "close", "seat": AGENT_SEAT.0 }),
            "call_failed",
        ),
        ("paint", json!({}), "unknown_tool"),
    ] {
        let refused = asker.ask(&call(tool, arguments));
        assert_reply_held("call", &refused);
        assert_eq!(refused["refused"]["reason"], reason, "{refused}");
    }

    // A capture's image goes to a file whole, and its description to the script.
    let file = yuna.folder.join("capture.png");
    let captured = yuna.msg(&["call", "capture", "--to", file.to_str().expect("UTF-8")]);
    let (described, said) = printed(&captured);
    assert!(captured.status.success(), "{said}");
    let png = fs::read(&file).expect("the capture's file");
    assert_eq!(described["png_bytes"], json!(png.len()));
    let decoder = png::Decoder::new(io::Cursor::new(png));
    let image = decoder.read_info().expect("a PNG");
    assert_eq!((image.info().width, image.info().height), (640, 480));
    yuna.stop();
}

/// Calls sent at once are answered one after the other, in order, a call that waits holding back
/// those after it on its connection and no other's; an input ended after its last request still
/// gets its answers.
#[test]
fn calls_on_a_connection_are_answered_in_order() {
    let yuna = Yuna::start("call-order", &[], &[]);
    let mut slow = Asker::connect(&yuna.socket);
    let waiting = call("windows", json!({ "app_id": "never", "wait_ms": 1500 }));
    let version = r#"{"kind":"version"}"#;
    let list = call("seat", json!({ "action": "list" }));
    let sent = Instant::now();
    write!(
        slow.writer,
        "{waiting}\n{version}\n{list}\n{waiting}\n{version}\n"
    )
    .expect("sent");
    slow.writer
        .shutdown(Shutdown::Write)
        .expect("its input ends");

    let mut quick = Asker::connect(&yuna.socket);
    assert!(quick.ask(&list)["ok"]["seats"].is_array());
    assert!(
        sent.elapsed() < Duration::from_millis(1500),
        "another connection waited"
    );

    assert_eq!(slow.reply()["ok"]["timed_out"], json!(true));
    assert!(sent.elapsed() >= Duration::from_millis(1500));
    assert!(slow.reply()["ok"]["version"].is_string());
    assert!(slow.reply()["ok"]["seats"].is_array());
    assert_eq!(slow.reply()["ok"]["timed_out"], json!(true));
    assert!(slow.reply()["ok"]["version"].is_string());
    assert!(slow.closed(), "closed once answered");
    yuna.stop();
}

/// A script that leaves before its answer has its call dropped, so that its place is free, whatever
/// it did after it asked: sent nothing more, sent another line, which waits its turn, or ended its
/// input. As many calls as may wait at once are asked after each: all come to wait.
#[test]
fn a_script_that_leaves_drops_its_call() {
    let yuna = Yuna::start("call-left", &[], &[]);
    let waiting = call("windows", json!({ "app_id": "never", "wait_ms": 50_000 }));
    // Those that left may still hold their connections: Yuna sees them go in its own time.
    let connect = || {
        yuna.wait_for("a free connection", || {
            let mut asker = Asker::connect(&yuna.socket);
            writeln!(asker.writer, r#"{{"kind":"version"}}"#).ok()?;
            let mut line = String::new();
            asker.reader.read_line(&mut line).ok()?;
            line.starts_with(r#"{"ok""#).then_some(asker)
        })
    };
    // Each reserves its answer's longest line, some 1 MiB: a little less than may wait at once.
    let at_once = yuna_mcp::MAX_PROMISED / (1 << 20) - 2;
    enum Then {
        Nothing,
        AnotherLine,
        InputEnded,
    }
    for then in [
        Then::Nothing,
        Then::AnotherLine,
        Then::InputEnded,
        Then::Nothing,
    ] {
        let mut asking: Vec<Asker> = (0..at_once).map(|_| connect()).collect();
        for asker in &mut asking {
            writeln!(asker.writer, "{waiting}").expect("sent");
        }
        // One refused asks again: Yuna may not have seen the last of those before leave. A place
        // kept is given back when its call ends by itself, after 50 s: too late to pass.
        let asked = Instant::now();
        yuna.wait_for("a place for each call", || {
            // Its call runs before what follows comes, and a refused one has its reply by then.
            assert!(connect().ask(r#"{"kind":"version"}"#)["ok"].is_object());
            let mut all_wait = true;
            for asker in &mut asking {
                if let Some(refusal) = asker.reply_come() {
                    assert!(refusal["refused"].is_object(), "{refusal}");
                    assert!(
                        asked.elapsed() < Duration::from_secs(20),
                        "a script that left keeps its place: {refusal}"
                    );
                    writeln!(asker.writer, "{waiting}").expect("sent");
                    all_wait = false;
                }
            }
            all_wait.then_some(())
        });
        for asker in &mut asking {
            match then {
                Then::Nothing => {}
                Then::AnotherLine => {
                    writeln!(asker.writer, r#"{{"kind":"version"}}"#).expect("sent");
                }
                Then::InputEnded => asker.writer.shutdown(Shutdown::Write).expect("ended"),
            }
        }
        // Served after them all: what would answer them has by then.
        assert!(connect().ask(r#"{"kind":"version"}"#)["ok"].is_object());
        for asker in &mut asking {
            assert_eq!(asker.reply_come(), None);
        }
    }
    yuna.stop();
}

/// A program a script starts runs on the seat, its exit told to who subscribes; one still running
/// when Yuna stops ends with it, and leaves no folder.
#[test]
fn a_program_a_script_starts_ends_with_yuna() {
    let yuna = Yuna::start("call-programs", &[], &[]);
    let mut events = Asker::connect(&yuna.socket);
    let kinds = json!(["program_exited"]);
    writeln!(
        events.writer,
        "{}",
        json!({ "kind": "subscribe", "kinds": kinds })
    )
    .expect("sent");
    while events.reply()["kind"] != json!("synced") {}

    let started = yuna.msg(&["call", "spawn", "start", "--", "sh", "-c", "exit 3"]);
    // It may have ended before the answer was written.
    let (started, said) = printed(&started);
    assert!(started["program"]["id"].is_u64(), "{started} {said}");
    let exited = events.reply();
    socket_contract::assert_message_held(&exited);
    assert_eq!(exited["program"], started["program"]["id"]);
    assert_eq!(exited["exit_code"], json!(3));

    let long = yuna.msg(&["call", "spawn", "start", "--", "sleep", "1000"]);
    let (long, _) = printed(&long);
    assert_eq!(long["program"]["state"], json!("running"), "{long}");
    let pid = long["program"]["pid"].as_i64().expect("its pid") as i32;
    let alive = |pid: i32| {
        fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|line| line.starts_with(b"sleep"))
    };
    // Its process bears its program's name once it runs it, which may come after the answer.
    let patience = Instant::now() + PATIENCE;
    while !alive(pid) {
        assert!(Instant::now() < patience, "`sleep` never ran");
        std::thread::sleep(Duration::from_millis(5));
    }
    let runtime = yuna.folder.join("runtime");
    let left = || -> Vec<_> {
        let entries = fs::read_dir(&runtime).expect("the runtime folder");
        entries
            .map(|entry| entry.expect("an entry").file_name())
            .collect()
    };
    assert!(
        left()
            .iter()
            .any(|name| name.to_string_lossy().starts_with("yuna-mcp-"))
    );
    let mut yuna = yuna;
    yuna_run::stop_on_sigterm(&mut yuna.child, &yuna.log).expect("Yuna stops");
    assert!(!alive(pid), "a program outlived Yuna");
    assert!(
        !left()
            .iter()
            .any(|name| name.to_string_lossy().starts_with("yuna-mcp-")),
        "{:?}",
        left()
    );
}

/// A program that may start drags: it has a data device, whose events it ignores.
struct MayDrag;

impl Dispatch<WlRegistry, GlobalListContents> for MayDrag {
    fn event(
        _: &mut MayDrag,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<MayDrag>,
    ) {
    }
}
delegate_noop!(MayDrag: ignore WlSeat);
delegate_noop!(MayDrag: ignore WlDataDevice);
delegate_noop!(MayDrag: WlDataDeviceManager);

/// A `release` that waits for a drag holds back the calls that come after it, those of the other
/// scripts too: the pointer that they move holds the button no more. It is done though its script
/// left meanwhile.
#[test]
fn a_call_waits_for_another_scripts_release_that_waits() {
    let yuna = Yuna::start("call-release", &["--output", "640x480@60,1"], &[]);
    let (mut client, _) = open_window(&yuna, (300, 300));
    let (globals, queue) =
        registry_queue_init::<MayDrag>(client.connection()).expect("the globals");
    let qh = queue.handle();
    let seat: WlSeat = globals.bind(&qh, 1..=5, ()).expect("wl_seat");
    let manager: WlDataDeviceManager = globals.bind(&qh, 1..=3, ()).expect("a manager");
    let _device = manager.get_data_device(&seat, &qh, ());
    client.roundtrip_with_process();

    let act = |action: &str, at: u32| {
        let place = json!({ "action": action, "x": at, "y": at, "watch_ms": 0 });
        call("pointer", place)
    };
    let mut first = Asker::connect(&yuna.socket);
    let mut second = Asker::connect(&yuna.socket);
    let pressed = yuna.wait_for("the window under the pointer", || {
        let there = first.ask(&act("move", 100));
        there["ok"]["pointer"]["window"].as_u64()
    });
    assert_eq!(pressed, 1);
    let pressed = first.ask(&act("press", 100));
    assert_eq!(
        pressed["ok"]["pointer"]["buttons"],
        json!(["left"]),
        "{pressed}"
    );
    let sent = Instant::now();
    writeln!(first.writer, "{}", act("release", 120)).expect("sent");
    // Answered in a round that read the release too, which then waits for a drag to start.
    assert!(second.ask(r#"{"kind":"version"}"#)["ok"].is_object());
    let moved = second.ask(&act("move", 150));
    assert_eq!(moved["ok"]["pointer"]["buttons"], json!([]), "{moved}");
    assert!(
        sent.elapsed() >= Duration::from_millis(200),
        "it did not wait"
    );
    let released = first.reply();
    assert_eq!(released["ok"]["pointer"]["x"], json!(120.0), "{released}");

    first.ask(&act("press", 100));
    writeln!(first.writer, "{}", act("release", 120)).expect("sent");
    assert!(second.ask(r#"{"kind":"version"}"#)["ok"].is_object());
    drop(first);
    let moved = second.ask(&act("move", 150));
    assert_eq!(moved["ok"]["pointer"]["buttons"], json!([]), "{moved}");
    yuna.stop();
}

/// Fingers put by a script on a seat started with `--touch`, one alone and two at once, are read by a
/// program at the place given; the same script on a seat without is told what to do.
#[test]
fn a_script_touches() {
    let output = ["--output", "960x720@60,1.5"];
    let yuna = Yuna::start("call-touch", &[&output[..], &["--touch"]].concat(), &[]);
    let mut program = InputClient::connect_to_process(&yuna.wayland, "agent-2");
    program.take_touch("agent-2");
    let window = program.client.create_window();
    program.client.commit(window);
    program.roundtrip_with_process();
    let asked = program.client.window(window).configures.last().cloned();
    let asked = asked.expect("a first configure");
    program.client.ack(window);
    program
        .client
        .attach(window, asked.width, asked.height, RED);
    program.client.commit(window);
    program.roundtrip_with_process();
    let touch = |action: &str, arguments: &[&str]| -> Value {
        let call = ["call", "touch", action, "--watch-ms", "0"];
        yuna.msg_json(&[&call[..], arguments].concat())["ok"].clone()
    };
    let one = |action: &str, x: &str| touch(action, &["--x", x, "--y", "100"]);
    yuna.wait_for("the window under the finger", || {
        let tapped = one("tap", "200");
        tapped["fingers"][0]["window"].as_u64()
    });
    program.roundtrip_with_process();
    program.state.events.clear();
    let corner = {
        let down = one("down", "200");
        let place = &down["fingers"][0];
        assert_eq!(place["heard"], json!(true), "{down}");
        let at = |side: &str| place["surface_position"][side].as_f64().expect("a place");
        (at("x"), at("y"))
    };
    touch("up", &[]);
    let two = |action: &str, left: &str, right: &str| {
        touch(action, &["--fingers", left, "--fingers", right])
    };
    two("down", "finger=0,x=190,y=100", "finger=1,x=210,y=100");
    two("move", "finger=0,x=150,y=100", "finger=1,x=250,y=100");
    let lifted = two("up", "finger=0", "finger=1");
    assert_eq!(lifted["fingers"][1]["down"], json!(false), "{lifted}");
    program.roundtrip_with_process();
    let touches: Vec<(i32, f64, f64)> = program
        .take_events()
        .into_iter()
        .filter_map(|event| match event {
            InputEvent::TouchDown { finger, x, y, .. }
            | InputEvent::TouchMotion { finger, x, y } => Some((finger, x, y)),
            _ => None,
        })
        .collect();
    let (x, y) = corner;
    let expected = [
        (0, x, y),
        (0, x - 10.0, y),
        (1, x + 10.0, y),
        (0, x - 50.0, y),
        (1, x + 50.0, y),
    ];
    assert_eq!(touches, expected);
    yuna.stop();

    let yuna = Yuna::start("call-no-touch", &output, &[]);
    let refused = yuna.msg(&["call", "touch", "tap", "--x", "1", "--y", "1"]);
    assert!(!refused.status.success());
    let why = String::from_utf8_lossy(&refused.stderr);
    assert!(why.contains("--touch"), "{why}");
}
