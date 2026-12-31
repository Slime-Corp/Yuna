//! Where the two clients differ on purpose, each shown: the list is `src/lib.rs`'s.

use std::io::{IoSlice, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;

use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags, sendmsg};
use uwui_dbus::{Body, Descriptors, Message, ObjectPath};
use yuna_dbus_reference::replaced;

/// A header's bytes, with the fields `fields`, each a code and an encoded variant of a string or of a number.
fn header(kind: u8, fields: &[(u8, Field)]) -> Vec<u8> {
    let mut array = Vec::new();
    for (code, field) in fields {
        array.resize(array.len().next_multiple_of(8), 0);
        array.push(*code);
        match field {
            Field::Text(letter, text) => {
                array.extend([1, *letter, 0]);
                array.extend(u32::try_from(text.len()).expect("short").to_le_bytes());
                array.extend(text.as_bytes());
                array.push(0);
            }
            Field::Number(number) => {
                array.extend([1, b'u', 0]);
                array.extend(number.to_le_bytes());
            }
        }
    }
    let mut bytes = vec![b'l', kind, 0, 1, 0, 0, 0, 0, 5, 0, 0, 0];
    bytes.extend(u32::try_from(array.len()).expect("short").to_le_bytes());
    bytes.extend(array);
    bytes.resize(bytes.len().next_multiple_of(8), 0);
    bytes
}

enum Field {
    Text(u8, String),
    Number(u32),
}

fn text(letter: u8, text: &str) -> Field {
    Field::Text(letter, text.to_owned())
}

/// A signal's path, interface and member.
fn signal() -> Vec<(u8, Field)> {
    vec![
        (1, text(b'o', "/a")),
        (2, text(b's', "a.b")),
        (3, text(b's', "c")),
    ]
}

/// What each client says of `bytes`: whether it reads them.
fn read_by(bytes: &[u8]) -> (bool, bool) {
    (
        replaced::Message::decode(bytes).is_ok(),
        Message::decode(bytes).is_ok(),
    )
}

#[test]
fn one_structure_and_its_fields_as_arguments_are_told_apart() {
    type Reference = (String, ObjectPath);
    let reference = || (":1.4".to_owned(), ObjectPath::new("/a").expect("a path"));
    let structure = Message::signal("/a", "a.b", "c", Body::new((reference(),)).expect("a body"));
    let arguments = Message::signal("/a", "a.b", "c", Body::new(reference()).expect("a body"));
    for (message, is_structure) in [(structure, true), (arguments, false)] {
        let bytes = message.encode(3).expect("written");
        let new = Message::decode(&bytes).expect("read");
        assert_eq!(new.body::<(Reference,)>().is_ok(), is_structure);
        assert_eq!(new.body::<Reference>().is_ok(), !is_structure);
        let old = replaced::Message::decode(&bytes).expect("read");
        type OldReference = (String, zbus::wire::OwnedObjectPath);
        assert!(old.body::<OldReference>("(so)").is_ok());
        assert!(old.body::<OldReference>("so").is_ok());
    }
}

#[test]
fn a_header_that_breaks_the_rules_is_refused_as_it_comes() {
    assert_eq!(read_by(&header(4, &signal())), (true, true));
    let with = |code, field| {
        let mut fields = signal();
        fields.push((code, field));
        read_by(&header(4, &fields))
    };
    assert_eq!(
        with(7, text(b's', "no bus name")),
        (true, false),
        "a sender"
    );
    assert_eq!(with(3, text(b's', "d")), (true, false), "a member twice");
    assert_eq!(with(0, text(b's', "d")), (true, false), "a field of code 0");
    let long = "x".repeat(70_000);
    assert_eq!(
        with(100, text(b's', &long)),
        (true, false),
        "70 KB of header"
    );
    // A field that the specification may add is ignored by both.
    assert_eq!(with(100, text(b's', "d")), (true, true));
}

#[test]
fn a_signal_that_answers_a_call_answers_none() {
    let mut fields = signal();
    fields.push((5, Field::Number(9)));
    let bytes = header(4, &fields);
    let old = replaced::Message::decode(&bytes).expect("read");
    let new = Message::decode(&bytes).expect("read");
    assert_eq!((old.reply_serial, new.reply_serial), (Some(9), None));
}

#[test]
fn a_string_with_a_zero_is_not_sent() {
    assert!(replaced::Body::new("s", "a\0b").is_ok());
    assert!(Body::new(("a\0b",)).is_err());
}

#[test]
fn arguments_in_one_structure_are_not_two() {
    let body = Body::new((("a", "b"),)).expect("a body");
    let bytes = Message::signal("/a", "a.b", "c", body)
        .encode(1)
        .expect("written");
    let old = replaced::Message::decode(&bytes).expect("read");
    let new = Message::decode(&bytes).expect("read");
    assert!(old.body::<(String, String)>("ss").is_ok());
    assert!(new.body::<(String, String)>().is_err());
}

