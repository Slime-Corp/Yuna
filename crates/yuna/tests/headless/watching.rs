//! What an action changed, told in its answer; a capture that waits until its picture is still; a
//! press refused once what it aims at in a capture was drawn again. All through MCP, on an output
//! of 640 × 360 pixels at scale 1, where a window alone is 296 × 328 at (16, 16).

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use yuna_clock::ClockMode;
use yuna_mcp::{MAX_WINDOWS_TOLD, QUIET, WATCH};

use crate::client::Client;
use crate::mcp::{Mcp, modern};
use crate::run_armed_deadlines;

/// How much later than asked an answer may come on a loaded machine before a story fails.
const LATE: Duration = Duration::from_secs(4);

/// A seat with a window that draws, and what drives both.
struct Story {
    mcp: Mcp,
    seat: u64,
    client: Client,
    window: usize,
    next_id: u64,
}

impl Story {
    fn new(clock: ClockMode) -> Story {
        Story::on_a_seat(clock, false)
    }

    /// One whose seat has a touchscreen, or not.
    fn on_a_seat(clock: ClockMode, touch: bool) -> Story {
        let mut mcp = Mcp::new(clock);
        let created = mcp.call(
            "seat",
            json!({"action": "create", "width": 640, "height": 360, "rate": 60, "scale": 1,
                   "touch": touch}),
        );
        let seat = created["json"]["seat"].as_u64().expect("a handle");
        let mut client = Client::connect(mcp.server.compositor());
        let window = open_marked(&mut client, &mut mcp);
        let mut story = Story {
            mcp,
            seat,
            client,
            window,
            next_id: 1_000,
        };
        story.settle();
        story
    }

    /// Lets everything asked be drawn.
    fn settle(&mut self) {
        if self.mcp.server.compositor().clock_mode() == ClockMode::Manual {
            for _ in 0..4 {
                run_armed_deadlines(self.mcp.server.compositor());
            }
            self.mcp
                .server
                .compositor()
                .advance(Duration::from_millis(50))
                .expect("the clock moves");
        } else {
            let until = Instant::now() + Duration::from_millis(150);
            while Instant::now() < until {
                self.client.roundtrip(self.mcp.server.compositor());
                self.mcp.replies();
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn send(&mut self, tool: &str, arguments: Value) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.mcp
            .send(&json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
                          "params": modern(json!({"name": tool, "arguments": arguments}))}));
        id
    }

    /// Calls `tool`, has the program `react` every round, and gives the answer with how long it
    /// took.
    fn act(
        &mut self,
        tool: &str,
        arguments: Value,
        mut react: impl FnMut(&mut Client, &mut Mcp, u32),
    ) -> (Value, Duration) {
        let began = Instant::now();
        let id = self.send(tool, arguments);
        for round in 0.. {
            if let Some(reply) = self
                .mcp
                .replies()
                .into_iter()
                .find(|reply| reply["id"] == json!(id))
            {
                return (
                    crate::tool_result::with_json(reply["result"].clone()),
                    began.elapsed(),
                );
            }
            assert!(began.elapsed() < WATCH + LATE, "no answer to {tool}");
            react(&mut self.client, &mut self.mcp, round);
            std::thread::sleep(Duration::from_millis(1));
        }
        unreachable!("the rounds go on until the answer")
    }

    /// A left click of the seat's pointer, with `more` arguments.
    fn click(&self, more: Value) -> Value {
        let mut call = json!({"action": "click", "seat": self.seat});
        for (name, value) in more.as_object().expect("an object") {
            call[name] = value.clone();
        }
        call
    }

    /// Clicks with `more` while the program draws without a pause: the answer, and how long it took.
    /// Tried again when this machine paused the drawing for long enough to be still.
    fn click_while_it_draws(&mut self, more: &Value) -> (Value, Duration) {
        let window = self.window;
        for _ in 0..20 {
            let click = self.click(more.clone());
            let (answer, took) = self.act("pointer", click, |client, mcp, _| {
                draw(client, window, (0, 0, 8, 8));
                client.roundtrip(mcp.server.compositor());
            });
            if answer["json"]["changed"]["still"] != json!(true) {
                return (answer, took);
            }
        }
        panic!("the drawing always paused");
    }

    /// The program draws `rect` of its window again.
    fn draw(&mut self, rect: (i32, i32, i32, i32)) {
        draw(&mut self.client, self.window, rect);
        self.client.roundtrip(self.mcp.server.compositor());
    }

