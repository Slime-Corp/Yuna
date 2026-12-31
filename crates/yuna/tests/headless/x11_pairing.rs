//! An X11 window's opening, from Yuna's side of XWayland: its pairing with the surface Xwayland
//! draws it into, in each order the two meet, the order taken read from Yuna's counters
//! (`yuna-core/src/xwayland/windows.rs` tests every order alone, on the struct that pairs them); the size its
//! hints may ask, bounded by its seat's outputs as they are when it opens and as they change; the
//! activation token its startup id names; and the menus one Xwayland shows at once, and shows again once others go.
//!
//! The X11 stories run the development shell's Xwayland for an agent's seat, its output at 1.5
//! (`x11_windows.rs`), on the real clock, but for the serial first's, on the manual clock.

use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode, Window};
use x11rb::wrapper::ConnectionExt as _;
use yuna_clock::ClockMode;
use yuna_core::{Compositor, MAX_MENUS_PER_CLIENT, MAX_MENUS_PER_XWAYLAND, OutputMode};
use yuna_types::OutputId;

use crate::x11_client::{Image, PATIENCE, WindowSpec, X11Client, step};
use crate::x11_drags::RENAMES;
use crate::x11_windows::{TILE, X11Seat, at_1_5, off, open_drawn, pump, wait, window_titled};

/// Runs the compositor's loop for `how_long`.
fn pump_for(compositor: &mut Compositor, how_long: Duration) {
    let until = Instant::now() + how_long;
    while Instant::now() < until {
        pump(compositor);
    }
}

/// Whether Yuna lists a window titled `title`.
fn listed(compositor: &Compositor, title: &str) -> bool {
    compositor
        .windows()
        .iter()
        .any(|window| window.title.as_deref() == Some(title))
}

/// The X11 windows Yuna paired with their surface since it had counted `before`, commit first
/// and serial first; with `(0, 0)`, since it started.
pub(crate) fn pairings_since(compositor: &Compositor, before: (u64, u64)) -> (u64, u64) {
    let counters = compositor.counters();
    (
        counters.x11_paired_commit_first - before.0,
        counters.x11_paired_serial_first - before.1,
    )
}

/// A surface that commits its serial before the manager names its window waits for that window,
/// and pairs with it once the manager does. Which order a window takes hangs on what reaches Yuna first. One X11 program renames a
/// window of its own [`RENAMES`] times, then maps a menu: X11 queues the menu's serial for the
/// manager behind every rename, each of which the manager reads, while Xwayland commits the
/// menu's surface to Yuna at once. Yuna's counters say the menu was paired commit first, and the
/// menu is drawn where its program put it. `yuna-core/src/xwayland/windows.rs`'s tests force each order alone.
#[test]
fn a_surface_committed_before_its_windows_serial_is_paired_with_it() {
    let mut seat = X11Seat::new("pair-commit", &[at_1_5()], ClockMode::Real, off());
    let output = seat.outputs[0];
    let client = seat.client();
    let (client, renamed, _, _) =
        open_drawn(&mut seat.compositor, client, &WindowSpec::named("renamed"));
    let before = pairings_since(&seat.compositor, (0, 0));
    let (client, menu) = step(&mut seat.compositor, client, move |client| {
        let fail = |e: x11rb::errors::ConnectionError| e.to_string();
        let spec = WindowSpec {
            background: Some(0x0040_C040),
            ..WindowSpec::menu("late", 300, 200, 60, 40)
        };
        let menu = client.create(&spec)?;
        for n in 0..RENAMES {
            client
                .connection
                .change_property8(
                    PropMode::REPLACE,
                    renamed,
                    AtomEnum::WM_NAME,
                    AtomEnum::STRING,
                    format!("renamed {n} times").as_bytes(),
                )
                .map_err(fail)?;
        }
        client.connection.map_window(menu).map_err(fail)?;
        client.sync()?;
        Ok(menu)
    });
    let drawn = wait(&mut seat.compositor, "the menu is drawn", |compositor| {
        compositor
            .drawn_x11_menus(output)
            .into_iter()
            .find(|drawn| drawn.window == menu)
    });
    // At S = s = 1.5, an X11 pixel is a physical one, and the output's X11 corner is (0, 0).
    assert_eq!(drawn.rect, (300, 200, 60, 40));
    assert_eq!(
        pairings_since(&seat.compositor, before),
        (1, 0),
        "the menu, the one window paired, its surface committed before the manager named its serial"
    );
    seat.compositor
        .check_windows()
        .expect("the layout and the shells agree");
    drop(client);
}

