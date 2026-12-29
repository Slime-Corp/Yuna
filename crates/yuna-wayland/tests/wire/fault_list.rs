//! The messages that break the protocol, for these tests and for `references/wayland`, where libwayland
//! judges each.

use crate::client::{bind, message, sized, text, words};
use crate::compositor::*;

const INVALID_OBJECT: u32 = 0;
const INVALID_METHOD: u32 = 1;

/// The arguments of `say`, with `long` in the place of its first text's length.
pub fn say(long: Option<u32>) -> Vec<u8> {
    let mut body = words(&[1, 2, 256]);
    let mut first = text("abc");
    if let Some(long) = long {
        first[..4].copy_from_slice(&long.to_ne_bytes());
    }
    body.extend(first);
    body.extend(words(&[0, 0]));
    body
}

/// Each faulty message, and the object and the code of its answer.
pub fn faults(global: u32) -> Vec<(&'static str, Vec<u8>, u32, u32)> {
    let display = 1;
    let method = |name, bytes| (name, bytes, display, INVALID_METHOD);
    let object = |name, bytes| (name, bytes, display, INVALID_OBJECT);
    let registry = |name, bytes| (name, bytes, REGISTRY, INVALID_OBJECT);
    let thing = |opcode, body: &[u8]| message(THING_NUMBER, opcode, body);
    let mut unended = say(None);
    unended[16..20].copy_from_slice(b"abcd");
    let mut holed = say(None);
    holed[17] = 0;
    let mut bind_null = words(&[global, 0]);
    bind_null.extend(words(&[1, NEXT]));

    let mut faults = vec![
        object("an object that is not", message(77, 0, &[])),
        object("the object 0", message(0, 0, &[])),
        object(
            "an object of the server's that is not",
            message(0xff00_0000, 0, &[]),
        ),
        object("the highest number", message(u32::MAX, 0, &[])),
        method("a request that is not", thing(99, &[])),
        method("a request after the last", thing(11, &[])),
        method("a request of a later version", thing(LATE, &[])),
        method("no argument", thing(SAY, &[])),
        method("an argument cut", thing(SAY, &say(None)[..13])),
        method("a last argument missing", thing(SAY, &say(None)[..24])),
        method(
            "a text longer than its message",
            thing(SAY, &say(Some(4000))),
        ),
        method(
            "a text of the greatest length",
            thing(SAY, &say(Some(u32::MAX))),
        ),
        method(
            "a text that overflows as it is rounded",
            thing(SAY, &say(Some(u32::MAX - 3))),
        ),
        method("a text absent where one is due", thing(SAY, &say(Some(0)))),
        method("a text without its zero", thing(SAY, &unended)),
        method("a text with a zero inside", thing(SAY, &holed)),
        method("a new object 0", thing(MAKE, &words(&[0]))),
        method(
            "a new object that exists",
            thing(MAKE, &words(&[THING_NUMBER])),
        ),
        method(
            "a new object that leaves a gap",
            thing(MAKE, &words(&[NEXT + 1])),
        ),
        method(
            "a new object of the server's range",
            thing(MAKE, &words(&[0xff00_0000])),
        ),
        method("no object where one is due", thing(JOIN, &words(&[0]))),
        method("an object that does not exist", thing(JOIN, &words(&[77]))),
        method(
            "an object of another interface",
            thing(JOIN, &words(&[REGISTRY])),
        ),
        method(
            "an object that the message makes",
            thing(MAKE_BESIDE, &words(&[NEXT, NEXT])),
        ),
        method(
            "a second new object that leaves a gap",
            thing(MAKE_TWO, &words(&[NEXT, NEXT + 2])),
        ),
        method("no descriptor", thing(GIVE, &words(&[1]))),
        method("a size of 0", sized(THING_NUMBER, WORK, 0, &[])),
        method("a size of 4", sized(THING_NUMBER, WORK, 4, &[])),
        method("a size of 7 for sync", sized(1, 0, 7, &words(&[NEXT]))),
        method("a size of 11 for sync", sized(1, 0, 11, &words(&[NEXT]))),
        method("a size over 4,096", sized(THING_NUMBER, WORK, 4100, &[])),
        method(
            "the greatest size",
            sized(THING_NUMBER, WORK, u16::MAX, &[]),
        ),
        method(
            "a registry of a number used",
            message(1, 1, &words(&[REGISTRY])),
        ),
        method(
            "a bind without its interface's name",
            message(REGISTRY, 0, &bind_null),
        ),
        method("a bind of no argument", message(REGISTRY, 0, &[])),
        method(
            "a bind to a number used",
            bind(REGISTRY, global, "test_thing", 1, 1),
        ),
        method(
            "a bind to a number used, of no global",
            bind(REGISTRY, 99, "test_thing", 1, 1),
        ),
        registry(
            "a bind of no global",
            bind(REGISTRY, 99, "test_thing", 1, NEXT),
        ),
        registry(
            "a bind of another interface",
            bind(REGISTRY, global, "wl_seat", 1, NEXT),
        ),
        registry(
            "a bind of version 0",
            bind(REGISTRY, global, "test_thing", 0, NEXT),
        ),
        registry(
            "a bind of a later version",
            bind(REGISTRY, global, "test_thing", 4, NEXT),
        ),
    ];
    // libwayland's `connection_demarshal_failures`: lengths near the end of 32 bits.
    for back in [1, 2, 3, 4, 0x1000, 0x3000, 0x4000, 0x5000] {
        faults.push(method(
            "a length that overflows",
            thing(SAY, &say(Some(0u32.wrapping_sub(back)))),
        ));
    }
    faults
}