    fn capture(&mut self) -> u64 {
        let seat = self.seat;
        let (captured, _) = self.act("capture", json!({ "seat": seat }), |_, _, _| {});
        captured["json"]["capture"]
            .as_u64()
            .unwrap_or_else(|| panic!("{captured}"))
    }
}

/// Opens a window at the size it is given, that [`draw`] can draw again in part.
fn open_marked(client: &mut Client, mcp: &mut Mcp) -> usize {
    let window = client.create_window();
    // Half of the output: another window opens beside it.
    client.set_max_size(window, 296, 0);
    client.commit(window);
    client.roundtrip(mcp.server.compositor());
    client.ack(window);
    let configure = client.window(window).configures.last().expect("a size");
    let (width, height) = (configure.width, configure.height);
    let surface = client.window(window).surface.clone();
    client.attach_marked(&surface, width, height);
    client.commit(window);
    client.roundtrip(mcp.server.compositor());
    window
}

fn draw(client: &mut Client, window: usize, rect: (i32, i32, i32, i32)) {
    let surface = client.window(window).surface.clone();
    client.damage_marked(&surface, rect);
    client.commit(window);
}

fn failure(result: &Value) -> &str {
    assert_eq!(result["isError"], json!(true), "{result}");
    result["content"][0]["text"].as_str().expect("a reason")
}

/// A click whose program draws a part of its window again is answered once that is still, with
/// that part; the pointer it gives is where it ends.
#[test]
fn a_click_tells_what_was_drawn_again() {
    let mut story = Story::new(ClockMode::Real);
    let window = story.window;
    // The first click focuses nothing new: the window has the keyboard already.
    let click = story.click(json!({"x": 40, "y": 40}));
    let (answer, took) = story.act("pointer", click, |client, mcp, round| {
        if round == 0 {
            draw(client, window, (10, 20, 40, 30));
        }
        client.roundtrip(mcp.server.compositor());
    });
    let answer = &answer["json"];
    assert_eq!(answer["pointer"]["x"], json!(40.0));
    assert_eq!(answer["pointer"]["buttons"], json!([]));
    assert_eq!(
        answer["changed"],
        json!({
            "anything": true,
            "windows_opened": [],
            "windows_closed": [],
            "focus_moved": false,
            "keyboard_window": 1,
            "regions": [{"output": 1, "x": 26, "y": 36, "width": 40, "height": 30}],
            "still": true,
        })
    );
    assert!(
        took >= QUIET,
        "answered after {took:?}, before it was still"
    );
}

/// A release held back for a drag that may start, its program having a data device, still tells
/// what was drawn again since its own motion.
#[test]
fn a_release_that_waits_for_a_drag_tells_what_it_changed() {
    let mut story = Story::new(ClockMode::Real);
    let seat = story.seat;
    let _dragger = crate::selection_mcp::focused_client(&mut story.mcp);
    story.settle();
    // The layout scrolled to the second window: the first is at (-88, 16).
    let window = story.window;
    let listed = story.mcp.call("windows", json!({ "seat": seat }));
    let second = &listed["json"]["windows"][1]["rect"];
    let middle = |start: &str, length: &str| {
        let number = |name: &str| second[name].as_f64().expect("a number");
        number(start) + number(length) / 2.0
    };
    let (x, y) = (middle("x", "width"), middle("y", "height"));
    let press = json!({"action": "press", "seat": seat, "x": x, "y": y});
    let (pressed, _) = story.act("pointer", press, |_, _, _| {});
    assert_eq!(pressed["json"]["pointer"]["window"], json!(2), "{pressed}");
    let release = json!({"action": "release", "seat": seat, "x": x + 9.0, "y": y});
    let (answer, took) = story.act("pointer", release, |client, mcp, round| {
        if round == 0 {
            draw(client, window, (100, 0, 8, 8));
        }
        client.roundtrip(mcp.server.compositor());
    });
    let answer = &answer["json"];
    assert_eq!(answer["pointer"]["buttons"], json!([]), "{answer}");
    let drawn = json!([{"output": 1, "x": 12, "y": 16, "width": 8, "height": 8}]);
    assert_eq!(answer["changed"]["regions"], drawn);
    assert_eq!(answer["changed"]["still"], json!(true));
    // It was held for 200 ms, more than what it changed took to be still.
    assert!(took >= Duration::from_millis(200), "{took:?}");
}