/// `client` makes a window as `spec` says and asks that it be mapped. Yuna's loop runs a round at
/// a time until it has configured the window, its commands to configure and map it going at that
/// round's end, then stands still until X11 has mapped the window whole: Xwayland has committed its surface, and
/// sent the manager its serial.
fn map_while_the_loop_stands_still(
    seat: &mut X11Seat,
    client: &mut X11Client,
    spec: &WindowSpec,
) -> Window {
    let configures = seat.compositor.counters().configures;
    let window = client.create(spec).expect("the window is made");
    client
        .connection
        .map_window(window)
        .expect("it asks to be mapped");
    client.connection.flush().expect("its requests are sent");
    let deadline = Instant::now() + PATIENCE;
    while seat.compositor.counters().configures == configures {
        assert!(
            Instant::now() < deadline,
            "Yuna never configures the window"
        );
        seat.compositor
            .dispatch(Some(Duration::from_millis(2)))
            .expect("Yuna dispatches");
    }
    client
        .wait_for(
            "the window mapped",
            |event| matches!(event, Event::MapNotify(mapped) if mapped.window == window),
        )
        .expect("X11 maps the window without Yuna");
    // Xwayland sends all it has to say before it takes a request that came after: the second answer comes once
    // the manager has the serial.
    for _ in 0..2 {
        client.sync().expect("X11 has mapped the window whole");
    }
    window
}

/// The other order: the manager names a window's serial
/// before Yuna reads the commit of its surface, which then pairs with the window. A new window is
/// mapped while Yuna's loop stands still ([`map_while_the_loop_stands_still`]); the round that
/// follows gives the manager its turns, and handles what it posts, before it reads its clients' requests. Yuna's
/// counters say the window was paired serial first, and it opens at its tile. On the manual clock, where no real time
/// ends the managers' slice of a round.
#[test]
fn a_surface_committed_after_its_windows_serial_is_paired_with_it() {
    let mut seat = X11Seat::new("pair-serial", &[at_1_5()], ClockMode::Manual, off());
    let mut client = seat.client();
    let spec = WindowSpec {
        background: Some(0x0040_C040),
        ..WindowSpec::named("serial-first")
    };
    let before = pairings_since(&seat.compositor, (0, 0));
    map_while_the_loop_stands_still(&mut seat, &mut client, &spec);
    let paired = wait(&mut seat.compositor, "the window pairs", |compositor| {
        let paired = pairings_since(compositor, before);
        (paired != (0, 0)).then_some(paired)
    });
    assert_eq!(
        paired,
        (0, 1),
        "the window, the one paired, its serial handled before its surface's commit"
    );
    let opened = window_titled(&mut seat.compositor, "serial-first");
    assert_eq!(opened.place, Some(TILE));
    seat.compositor
        .check_windows()
        .expect("the layout and the shells agree");
    drop(client);
}

