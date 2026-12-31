//! What each client's connection gives of the same stream, a bus played by the test: right messages and broken ones, in
//! pieces of any size; and who fails, and when.

mod both;

use std::io::Write;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;

use both::{bodies, messages, names, texts};
use proptest::prelude::*;
use uwui_dbus::Descriptors;
use yuna_dbus_reference::{Reading, replaced};

/// What a connection gave: its messages, the name that the bus gave it, and whether it goes on.
#[derive(Debug, PartialEq)]
struct Given {
    messages: Vec<Reading>,
    name: Option<String>,
    goes_on: bool,
}

/// `Hello`'s answer, the first message of a bus, to a client's first call.
fn welcome() -> Vec<u8> {
    let mut hello = uwui_dbus::Message::method_call(
        uwui_dbus::BUS_NAME,
        uwui_dbus::BUS_PATH,
        uwui_dbus::BUS_INTERFACE,
        "Hello",
        uwui_dbus::Body::empty(),
    );
    hello.serial = 1;
    let body = uwui_dbus::Body::new((":1.7",)).expect("a body");
    let mut answer = uwui_dbus::Message::method_return(&hello, body);
    answer.sender = Some(uwui_dbus::BUS_NAME.to_owned());
    answer.encode(1).expect("written")
}

/// What `$connection` gives of `$pieces`, each written then read, by `$reading`.
macro_rules! given {
    ($connection:expr, $bus:ident, $pieces:ident, $reading:path) => {{
        let mut connection = $connection;
        let mut messages = Vec::new();
        for piece in $pieces {
            $bus.write_all(piece).expect("the socket takes a piece");
            // Until nothing is left: a read may stop before the end of what came.
            while let Ok(read) = connection.read() {
                if read.is_empty() {
                    break;
                }
                messages.extend(read.iter().map($reading));
            }
            if connection.failure().is_some() {
                break;
            }
        }
        Given {
            messages,
            name: connection.unique_name().map(str::to_owned),
            goes_on: connection.failure().is_none(),
        }
    }};
}

/// What each client gives of `stream`, which follows the answers to its authentication, in pieces of `size`.
fn both_given(stream: &[u8], size: usize) -> (Given, Given) {
    let (ours, mut bus) = UnixStream::pair().expect("a pair of sockets");
    let said = [b"OK 0123456789abcdef\r\n", stream].concat();
    let pieces = said.chunks(size);
    let connection = replaced::Connection::over(OwnedFd::from(ours)).expect("a connection");
    let old = given!(connection, bus, pieces, Reading::of_replaced);

    let (ours, mut bus) = UnixStream::pair().expect("a pair of sockets");
    let said = [b"OK 0123456789abcdef\r\nAGREE_UNIX_FD\r\n", stream].concat();
    let pieces = said.chunks(size);
    let connection = uwui_dbus::Connection::over(ours, Descriptors::Refused).expect("a connection");
    let new = given!(connection, bus, pieces, Reading::of_uwui);
    (old, new)
}

/// What is done to a message on its way.
#[derive(Debug, Clone)]
enum Fault {
    None,
    /// Another version of the protocol: the message is left out.
    Version,
    /// A kind that the specification may add: left out.
    Kind,
    /// A serial of 0: left out.
    Serial,
    /// Padding that is not zero, or another byte of the header's, changed.
    Byte(usize, u8),
    /// A byte order that is none: nothing after it can be followed.
    Order,
    /// A length past the 128 MiB of the specification: neither.
    Length,
}

fn faults() -> impl Strategy<Value = Fault> {
    prop_oneof![
        6 => Just(Fault::None),
        1 => Just(Fault::Version),
        1 => Just(Fault::Kind),
        1 => Just(Fault::Serial),
        1 => (16_usize..64, any::<u8>()).prop_map(|(at, byte)| Fault::Byte(at, byte)),
        1 => Just(Fault::Order),
        1 => Just(Fault::Length),
    ]
}

