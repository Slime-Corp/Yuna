//! libwayland's `WAYLAND_DEBUG=server` judges the trace of Yuna's wire: line for line, but for the time, which Yuna's
//! has not, and the numbers of descriptors, which no two programs share.
//!
//! libwayland writes to the program's standard error alone: the test starts itself again to read it.

#[allow(dead_code, reason = "shared with the tests of the protocols' messages")]
mod both;
#[path = "../../../crates/yuna-wayland/tests/wire/client.rs"]
#[allow(
    dead_code,
    reason = "shared with the wire's own tests, which use the rest"
)]
mod client;
#[path = "../../../crates/yuna-wayland/tests/wire/compositor.rs"]
#[allow(
    dead_code,
    reason = "shared with the wire's own tests, which use the rest"
)]
mod compositor;
#[path = "../../../crates/yuna-wayland/tests/wire/typed.rs"]
#[allow(dead_code, reason = "shared with the tests of the protocols' messages")]
mod typed;

use std::process::Command;

use yuna_wayland::protocol::wayland::{wl_fixes, wl_surface};
use yuna_wayland::wire::{Argument, Fixed, Sent};

use both::*;
use client::{bind, message, sync, words};
use compositor::*;

/// What a line of Yuna's begins with, in the output of the program started again.
const YUNAS: &str = "yuna: ";

/// The session, whose lines both write. Started by the test below alone.
#[test]
#[ignore = "started by `the_trace_is_libwaylands`"]
fn traced() {
    let mut both = Both::new();
    let trace = |_, line: &str| println!("{YUNAS}{line}");
    both.yuna.server.set_trace(Some(Box::new(trace)));
    both.offer(wl_fixes::INTERFACE, 2);
    both.offer(wl_surface::INTERFACE, 7);
    let mut pair = both.join(3);
    let things = both.living(&pair, &THING);
    let thing = things[0];

    let said = |fixed: i32, text: &[u8]| {
        let mut body = words(&[fixed.cast_unsigned(), 7, fixed.cast_unsigned()]);
        body.extend(bytes_of_text(text));
        body.extend(words(&[0, 5, 0, 0]));
        body
    };
    let fixed = [0, 1, -1, 255, 256, -256, -257, 384, i32::MAX, i32::MIN + 1];
    for fixed in fixed {
        pair.send(&message(
            THING_NUMBER,
            SAY,
            &said(fixed, "é \"quoted\"".as_bytes()),
        ));
    }
    both.compare(&mut pair, "say");
    for (opcode, body) in [
        (JOIN, words(&[THING_NUMBER])),
        (JOIN_ANY, words(&[0])),
        (JOIN_ANY, words(&[REGISTRY])),
        (MAKE, words(&[NEXT])),
        (LATE, Vec::new()),
    ] {
        pair.send(&message(THING_NUMBER, opcode, &body));
    }
    pair.send_with(
        &message(THING_NUMBER, GIVE, &words(&[1])),
        &["1".to_owned()],
    );
    pair.send(&message(NEXT, DESTROY, &[]));
    pair.send(&sync(NEXT + 1));
    both.compare(&mut pair, "requests");

    let (int, uint) = (Argument::Int(-5), Argument::Uint(5));
    let number = Argument::Fixed(Fixed::from_bits(-300));
    let (text, none) = (Argument::Text(Some(b"text")), Argument::Text(None));
    let arguments: [Sent<'_>; 6] = [int, uint, number, text, none, Argument::Array(&[1, 2, 3])];
    tell(&mut both, &pair, thing, SAID, &arguments);
    tell(&mut both, &pair, thing, JOINED, &[Argument::Object(None)]);
    tell(
        &mut both,
        &pair,
        thing,
        JOINED,
        &[Argument::Object(Some(thing.1))],
    );
    tell(&mut both, &pair, thing, EVENT_LATE, &[]);
    let made = both.yuna.server.create(pair.id, &THING, 1).expect("made");
    both.libwayland.create(pair.judged, &THING, 1);
    tell(&mut both, &pair, thing, MADE, &[Argument::NewObject(made)]);
    both.compare(&mut pair, "events");

    let (fixes, surface) = (NEXT, NEXT + 1);
    let global = |at: usize| both.globals[at].0.number();
    let (of_fixes, of_surface) = (global(1), global(2));
    pair.send(&bind(REGISTRY, of_fixes, "wl_fixes", 2, fixes));
    pair.send(&bind(REGISTRY, of_surface, "wl_surface", 6, surface));
    // `damage`, then `frame`.
    pair.send(&message(surface, 2, &words(&[1, 2, u32::MAX, 4])));
    pair.send(&message(surface, 3, &words(&[surface + 1])));
    both.compare(&mut pair, "a surface");
    let (ours, judged) = both.globals[2];
    both.yuna.server.withdraw(ours);
    both.libwayland.withdraw(judged);
    // `ack_global_remove`, then `destroy_registry`.
    pair.send(&message(fixes, 2, &words(&[REGISTRY, of_surface])));
    pair.send(&message(fixes, 1, &words(&[REGISTRY])));
    both.compare(&mut pair, "fixes");
    // Refused: its registry has ended.
    pair.send(&message(fixes, 2, &words(&[REGISTRY, of_surface])));
    both.compare(&mut pair, "a registry that ended");
}

/// A line without what no two programs share: the number of a descriptor, and an error's words.
fn plain(line: &str) -> String {
    let line = match line.split_once("(fd ") {
        Some((before, rest)) => {
            let rest = rest.trim_start_matches(|digit: char| digit.is_ascii_digit());
            format!("{before}(fd N{rest}")
        }
        None => line.to_owned(),
    };
    match line.split_once(", \"") {
        Some((before, _)) if line.contains("wl_display#1.error") => before.to_owned(),
        _ => line,
    }
}

#[test]
fn the_trace_is_libwaylands() {
    let program = std::env::current_exe().expect("this program");
    let output = Command::new(program)
        .args(["--ignored", "--exact", "traced", "--nocapture"])
        .env("WAYLAND_DEBUG", "server")
        .output()
        .expect("started");
    let [ours, judged] = [&output.stdout, &output.stderr].map(|said| String::from_utf8_lossy(said));
    assert!(output.status.success(), "{judged}");
    let ours: Vec<_> = ours
        .lines()
        .filter_map(|line| line.split_once(YUNAS).map(|(_, line)| plain(line)))
        .collect();
    // `[12:34:56.123456] `, then the line.
    let judged: Vec<_> = judged
        .lines()
        .filter_map(|line| line.strip_prefix('[')?.split_once("] "))
        .map(|(_, line)| plain(line))
        .collect();
    assert!(ours.len() >= 40, "{ours:#?}");
    assert_eq!(ours, judged);
}
