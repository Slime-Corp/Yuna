//! How windows open when nothing says otherwise, as programs meet Yuna: in dwindle, and floating on
//! a seat created so; and in scrolling columns, two that start together
//! ([rules](../../../../docs/rules/layouts.md)).

use serde_json::{Value, json};
use yuna::{AGENT_SEAT, CheckSeat, Compositor, Config, ServedSeat};
use yuna_clock::ClockMode;
use yuna_types::PixelRect;

use crate::client::Client;
use crate::mcp::Mcp;
use crate::{BLUE, OUTPUT, RED, TILE, WHOLE, assert_rests, manual_compositor, run_armed_deadlines};

/// A server on an agent's seat, its tiling the one Yuna comes with.
fn server() -> Mcp {
    let config = Config {
        seat: ServedSeat::Agent(AGENT_SEAT),
        outputs: Vec::new(),
        clock: ClockMode::Manual,
        listen: false,
        check_scene: true,
        check_seat: CheckSeat::Always,
        ..Config::default()
    };
    Mcp::serving(Compositor::new(config).expect("the compositor starts"))
}

/// `seat create` on an output of 1920 × 1080 at scale 1, with these arguments more.
fn create(mcp: &mut Mcp, more: &Value) -> Value {
    let mut arguments =
        json!({"action": "create", "width": 1920, "height": 1080, "rate": 60, "scale": 1});
    for (name, value) in more.as_object().expect("arguments") {
        arguments[name] = value.clone();
    }
    mcp.call("seat", arguments)
}

/// Opens a window of the size its first configure asks, or 300 × 200 when it asks none, and gives
/// that configure's size.
fn open(mcp: &mut Mcp, client: &mut Client) -> (i32, i32) {
    let compositor = mcp.server.compositor();
    let window = client.open_window(compositor);
    let configures = &client.window(window).configures;
    let asked = configures.last().expect("a first configure");
    let asked = (asked.width, asked.height);
    let (width, height) = if asked == (0, 0) { (300, 200) } else { asked };
    client.ack(window);
    client.attach(window, width, height, RED);
    client.commit(window);
    client.roundtrip(compositor);
    run_armed_deadlines(compositor);
    asked
}

/// Each window's `floating` and rectangle, as `windows` gives them.
fn windows(mcp: &mut Mcp, seat: u64) -> Vec<(Value, Value)> {
    let listed = mcp.call("windows", json!({"seat": seat}));
    let windows = listed["json"]["windows"].as_array().expect("a list");
    windows
        .iter()
        .map(|window| (window["floating"].clone(), window["rect"].clone()))
        .collect()
}

/// A window alone fills its output but the gaps, so that a program is seen at its full width, and a
/// second one shares it, side by side, each asked its size before it draws.
#[test]
fn a_window_alone_fills_the_output_and_a_second_shares_it() {
    let mut mcp = server();
    let created = create(&mut mcp, &json!({}));
    let seat = created["json"]["seat"].as_u64().expect("a handle");
    let mut client = Client::connect_to(mcp.server.compositor(), AGENT_SEAT);
    assert_eq!(open(&mut mcp, &mut client), (1888, 1048));
    assert_eq!(
        windows(&mut mcp, seat),
        [(
            json!(false),
            json!({"x": 16.0, "y": 16.0, "width": 1888.0, "height": 1048.0})
        )]
    );

    assert_eq!(open(&mut mcp, &mut client), (936, 1048));
    let left = json!({"x": 16.0, "y": 16.0, "width": 936.0, "height": 1048.0});
    let right = json!({"x": 968.0, "y": 16.0, "width": 936.0, "height": 1048.0});
    client.ack(0);
    client.attach(0, 936, 1048, BLUE);
    client.commit(0);
    client.roundtrip(mcp.server.compositor());
    run_armed_deadlines(mcp.server.compositor());
    assert_eq!(
        windows(&mut mcp, seat),
        [(json!(false), left), (json!(false), right)]
    );
}