/// An action nothing answers says so, once the quiet time is over and no later.
#[test]
fn a_key_nothing_answers_says_that_nothing_changed() {
    let mut story = Story::new(ClockMode::Real);
    let seat = story.seat;
    let (answer, took) = story.act(
        "keyboard",
        json!({"action": "tap", "seat": seat, "keys": "a"}),
        |_, _, _| {},
    );
    let changed = &answer["json"]["changed"];
    assert_eq!(changed["anything"], json!(false), "{answer}");
    assert_eq!(changed["regions"], json!([]));
    assert_eq!(changed["still"], json!(true));
    assert!((QUIET..QUIET + LATE).contains(&took), "{took:?}");
}

/// A key that has a program open a window, then one that has it close, name the window, and the
/// focus that followed it.
#[test]
fn an_action_names_the_windows_it_opened_and_closed() {
    let mut story = Story::new(ClockMode::Real);
    let seat = story.seat;
    let mut opened = None;
    let tap = json!({"action": "tap", "seat": seat, "keys": "ctrl+n"});
    let (answer, _) = story.act("keyboard", tap.clone(), |client, mcp, round| {
        if round == 0 {
            opened = Some(open_marked(client, mcp));
        }
        client.roundtrip(mcp.server.compositor());
    });
    let answer = &answer["json"];
    let changed = &answer["changed"];
    assert_eq!(changed["anything"], json!(true));
    assert_eq!(changed["windows_opened"], json!([2]));
    assert_eq!(changed["windows_closed"], json!([]));
    assert_eq!(changed["focus_moved"], json!(true));
    assert_eq!(changed["keyboard_window"], json!(2));
    assert_eq!(
        answer["keyboard_window"],
        json!(2),
        "as it is at the answer"
    );
    assert_ne!(changed["regions"], json!([]));

    let opened = opened.expect("it opened");
    let (answer, _) = story.act("keyboard", tap, |client, mcp, round| {
        if round == 0 {
            client.close(opened);
        }
        client.roundtrip(mcp.server.compositor());
    });
    let changed = &answer["json"]["changed"];
    assert_eq!(changed["windows_opened"], json!([]));
    assert_eq!(changed["windows_closed"], json!([2]));
    assert_eq!(changed["keyboard_window"], json!(1));
}

/// A window past the bound of those an answer names costs the answer nothing.
#[test]
fn an_answer_names_64_windows_at_most() {
    let mut story = Story::new(ClockMode::Real);
    let seat = story.seat;
    let count = MAX_WINDOWS_TOLD + 6;
    let (answer, _) = story.act(
        "keyboard",
        json!({"action": "tap", "seat": seat, "keys": "a", "watch_ms": 5_000}),
        |client, mcp, round| {
            if round == 0 {
                for _ in 0..count {
                    open_marked(client, mcp);
                }
            }
            client.roundtrip(mcp.server.compositor());
        },
    );
    let opened = answer["json"]["changed"]["windows_opened"].as_array();
    assert_eq!(opened.map(Vec::len), Some(MAX_WINDOWS_TOLD), "{answer}");
}

/// A program that never stops drawing costs `watch_ms`, and is told not still. Without a watch,
/// the answer comes at once and says nothing of what changed.
#[test]
fn an_answer_waits_watch_ms_at_most() {
    let mut story = Story::new(ClockMode::Real);
    let watched = json!({"x": 40, "y": 40, "watch_ms": 300});
    let (answer, took) = story.click_while_it_draws(&watched);
    let changed = &answer["json"]["changed"];
    assert_eq!(changed["still"], json!(false), "{answer}");
    assert_eq!(changed["anything"], json!(true));
    let most = Duration::from_millis(300);
    assert!((most..most + LATE).contains(&took), "{took:?}");

    let click = story.click(json!({"watch_ms": 0}));
    let (answer, _) = story.act("pointer", click, |_, _, round| {
        assert!(round < 50, "it is not answered at once");
    });
    assert_eq!(answer["json"]["pointer"]["x"], json!(40.0));
    assert_eq!(answer["json"].get("changed"), None);
    let get = json!({"action": "get", "seat": story.seat});
    let (answer, _) = story.act("pointer", get, |_, _, _| {});
    assert_eq!(answer["json"].get("changed"), None);

    for watch_ms in [1, 99, 50_001] {
        let click = story.click(json!({ "watch_ms": watch_ms }));
        let (refused, _) = story.act("pointer", click, |_, _, _| {});
        let reason = failure(&refused);
        assert!(
            reason.contains("0, to answer at once, or from 100 to 50000"),
            "{reason}"
        );
    }
}

