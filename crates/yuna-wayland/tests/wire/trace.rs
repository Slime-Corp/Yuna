//! The trace: a line for each message, read or written. libwayland's own lines are compared in `references/wayland`.

use std::cell::RefCell;
use std::net::Shutdown;
use std::os::fd::{AsFd, AsRawFd};
use std::rc::Rc;

use yuna_wayland::wire::{Argument, Ended, Fixed};

use crate::client::{bind, file, get_registry, message, sync, text, words};
use crate::compositor::*;

/// The compositor, its trace on, and where its lines go.
fn traced() -> (Compositor, Rc<RefCell<Vec<String>>>) {
    let mut compositor = Compositor::new();
    let lines = Rc::new(RefCell::new(Vec::new()));
    let to = Rc::clone(&lines);
    let trace = move |_, line: &str| to.borrow_mut().push(line.to_owned());
    compositor.server.set_trace(Some(Box::new(trace)));
    (compositor, lines)
}

#[test]
fn each_message_has_its_line() {
    let (mut compositor, lines) = traced();
    let (mut client, id, thing) = compositor.join(3);
    let global = compositor.global.number();
    assert_eq!(
        lines.take(),
        [
            "wl_display#1.get_registry(new id wl_registry#2)".to_owned(),
            format!(" -> wl_registry#2.global({global}, \"test_thing\", 3)"),
            format!("wl_registry#2.bind({global}, \"test_thing\", 3, new id [unknown]#3)"),
        ]
    );

    let mut body = words(&[u32::MAX, u32::MAX, (-384i32).cast_unsigned()]);
    body.extend(text("a \"b\"\n\u{1b}[2J é\u{9b}2J\u{202e}\u{2028}"));
    body.extend(words(&[0, 3, 0]));
    client.send(&message(THING_NUMBER, SAY, &body));
    client.send(&message(THING_NUMBER, JOIN_ANY, &words(&[THING_NUMBER])));
    client.send(&message(THING_NUMBER, JOIN_ANY, &words(&[0])));
    client.send(&message(
        THING_NUMBER,
        MAKE_BESIDE,
        &words(&[NEXT, THING_NUMBER]),
    ));
    client.send(&message(THING_NUMBER, DESTROY, &[]));
    compositor.round();
    assert_eq!(
        lines.take(),
        [
            "test_thing#3.say(-1, 4294967295, -1.50000000, \"a \"b\"\\n\\u{1b}[2J é\\u{9b}2J\\u{202e}\\u{2028}\", nil, array[3])",
            "test_thing#3.join_any(test_thing#3)",
            "test_thing#3.join_any(nil)",
            "test_thing#3.make_beside(new id test_thing#4, test_thing#3)",
            "test_thing#3.destroy()",
            " -> wl_display#1.delete_id(3)",
        ]
    );
    assert!(tick(&mut compositor, thing, 1).is_err());
    assert_eq!(lines.take(), [""; 0], "nothing is said to one that ended");

    let made = compositor.server.object_at(id, NEXT).expect("made");
    let given = file("");
    let descriptor = Argument::Descriptor(given.as_fd());
    let fixed = Argument::Fixed(Fixed::from(0.25));
    let server = &mut compositor.server;
    server.send(made, GIVEN, &[descriptor]).expect("sent");
    let (int, uint) = (Argument::Int(0), Argument::Uint(0));
    let (bytes, none) = (Argument::Text(Some(b"\xff")), Argument::Text(None));
    let said = [int, uint, fixed, bytes, none, Argument::Array(&[])];
    server.send(made, SAID, &said).expect("sent");
    server.error(made, 7, "no");
    assert_eq!(
        lines.take(),
        [
            format!(" -> test_thing#4.given(fd {})", given.as_raw_fd()),
            " -> test_thing#4.said(0, 0, 0.25000000, \"\u{fffd}\", nil, array[0])".to_owned(),
            " -> wl_display#1.error(test_thing#4, 7, \"no\")".to_owned(),
        ]
    );
}

#[test]
fn a_message_refused_has_no_line_but_its_error() {
    let (mut compositor, lines) = traced();
    let (mut client, _, _) = compositor.join(1);
    lines.take();
    client.send(&message(THING_NUMBER, LATE, &[]));
    compositor.round();
    let lines = lines.take();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].starts_with(" -> wl_display#1.error(wl_display#1, 1, \""),
        "{lines:?}"
    );
}

/// libwayland refuses the number before it writes its line, and says an unknown global after.
#[test]
fn a_bind_of_a_wrong_number_has_no_line_and_one_of_no_global_has() {
    for (number, global, told) in [(4000, 1, 1), (NEXT, 99, 2)] {
        let (mut compositor, lines) = traced();
        let (mut client, _, _) = compositor.join(1);
        lines.take();
        client.send(&bind(REGISTRY, global, "a\u{1b}c", 1, number));
        compositor.round();
        let lines = lines.take();
        assert_eq!(lines.len(), told, "{lines:?}");
        assert!(
            lines.iter().all(|line| !line.contains('\u{1b}')),
            "{lines:?}"
        );
        let [(_, Ended::Error(error))] = &compositor.notes.ended[..] else {
            panic!("{:?}", compositor.notes.ended);
        };
        assert!(!error.message.contains('\u{1b}'), "{error:?}");
    }
}

/// A client that shut its reading side is told nothing more, though its requests are still read.
#[test]
fn an_event_that_does_not_go_has_no_line() {
    let (mut compositor, lines) = traced();
    let (client, _, thing) = compositor.join(1);
    client.stream.shutdown(Shutdown::Read).expect("shut");
    tick(&mut compositor, thing, 1).expect("queued");
    compositor.server.flush(&mut compositor.notes);
    lines.take();
    assert!(tick(&mut compositor, thing, 2).is_err());
    assert_eq!(lines.take(), [""; 0]);
}

#[test]
fn it_stops_when_asked() {
    let (mut compositor, lines) = traced();
    let (mut client, _, _) = compositor.join(1);
    lines.take();
    compositor.server.set_trace(None);
    client.send(&sync(NEXT));
    client.send(&get_registry(NEXT));
    compositor.round();
    assert!(lines.take().is_empty());
    assert_eq!(client.events().len(), 3);
}