/// On a seat created `floating`, a window chooses its own size and is centred; `false` is the
/// default, and what is no boolean is refused, the seat still to be made.
#[test]
fn a_seat_created_floating_opens_windows_at_their_own_size() {
    let mut mcp = server();
    let refused = create(&mut mcp, &json!({"floating": "yes"}));
    assert_eq!(refused["isError"], json!(true), "{refused}");
    let created = create(&mut mcp, &json!({"floating": true}));
    let seat = created["json"]["seat"].as_u64().expect("a handle");
    let mut client = Client::connect_to(mcp.server.compositor(), AGENT_SEAT);
    assert_eq!(open(&mut mcp, &mut client), (0, 0));
    assert_eq!(
        windows(&mut mcp, seat),
        [(
            json!(true),
            json!({"x": 810.0, "y": 440.0, "width": 300.0, "height": 200.0})
        )]
    );

    let mut mcp = server();
    create(&mut mcp, &json!({"floating": false}));
    let mut client = Client::connect_to(mcp.server.compositor(), AGENT_SEAT);
    assert_eq!(open(&mut mcp, &mut client), (1888, 1048));
}

/// Two windows started together in scrolling columns are each told to fill the output, empty when
/// they ask. Drawn so, each stands from its first frame where its own width puts it, the first one
/// covering neither the gap nor the second; a client that draws again at its old size before it
/// answers moves nothing; and both answers leave them there.
#[test]
fn two_windows_started_together_in_columns_both_show_from_their_first_frame() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let windows = [(); 2].map(|()| client.open_window(&mut compositor));
    let colours = [RED, BLUE];
    for window in windows {
        let told = client
            .window(window)
            .configures
            .last()
            .expect("a configure");
        assert_eq!((told.width, told.height), WHOLE);
    }
    let draw =
        |client: &mut Client, compositor: &mut Compositor, index: usize, size: (i32, i32)| {
            client.attach(windows[index], size.0, size.1, colours[index]);
            client.commit(windows[index]);
            client.roundtrip(compositor);
        };
    // At scale 1.5: columns from 24 to 1908 and from 1932 to 3816 physical pixels.
    let assert_side_by_side = |compositor: &mut Compositor, when: &str| {
        let mut pixel = |x| {
            compositor
                .read_pixels(OUTPUT, PixelRect::pixel(x, 1000))
                .expect("the pixel reads")
        };
        let background = pixel(10);
        assert_ne!(background, [255, 0, 0, 255], "{when}");
        for x in [24, 1907] {
            assert_eq!(pixel(x), [255, 0, 0, 255], "the first at {x}, {when}");
        }
        for x in [1908, 1931, 3816] {
            assert_eq!(pixel(x), background, "the gap at {x}, {when}");
        }
        for x in [1932, 3815] {
            assert_eq!(pixel(x), [0, 0, 255, 255], "the second at {x}, {when}");
        }
    };
    for (index, window) in windows.into_iter().enumerate() {
        client.ack(window);
        draw(&mut client, &mut compositor, index, WHOLE);
    }
    run_armed_deadlines(&mut compositor);
    client.roundtrip(&mut compositor);
    assert_side_by_side(&mut compositor, "before either answered");

    draw(&mut client, &mut compositor, 1, WHOLE);
    run_armed_deadlines(&mut compositor);
    client.roundtrip(&mut compositor);
    assert_side_by_side(&mut compositor, "after a frame at the old size");

    for (index, window) in windows.into_iter().enumerate() {
        let told = client
            .window(window)
            .configures
            .last()
            .expect("a configure");
        assert_eq!((told.width, told.height), TILE);
        client.ack(window);
        draw(&mut client, &mut compositor, index, TILE);
        run_armed_deadlines(&mut compositor);
        client.roundtrip(&mut compositor);
        assert_side_by_side(&mut compositor, "after an answer");
    }
    assert_rests(&mut compositor);
}