/// Without `watch_ms`, a program that never stops drawing costs 1 s, not more.
#[test]
fn an_answer_waits_a_second_by_default() {
    let mut story = Story::new(ClockMode::Real);
    let (answer, took) = story.click_while_it_draws(&json!({"x": 40, "y": 40}));
    assert_eq!(answer["json"]["changed"]["still"], json!(false), "{answer}");
    let most = Duration::from_secs(1);
    assert!((most..most + LATE).contains(&took), "{took:?}");
}

/// What came just before an action, and was told nobody yet, is not its doing.
#[test]
fn an_action_does_not_name_what_came_before_it() {
    let mut story = Story::new(ClockMode::Real);
    // Opened between two rounds of the server, whose log does not hold it yet.
    open_marked(&mut story.client, &mut story.mcp);
    let tap = json!({"action": "tap", "seat": story.seat, "keys": "a"});
    let (answer, _) = story.act("keyboard", tap, |_, _, _| {});
    let changed = &answer["json"]["changed"];
    assert_eq!(changed["windows_opened"], json!([]), "{answer}");
    let events = json!({"seat": story.seat, "after": 0, "kinds": ["window_opened"]});
    let told = story.mcp.call("events", events);
    let told = told["json"]["events"].as_array().map(Vec::len);
    assert_eq!(told, Some(2), "yet it is told as an event");
}

/// On a manual clock nothing is drawn while an answer waits: it comes at once, and a watch asked
/// for is refused.
#[test]
fn a_manual_clock_watches_nothing() {
    let mut story = Story::new(ClockMode::Manual);
    let seat = story.seat;
    let click = story.click(json!({"x": 40, "y": 40}));
    let answer = story.mcp.call("pointer", click);
    assert_eq!(answer["isError"], json!(false), "{answer}");
    assert_eq!(answer["json"].get("changed"), None);
    let click = story.click(json!({"watch_ms": 100}));
    let refused = story.mcp.call("pointer", click);
    assert!(failure(&refused).contains("clock advance"), "{refused}");
    let refused = story
        .mcp
        .call("capture", json!({"seat": seat, "still_ms": 100}));
    assert!(failure(&refused).contains("clock advance"), "{refused}");
}

/// An action's answer that waits holds its reservation until it is answered, cancelled, or its
/// seat closes; an action made while as many calls wait as may is not refused, but not watched.
#[test]
fn an_action_that_waits_gives_back_what_it_reserved() {
    let mut story = Story::new(ClockMode::Real);
    let seat = story.seat;
    let rounds = |story: &mut Story| {
        for _ in 0..5 {
            assert_eq!(story.mcp.replies(), Vec::<Value>::new());
        }
    };
    let click = story.click(json!({"watch_ms": 40_000}));
    let id = story.send("pointer", click);
    // Never still, so that it waits for as long as the story wants.
    story.draw((0, 0, 8, 8));
    rounds(&mut story);
    assert!(story.mcp.server.promised() > 0);
    story.mcp.send(
        &json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
                      "params": {"requestId": id}}),
    );
    rounds(&mut story);
    assert_eq!(story.mcp.server.promised(), 0);

    let waits = yuna_mcp::MAX_WAITING_CALLS;
    let mut waiting = Vec::new();
    for _ in 0..waits {
        let click = story.click(json!({}));
        waiting.push(story.send("pointer", click));
    }
    let click = story.click(json!({}));
    let past = story.send("pointer", click);
    let answer = story.mcp.reply_to(past);
    let answer = crate::tool_result::with_json(answer["result"].clone());
    assert_eq!(answer["isError"], json!(false), "{answer}");
    assert_eq!(answer["json"].get("changed"), None);
    let closing = story.send("seat", json!({"action": "close", "seat": seat}));
    let until = Instant::now() + LATE;
    let mut told = 0;
    let mut closed = false;
    while (told < waits || !closed) && Instant::now() < until {
        for reply in story.mcp.replies() {
            closed |= reply["id"] == json!(closing);
            told += usize::from(waiting.iter().any(|&id| reply["id"] == json!(id)));
        }
    }
    assert_eq!((told, closed), (waits, true), "each is answered once");
    assert_eq!(story.mcp.server.promised(), 0);
}