/// Whether both read `bytes`, one message, alike: what one alone refuses is `faulty.rs`'s.
fn is_read_alike(bytes: &[u8]) -> bool {
    match (
        replaced::Message::decode(bytes),
        uwui_dbus::Message::decode(bytes),
    ) {
        (Ok(old), Ok(new)) => Reading::of_replaced(&old) == Reading::of_uwui(&new),
        (Err(_), Err(_)) => true,
        _ => false,
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Both follow the stream past the same messages, give the same ones in the same order, and fail at the same place.
    /// The former client then loses the messages that came in the same read as the fault: `uwui-dbus` gives all that the
    /// former one gives of the stream cut before it.
    #[test]
    fn a_stream_with_faults_is_followed_alike(
        sent in proptest::collection::vec(
            (names(), texts(), any::<u32>(), any::<prop::sample::Index>(), 0_usize..4, faults()),
            0..12,
        ),
        size in prop_oneof![1_usize..40, Just(4096), Just(60_000)],
    ) {
        let mut stream = welcome();
        let mut followed = None;
        for (rank, (names, texts, number, shape, kind, fault)) in sent.into_iter().enumerate() {
            let bodies = bodies(&texts, &[number], 1.5);
            let message = &messages(&names, &bodies[shape.index(bodies.len())], 0)[kind];
            let serial = u32::try_from(rank + 2).expect("a small number");
            let Ok(mut bytes) = message.uwui.encode(serial) else {
                continue;
            };
            match &fault {
                Fault::None => {}
                Fault::Version => bytes[3] = 2,
                Fault::Kind => bytes[1] = 9,
                Fault::Serial => bytes[8..12].fill(0),
                Fault::Byte(at, byte) => {
                    let at = *at % bytes.len();
                    if at >= 16 {
                        bytes[at] = *byte;
                    }
                }
                Fault::Order => bytes[0] = b'x',
                Fault::Length => bytes[4..8].fill(0xff),
            }
            if is_read_alike(&bytes) {
                if matches!(fault, Fault::Order | Fault::Length) {
                    followed.get_or_insert(stream.len());
                }
                stream.extend(bytes);
            }
        }
        let (old, new) = both_given(&stream, size);
        let (old_until_the_fault, _) = both_given(&stream[..followed.unwrap_or(stream.len())], size);
        prop_assert_eq!(&old_until_the_fault.messages, &new.messages);
        prop_assert!(new.messages.starts_with(&old.messages), "{:?}", old.messages);
        prop_assert_eq!(new.goes_on, followed.is_none());
        prop_assert_eq!(old.goes_on, new.goes_on);
        prop_assert_eq!(old.name.as_deref(), Some(":1.7"));
        prop_assert_eq!(new.name.as_deref(), Some(":1.7"));
    }

    /// Whatever a bus says first, neither client panics, and both take or refuse it alike.
    #[test]
    fn an_answer_to_the_authentication_is_taken_or_refused_alike(
        line in prop_oneof!["[A-Z]{0,8}( [a-z0-9]{0,8})?", "OK[a-z ]{0,4}", Just("x".repeat(600))],
        size in 1_usize..700,
    ) {
        let said = format!("{line}\r\n");
        let (ours, mut bus) = UnixStream::pair().expect("a pair of sockets");
        let pieces = said.as_bytes().chunks(size);
        let connection = replaced::Connection::over(OwnedFd::from(ours)).expect("a connection");
        let old = given!(connection, bus, pieces, Reading::of_replaced);
        let (ours, mut bus) = UnixStream::pair().expect("a pair of sockets");
        let pieces = said.as_bytes().chunks(size);
        let connection =
            uwui_dbus::Connection::over(ours, Descriptors::Refused).expect("a connection");
        let new = given!(connection, bus, pieces, Reading::of_uwui);
        prop_assert_eq!(old, new);
    }
}

/// A flood of small messages comes whole and in order through both, whatever each takes at a time.
#[test]
fn a_flood_comes_whole_through_both() {
    let mut stream = welcome();
    for serial in 2..20_002_u32 {
        let body = uwui_dbus::Body::new((serial,)).expect("a body");
        let signal = uwui_dbus::Message::signal("/a", "a.b", "Changed", body);
        stream.extend(signal.encode(serial).expect("written"));
    }
    let (old, new) = both_given(&stream, 60_000);
    assert_eq!(new.messages.len(), 20_000);
    assert_eq!(old, new);
}