#[test]
fn a_body_of_too_many_values_is_not_read() {
    // Two bytes each, the padding aside: 300,000 numbers, more than 262,144 values.
    let bytes = {
        let old = replaced::Body::new("aq", &vec![7_u16; 300_000]).expect("a body");
        replaced::Message::signal("/a", "a.b", "c", old)
            .encode(1)
            .expect("written")
    };
    let old = replaced::Message::decode(&bytes).expect("read");
    let new = Message::decode(&bytes).expect("read");
    assert!(old.body::<Vec<u16>>("aq").is_ok());
    assert!(new.body::<(Vec<u16>,)>().is_err());
}

/// A connection of each client, authenticated, and its bus.
fn connections() -> (
    (replaced::Connection, UnixStream),
    (uwui_dbus::Connection, UnixStream),
) {
    let (ours, mut bus) = UnixStream::pair().expect("a pair of sockets");
    let old = replaced::Connection::over(OwnedFd::from(ours)).expect("a connection");
    bus.write_all(b"OK 00\r\n").expect("a write");
    let old = (old, bus);
    let (ours, mut bus) = UnixStream::pair().expect("a pair of sockets");
    let new = uwui_dbus::Connection::over(ours, Descriptors::Refused).expect("a connection");
    bus.write_all(b"OK 00\r\nAGREE_UNIX_FD\r\n")
        .expect("a write");
    (old, (new, bus))
}

/// The former client dropped it, and whoever waited for this reply never heard of it.
#[test]
fn a_reply_with_a_file_descriptor_comes_without_it() {
    let reply = header(2, &[(5, Field::Number(3)), (9, Field::Number(1))]);
    let ((mut old, old_bus), (mut new, new_bus)) = connections();
    for bus in [&old_bus, &new_bus] {
        let mut space = [std::mem::MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut control = SendAncillaryBuffer::new(&mut space);
        let descriptors = [old_bus.as_fd()];
        assert!(control.push(SendAncillaryMessage::ScmRights(&descriptors)));
        sendmsg(
            bus,
            &[IoSlice::new(&reply)],
            &mut control,
            SendFlags::empty(),
        )
        .expect("sent");
    }
    assert!(old.read().expect("it goes on").is_empty());
    let mut came = new.read().expect("it goes on");
    let reply = came.pop().expect("the reply");
    assert_eq!(reply.reply_serial, Some(3));
    assert!(reply.into_descriptors().is_empty());
}

/// The former client lost it, an answer waited for among others, with the bus.
#[test]
fn what_came_before_a_fault_is_given_before_the_failure() {
    let good = header(2, &[(5, Field::Number(3))]);
    let mut broken = good.clone();
    broken[0] = b'x';
    let stream = [good, broken].concat();
    let ((mut old, mut old_bus), (mut new, mut new_bus)) = connections();
    old_bus.write_all(&stream).expect("a write");
    new_bus.write_all(&stream).expect("a write");
    assert!(old.read().is_err());
    let came = new.read().expect("the message that came before");
    assert_eq!(came.len(), 1);
    assert_eq!(came[0].reply_serial, Some(3));
    assert!(new.failure().is_some());
    assert!(new.read().is_err());
}

/// The former client's connection failed, and its bus was lost for one long message.
#[test]
fn a_message_past_4_mib_comes_without_its_arguments() {
    // The signature `ay`, whose length takes one byte where a string's takes four.
    let mut long = header(4, &signal());
    let fields_end = 16 + u32::from_le_bytes([long[12], long[13], long[14], long[15]]) as usize;
    long.truncate(fields_end);
    long.resize(long.len().next_multiple_of(8), 0);
    long.extend([8, 1, b'g', 0, 2, b'a', b'y', 0]);
    let fields = u32::try_from(long.len() - 16).expect("short");
    long[12..16].copy_from_slice(&fields.to_le_bytes());
    let bytes = 5_u32 << 20;
    long[4..8].copy_from_slice(&(bytes + 4).to_le_bytes());
    long.extend(bytes.to_le_bytes());
    long.resize(long.len() + bytes as usize, 7);
    long.extend(header(4, &signal()));

    let ((mut old, mut old_bus), (mut new, mut new_bus)) = connections();
    let mut old_failed = false;
    let mut came = Vec::new();
    for piece in long.chunks(60_000) {
        if !old_failed {
            old_bus.write_all(piece).expect("a write");
            old_failed = old.read().is_err();
        }
        new_bus.write_all(piece).expect("a write");
        came.extend(new.read().expect("it goes on"));
    }
    came.extend(new.read().expect("it goes on"));
    assert!(old_failed);
    assert_eq!(came.len(), 2);
    assert!(matches!(
        came[0].body::<(Vec<u8>,)>(),
        Err(uwui_dbus::MessageError::TooLong(_))
    ));
    assert!(came[1].signature().is_empty());
}