/// A press aimed at a capture is refused once what the image shows there was drawn again, and
/// nothing is sent; beside it, and for what does not press, the capture still serves; another
/// capture aims again.
#[test]
fn a_press_on_a_stale_capture_is_refused() {
    let mut story = Story::new(ClockMode::Manual);
    let capture = story.capture();
    let aimed = |story: &Story, action: &str, x: u32, y: u32, capture: u64| json!({"action": action, "seat": story.seat, "x": x, "y": y, "capture": capture});
    let fresh = aimed(&story, "click", 30, 40, capture);
    assert_eq!(story.mcp.call("pointer", fresh)["isError"], json!(false));

    // The program draws (26, 36) to (66, 66) again, in the output's units.
    story.draw((10, 20, 40, 30));
    story.settle();
    let drawn = story.mcp.server.compositor().pointer();
    for action in ["click", "press"] {
        let refused = story
            .mcp
            .call("pointer", aimed(&story, action, 65, 65, capture));
        let reason = failure(&refused);
        assert!(reason.contains("drawn again"), "{reason}");
        assert!(reason.contains("\"width\":40"), "{reason}");
        assert!(
            reason.contains("x 65, y 65, output 1, without capture"),
            "{reason}"
        );
    }
    let after = story.mcp.server.compositor().pointer();
    assert_eq!(after, drawn, "neither moved nor pressed");

    for (action, x, y) in [
        ("click", 66, 65),
        ("click", 25, 40),
        ("move", 40, 40),
        ("scroll", 40, 40),
    ] {
        let mut call = aimed(&story, action, x, y, capture);
        if action == "scroll" {
            call["dy"] = json!(1);
        }
        let done = story.mcp.call("pointer", call);
        assert_eq!(
            done["isError"],
            json!(false),
            "{action} at {x}, {y}: {done}"
        );
    }
    // The end of a drag begun where nothing changed.
    let press = json!({"action": "press", "seat": story.seat});
    assert_eq!(story.mcp.call("pointer", press)["isError"], json!(false));
    let done = story
        .mcp
        .call("pointer", aimed(&story, "release", 40, 40, capture));
    assert_eq!(done["isError"], json!(false), "{done}");
    // What the refusal says to do for a window that draws itself again all the time.
    let place = story.click(json!({"x": 65, "y": 65, "output": 1}));
    let done = story.mcp.call("pointer", place);
    assert_eq!(done["isError"], json!(false), "by its place: {done}");
    let here = story.click(json!({}));
    let done = story.mcp.call("pointer", here);
    assert_eq!(
        done["isError"],
        json!(false),
        "where the pointer is: {done}"
    );

    let again = story.capture();
    let done = story
        .mcp
        .call("pointer", aimed(&story, "click", 65, 65, again));
    assert_eq!(done["isError"], json!(false), "{done}");
}

/// A finger is put down by a capture as a button is pressed: refused where the image was drawn again
/// since. One that is down moves by it all the same.
#[test]
fn a_finger_aimed_at_a_stale_capture_is_refused() {
    let mut story = Story::on_a_seat(ClockMode::Manual, true);
    let capture = story.capture();
    let aimed = |story: &Story, action: &str, x: u32| json!({"action": action, "seat": story.seat, "x": x, "y": 40, "capture": capture});
    let fresh = aimed(&story, "tap", 30);
    let done = story.mcp.call("touch", fresh);
    assert_eq!(done["json"]["fingers"][0]["x"], json!(30.0), "{done}");
    // One of the window alone, whose first pixel is not the output's: its place is the image's.
    let ask = json!({"seat": story.seat, "window": 1});
    let (of_window, _) = story.act("capture", ask, |_, _, _| {});
    let tap = json!({"action": "tap", "seat": story.seat, "x": 10, "y": 40, "capture": of_window["json"]["capture"]});
    let done = story.mcp.call("touch", tap);
    let finger = &done["json"]["fingers"][0];
    assert_eq!(
        (&finger["x"], &finger["y"]),
        (&json!(26.0), &json!(56.0)),
        "{done}"
    );

    // The program draws (26, 36) to (66, 66) again, in the output's units.
    story.draw((10, 20, 40, 30));
    story.settle();
    for action in ["down", "tap"] {
        let stale = aimed(&story, action, 30);
        let refused = story.mcp.call("touch", stale);
        let reason = failure(&refused);
        assert!(reason.contains("drawn again"), "{reason}");
        assert_eq!(story.mcp.server.compositor().fingers(), []);
    }
    for (action, x) in [("down", 100), ("move", 30)] {
        let call = aimed(&story, action, x);
        let done = story.mcp.call("touch", call);
        assert_eq!(done["isError"], json!(false), "{action}: {done}");
    }
}