/// Maps a window of `client`'s titled `title`, painted, whose `WM_NORMAL_HINTS` ask the minimum
/// `(width, height)` in X11 pixels; returns once X11 says it is mapped.
pub(crate) fn map_with_minimum(
    compositor: &mut Compositor,
    client: X11Client,
    title: &str,
    (width, height): (u32, u32),
) -> (X11Client, Window) {
    let spec = WindowSpec {
        background: Some(0x0060_6060),
        ..WindowSpec::named(title)
    };
    step(compositor, client, move |client| {
        let window = client.create(&spec)?;
        // `WM_SIZE_HINTS`: its flags, PMinSize, then the minimum at fields 5 and 6.
        let mut hints = vec![0_u32; 18];
        hints[0] = 1 << 4;
        hints[5] = width;
        hints[6] = height;
        client
            .connection
            .change_property32(
                PropMode::REPLACE,
                window,
                AtomEnum::WM_NORMAL_HINTS,
                AtomEnum::WM_SIZE_HINTS,
                &hints,
            )
            .map_err(|e| e.to_string())?;
        client
            .connection
            .map_window(window)
            .map_err(|e| e.to_string())?;
        client.connection.flush().map_err(|e| e.to_string())?;
        client.wait_for(
            "the window mapped",
            |event| matches!(event, Event::MapNotify(mapped) if mapped.window == window),
        )?;
        client.sync()?;
        Ok(window)
    })
}

/// Runs the compositor's loop until `window`'s size is `wanted`, for up to 10 s; returns the
/// sizes it had meanwhile, in order, the last one `wanted` unless the time ran out.
fn sizes_until(
    compositor: &mut Compositor,
    mut client: X11Client,
    window: Window,
    wanted: (u32, u32),
) -> (X11Client, Vec<(u32, u32)>) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut sizes: Vec<(u32, u32)> = Vec::new();
    loop {
        let (back, geometry) = step(compositor, client, move |client| client.geometry(window));
        client = back;
        let size = (geometry.width, geometry.height);
        if sizes.last() != Some(&size) {
            sizes.push(size);
        }
        if size == wanted || Instant::now() > deadline {
            return (client, sizes);
        }
        pump(compositor);
    }
}

/// The largest output of a seat whose outputs are `logical` in logical units, in X11 pixels at
/// `client`'s XWayland scale: what bounds a window's minimum.
fn in_x11_pixels(client: &X11Client, (width, height): (f64, f64)) -> (u32, u32) {
    let scale = client.scale();
    (
        (width * scale).round() as u32,
        (height * scale).round() as u32,
    )
}