/// A window that moves, or an output that changes, is drawn again whole: a capture of before aims
/// at nothing there any more.
#[test]
fn a_capture_of_an_output_changed_since_is_stale_everywhere() {
    let mut story = Story::new(ClockMode::Manual);
    let seat = story.seat;
    let capture = story.capture();
    let configured = story.mcp.call(
        "outputs",
        json!({"action": "configure", "seat": seat, "output": 1, "scale": 2}),
    );
    assert_eq!(configured["isError"], json!(false), "{configured}");
    story.settle();
    let click = story.click(json!({"x": 300, "y": 170, "capture": capture}));
    let refused = story.mcp.call("pointer", click);
    assert!(failure(&refused).contains("drawn again"), "{refused}");
}

/// A capture that waits for stillness comes once its window was not drawn again for that long,
/// whatever is drawn beside it; one whose window never rests comes at `wait_ms`, and says so.
#[test]
fn a_capture_waits_until_its_picture_is_still() {
    let mut story = Story::new(ClockMode::Real);
    let seat = story.seat;
    let mut client = Client::connect(story.mcp.server.compositor());
    let beside = open_marked(&mut client, &mut story.mcp);
    story.settle();
    let window = story.window;
    let capture = |window: u64, wait_ms: u64| json!({"seat": seat, "window": window, "still_ms": 200, "wait_ms": wait_ms});
    let still = Duration::from_millis(200);
    // The window beside draws without end; this one for its first rounds.
    let began = Instant::now();
    let mut last = began;
    let (answer, _) = story.act("capture", capture(1, 20_000), |drawing, mcp, _| {
        if began.elapsed() < Duration::from_millis(300) {
            draw(drawing, window, (0, 0, 8, 8));
            drawing.roundtrip(mcp.server.compositor());
            last = Instant::now();
        }
        draw(&mut client, beside, (0, 0, 8, 8));
        client.roundtrip(mcp.server.compositor());
    });
    assert_eq!(answer["isError"], json!(false), "{answer}");
    assert_eq!(answer["json"]["still"], json!(true));
    assert_eq!(answer["json"]["window"], json!(1));
    assert!(last.elapsed() >= still, "{:?}", last.elapsed());

    let (answer, took) = story.act("capture", capture(2, 400), |_, mcp, _| {
        draw(&mut client, beside, (0, 0, 8, 8));
        client.roundtrip(mcp.server.compositor());
    });
    assert_eq!(answer["json"]["still"], json!(false), "{answer}");
    assert!(took >= Duration::from_millis(400), "{took:?}");

    let (answer, _) = story.act("capture", json!({ "seat": seat }), |_, _, _| {});
    assert_eq!(answer["json"].get("still"), None, "not asked");
}

/// What `still_ms` cannot wait for is refused at once; a window closed while it waits fails the
/// capture; one cancelled gives back what it reserved.
#[test]
fn a_capture_that_cannot_be_still_says_why() {
    let mut story = Story::new(ClockMode::Real);
    let seat = story.seat;
    for (arguments, why) in [
        (json!({"wait_ms": 100}), "give both"),
        (json!({"still_ms": 0}), "still_ms is from 1"),
        (
            json!({"still_ms": 200, "wait_ms": 100}),
            "still_ms is from 1",
        ),
        (json!({"still_ms": 50_001}), "wait_ms at most 50000"),
        (json!({"still_ms": 100, "window": 77}), "no window 77"),
    ] {
        let mut call = arguments.clone();
        call["seat"] = json!(seat);
        let (refused, _) = story.act("capture", call, |_, _, _| {});
        assert!(failure(&refused).contains(why), "{arguments}: {refused}");
    }
    let capture = json!({"seat": seat, "window": 1, "still_ms": 1_000});
    let id = story.send("capture", capture.clone());
    assert_eq!(story.mcp.replies(), Vec::<Value>::new());
    assert!(story.mcp.server.promised() > 0);
    story.mcp.send(
        &json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
                      "params": {"requestId": id}}),
    );
    story.mcp.replies();
    assert_eq!(story.mcp.server.promised(), 0);

    let window = story.window;
    let (failed, _) = story.act("capture", capture, |client, mcp, round| {
        if round == 0 {
            client.close(window);
        }
        client.roundtrip(mcp.server.compositor());
    });
    assert!(failure(&failed).contains("no window 1"), "{failed}");
    assert_eq!(story.mcp.server.promised(), 0);
}