/// A window whose `WM_NORMAL_HINTS` ask a minimum of 32,767 × 32,767, X11's largest, asks to be
/// mapped on an output of 2880 × 1620 pixels at 1.5. Yuna configures it to no more than its
/// output's X11 size, as a window manager bounds windows to its screens, and opens it.
#[test]
fn a_huge_minimum_size_is_bounded_by_the_output() {
    let mut seat = X11Seat::new("huge-min", &[at_1_5()], ClockMode::Real, off());
    let client = seat.client();
    let (client, window) = map_with_minimum(
        &mut seat.compositor,
        client,
        "huge-minimum",
        (32_767, 32_767),
    );
    let (client, geometry) = step(&mut seat.compositor, client, move |client| {
        client.geometry(window)
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && !listed(&seat.compositor, "huge-minimum") {
        pump(&mut seat.compositor);
    }
    let opened = seat
        .compositor
        .windows()
        .into_iter()
        .find(|described| described.title.as_deref() == Some("huge-minimum"));
    println!("a minimum of 32,767 × 32,767: configured to {geometry:?}; listed as {opened:?}");
    drop(client);
    assert!(
        geometry.width <= 2880 && geometry.height <= 1620,
        "configured to {} × {}, beyond its output's 2880 × 1620",
        geometry.width,
        geometry.height
    );
    assert!(
        opened.is_some(),
        "the window bounded to its output never opened"
    );
}

/// The sizes `window` was configured to, in order, from the `ConfigureNotify` events that came
/// to its client and were not taken yet, Yuna's and its manager's both.
fn configured_sizes(
    compositor: &mut Compositor,
    client: X11Client,
    window: Window,
) -> (X11Client, Vec<(u32, u32)>) {
    step(compositor, client, move |client| {
        let sizes = client
            .take_events()?
            .into_iter()
            .filter_map(|event| match event {
                Event::ConfigureNotify(configured) if configured.window == window => {
                    Some((u32::from(configured.width), u32::from(configured.height)))
                }
                _ => None,
            })
            .collect();
        Ok(sizes)
    })
}

/// A seat without an output: a window asks a minimum of 32,767 × 32,767, and opens, shown
/// nowhere. No output bounds its minimum, which is taken as none until one comes. Once the seat
/// has an output, Yuna bounds the minimum by it and configures the window to it, at once: never to
/// 32,766, nor to the size it would have without a minimum.
#[test]
fn a_huge_minimum_size_without_an_output_is_bounded_once_one_comes() {
    let mut seat = X11Seat::new("huge-min-none", &[], ClockMode::Real, off());
    let client = seat.client();
    let (client, window) = map_with_minimum(
        &mut seat.compositor,
        client,
        "huge-minimum",
        (32_767, 32_767),
    );
    wait(&mut seat.compositor, "the window opens", |compositor| {
        listed(compositor, "huge-minimum").then_some(())
    });
    let (client, before) = configured_sizes(&mut seat.compositor, client, window);
    let standing = client.geometry(window).expect("X11 answers");
    let standing = (standing.width, standing.height);
    seat.compositor.add_output(at_1_5()).expect("an output");
    let largest = in_x11_pixels(&client, (1920.0, 1080.0));
    let (client, last) = sizes_until(&mut seat.compositor, client, window, largest);
    pump_for(&mut seat.compositor, Duration::from_millis(500));
    let (client, configured) = configured_sizes(&mut seat.compositor, client, window);
    // X11 tells a window its size too as Yuna stacks it: the one it had until Yuna configures it.
    let mut sizes = configured
        .iter()
        .skip_while(|&&size| size == standing)
        .peekable();
    println!(
        "without an output: configured to {before:?}; then on one of {largest:?} X11 pixels: \
         {configured:?}, its size {last:?}"
    );
    drop(client);
    assert!(
        sizes.peek().is_some() && sizes.all(|size| *size == largest),
        "its minimum, bounded by its output, and no other size before: {configured:?}"
    );
    assert_eq!(last.last(), Some(&largest));
}

/// A seat of two outputs at 1.5: 1920 × 1080 logical units, 2880 × 1620 X11 pixels, and a mode of
/// 1280 × 720, 1280 × 720 X11 pixels. A window on the smaller output whose minimum is exactly the
/// larger output opens at that size. The larger output is removed: Yuna bounds the window's
/// minimum by the output left, though the window commits nothing new and nothing moved it.
#[test]
fn a_minimum_size_follows_the_outputs_left() {
    // At the larger's scale, so that X11's scale stays as it is when the larger goes: a change of
    // scale would size every X11 window again, its limits with it.
    let smaller = OutputMode::new(1280, 720, 60.0, 1.5).expect("a valid mode");
    let mut seat = X11Seat::new("min-follows", &[at_1_5(), smaller], ClockMode::Real, off());
    let larger: OutputId = seat.outputs[0];
    // Opened on the output that stays, so that removing the other moves nothing: only the
    // limits following the outputs can change its size.
    seat.open_on(seat.outputs[1]);
    let client = seat.client();
    let at_larger = in_x11_pixels(&client, (1920.0, 1080.0));
    let (client, window) =
        map_with_minimum(&mut seat.compositor, client, "as-large-as-it", at_larger);
    let (client, sizes) = sizes_until(&mut seat.compositor, client, window, at_larger);
    assert_eq!(sizes.last(), Some(&at_larger), "opened at its minimum");
    wait(&mut seat.compositor, "the window opens", |compositor| {
        compositor
            .windows()
            .into_iter()
            .find(|described| described.title.as_deref() == Some("as-large-as-it"))
            .map(|described| described.id)
    });
    seat.compositor
        .remove_output(larger)
        .expect("the larger output goes");
    let at_smaller = in_x11_pixels(&client, (1280.0 / 1.5, 720.0 / 1.5));
    let (client, sizes) = sizes_until(&mut seat.compositor, client, window, at_smaller);
    println!("its output of {at_larger:?} removed, one of {at_smaller:?} left: {sizes:?}");
    drop(client);
    assert_eq!(
        sizes.last(),
        Some(&at_smaller),
        "its minimum bounded by the output left"
    );
}

/// Maps [`MAX_MENUS_PER_CLIENT`] small override-redirect windows of a new connection to the
/// seat's Xwayland, in row `row` of the output, and waits until X11 maps them all; returns the
/// connection and its menus.
fn map_menus(seat: &mut X11Seat, row: usize) -> (X11Client, Vec<Window>) {
    let client = seat.client();
    step(&mut seat.compositor, client, move |client| {
        let fail = |e: x11rb::errors::ConnectionError| e.to_string();
        let mut menus = Vec::new();
        for index in 0..MAX_MENUS_PER_CLIENT {
            let x = ((index % 16) * 20) as i16;
            let y = (row * 80 + index / 16 * 20) as i16;
            let spec = WindowSpec {
                background: Some(0x00C0_4040),
                ..WindowSpec::menu(&format!("menu-{row}-{index}"), x, y, 8, 8)
            };
            let menu = client.create(&spec)?;
            client.connection.map_window(menu).map_err(fail)?;
            menus.push(menu);
        }
        client.connection.flush().map_err(fail)?;
        for &menu in &menus {
            client.wait_for(
                "a menu mapped",
                |event| matches!(event, Event::MapNotify(mapped) if mapped.window == menu),
            )?;
        }
        Ok(menus)
    })
}

/// The menus of `connections` that `seat`'s output does not draw now.
fn not_drawn(
    seat: &X11Seat,
    output: OutputId,
    connections: &[(X11Client, Vec<Window>)],
) -> Vec<Window> {
    let drawn: Vec<u32> = seat
        .compositor
        .drawn_x11_menus(output)
        .iter()
        .map(|menu| menu.window)
        .collect();
    connections
        .iter()
        .flat_map(|(_, menus)| menus)
        .copied()
        .filter(|menu| !drawn.contains(menu))
        .collect()
}

/// Maps a small override-redirect window of a new connection, a tooltip that draws itself once
/// and never again; returns the connection and the tooltip once X11 maps it.
fn map_tooltip(seat: &mut X11Seat) -> (X11Client, Window) {
    let client = seat.client();
    step(&mut seat.compositor, client, |client| {
        let spec = WindowSpec {
            background: Some(0x0040_40C0),
            ..WindowSpec::menu("tooltip", 600, 600, 40, 20)
        };
        client.open(&spec)
    })
}

/// An X11 menu whose first image is not drawn yet (ADR-0211) shows once it is.
#[test]
fn a_menu_shows_once_its_first_image_is_drawn() {
    let mut seat = X11Seat::new("menu-late", &[at_1_5()], ClockMode::Real, off());
    let output = seat.outputs[0];
    let drawings = crate::late_drawing::Drawings::of(&mut seat.compositor);
    let drawing = drawings.next_is_late();
    let (client, tooltip) = map_tooltip(&mut seat);
    wait(
        &mut seat.compositor,
        "the image is waited for",
        |compositor| (compositor.fences_waited() == 1).then_some(()),
    );
    pump_for(&mut seat.compositor, Duration::from_millis(200));
    assert!(seat.compositor.drawn_x11_menus(output).is_empty());

    drawing.done();
    wait(&mut seat.compositor, "the menu is drawn", |compositor| {
        compositor
            .drawn_x11_menus(output)
            .iter()
            .any(|menu| menu.window == tooltip)
            .then_some(())
    });
    drop(client);
}

/// ADR-0131 counts menus per X11 client, so that one program cannot take every menu of its seat;
/// but an X11 client is a connection. One program opens five connections and maps
/// [`MAX_MENUS_PER_CLIENT`] menus on each: Yuna shows [`MAX_MENUS_PER_XWAYLAND`] of them, the menus
/// one Xwayland shows at once, and no more. Once one connection leaves, the menus that waited
/// show in its menus' place, up to the bound again; the menus of a new connection then wait.
#[test]
fn one_program_with_several_connections_shows_at_most_the_cap_of_menus() {
    const CONNECTIONS: usize = 5;
    let mut seat = X11Seat::new("menu-conns", &[at_1_5()], ClockMode::Real, off());
    let output = seat.outputs[0];
    let mut connections: Vec<(X11Client, Vec<Window>)> = (0..CONNECTIONS)
        .map(|row| map_menus(&mut seat, row))
        .collect();
    let drawn = |seat: &X11Seat| seat.compositor.drawn_x11_menus(output).len();
    wait(&mut seat.compositor, "the menus are drawn", |compositor| {
        (compositor.drawn_x11_menus(output).len() >= MAX_MENUS_PER_XWAYLAND).then_some(())
    });
    pump_for(&mut seat.compositor, Duration::from_millis(500));
    println!(
        "one program, {CONNECTIONS} X11 connections, {MAX_MENUS_PER_CLIENT} menus each: {} drawn",
        drawn(&seat)
    );
    assert_eq!(drawn(&seat), MAX_MENUS_PER_XWAYLAND);

    let (first, gone) = connections.remove(0);
    let waiting = not_drawn(&seat, output, &connections);
    assert_eq!(
        waiting.len(),
        CONNECTIONS * MAX_MENUS_PER_CLIENT - MAX_MENUS_PER_XWAYLAND,
        "the menus past the bound wait"
    );
    drop(first);
    wait(
        &mut seat.compositor,
        "the first connection's menus go, and those that waited show",
        |compositor| {
            let drawn: Vec<u32> = compositor
                .drawn_x11_menus(output)
                .iter()
                .map(|menu| menu.window)
                .collect();
            let shown = !drawn.iter().any(|menu| gone.contains(menu))
                && waiting.iter().all(|menu| drawn.contains(menu));
            shown.then_some(())
        },
    );
    pump_for(&mut seat.compositor, Duration::from_millis(500));
    assert_eq!(drawn(&seat), MAX_MENUS_PER_XWAYLAND);
    connections.push(map_menus(&mut seat, CONNECTIONS));
    pump_for(&mut seat.compositor, Duration::from_millis(500));
    assert_eq!(
        drawn(&seat),
        MAX_MENUS_PER_XWAYLAND,
        "the new menus wait in turn"
    );
    seat.compositor
        .check_windows()
        .expect("the layout and the shells agree");
    drop(connections);
}

/// A program floods its Xwayland with menus over five connections, past the bound of one
/// Xwayland's menus; another program then maps a tooltip, which draws itself once and never
/// again, and waits behind the flood. Once one of the flood's connections leaves, the flood's
/// menus that waited show first, mapped before the tooltip; once the whole flood leaves, the
/// tooltip shows.
#[test]
fn a_programs_tooltip_shows_once_a_flooding_programs_menus_go() {
    const CONNECTIONS: usize = 5;
    let mut seat = X11Seat::new("menu-flood", &[at_1_5()], ClockMode::Real, off());
    let output = seat.outputs[0];
    let mut flood: Vec<(X11Client, Vec<Window>)> = (0..CONNECTIONS)
        .map(|row| map_menus(&mut seat, row))
        .collect();
    wait(&mut seat.compositor, "the flood is drawn", |compositor| {
        (compositor.drawn_x11_menus(output).len() >= MAX_MENUS_PER_XWAYLAND).then_some(())
    });
    let (tooltip_client, tooltip) = map_tooltip(&mut seat);
    let tooltip_drawn = |compositor: &Compositor| {
        compositor
            .drawn_x11_menus(output)
            .iter()
            .any(|menu| menu.window == tooltip)
    };
    pump_for(&mut seat.compositor, Duration::from_millis(500));
    assert!(!tooltip_drawn(&seat.compositor), "past the bound, it waits");

    let (first, _) = flood.remove(0);
    let waiting = not_drawn(&seat, output, &flood);
    drop(first);
    wait(
        &mut seat.compositor,
        "the flood's menus that waited show",
        |compositor| {
            let drawn: Vec<u32> = compositor
                .drawn_x11_menus(output)
                .iter()
                .map(|menu| menu.window)
                .collect();
            waiting
                .iter()
                .all(|menu| drawn.contains(menu))
                .then_some(())
        },
    );
    pump_for(&mut seat.compositor, Duration::from_millis(500));
    assert!(
        !tooltip_drawn(&seat.compositor),
        "the menus that waited longer show first"
    );

    drop(flood);
    wait(&mut seat.compositor, "the tooltip shows", |compositor| {
        tooltip_drawn(compositor).then_some(())
    });
    seat.compositor
        .check_windows()
        .expect("the layout and the shells agree");
    drop(tooltip_client);
}

/// A menu of a window on a hidden workspace waits behind a flood of another program's menus, and
/// draws once more as the flood goes: Yuna shows it then with its window, which no output shows,
/// without a commit of its own. It is called back all the same, as a hidden window's surface:
/// Xwayland commits what it draws after, which it holds until then.
#[test]
fn a_hidden_windows_menu_shown_as_a_flood_goes_is_called_back() {
    let mut seat = X11Seat::new("menu-hidden", &[at_1_5()], ClockMode::Real, off());
    let output = seat.outputs[0];
    let client = seat.client();
    let (client, parent, _, _) =
        open_drawn(&mut seat.compositor, client, &WindowSpec::named("parent"));
    seat.show_workspace("two");
    let flood: Vec<(X11Client, Vec<Window>)> = (0..MAX_MENUS_PER_XWAYLAND / MAX_MENUS_PER_CLIENT)
        .map(|row| map_menus(&mut seat, row))
        .collect();
    wait(&mut seat.compositor, "the flood is drawn", |compositor| {
        (compositor.drawn_x11_menus(output).len() >= MAX_MENUS_PER_XWAYLAND).then_some(())
    });
    let spec = WindowSpec {
        background: Some(0x0040_40C0),
        transient_for: Some(parent),
        ..WindowSpec::menu("menu", 40, 40, 40, 20)
    };
    let (client, menu) = step(&mut seat.compositor, client, move |client| {
        client.open(&spec)
    });
    pump_for(&mut seat.compositor, Duration::from_millis(1_500));

    // Its last callback came: this image is committed at once, and asks for the next one.
    let commits = seat.compositor.seat_commits();
    let (client, ()) = step(&mut seat.compositor, client, move |client| {
        client.draw(menu, &Image::sharp(40, 20))
    });
    wait(
        &mut seat.compositor,
        "its image is committed",
        |compositor| (compositor.seat_commits() > commits).then_some(()),
    );
    drop(flood);
    // Past the second after which a surface shown nowhere is called back.
    pump_for(&mut seat.compositor, Duration::from_millis(1_500));

    let commits = seat.compositor.seat_commits();
    let (client, ()) = step(&mut seat.compositor, client, move |client| {
        client.draw(menu, &Image::sharp(40, 20))
    });
    wait(&mut seat.compositor, "it draws again", |compositor| {
        (compositor.seat_commits() > commits).then_some(())
    });
    drop(client);
}
