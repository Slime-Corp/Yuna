//! Yuna's wire and libwayland side by side, given the same bytes and the same events, and compared.

use std::collections::{BTreeSet, VecDeque};
use std::os::fd::{AsFd, BorrowedFd};

use proptest::prelude::*;
use yuna_wayland::protocol::wayland::wl_registry;
use yuna_wayland::wire::{Argument, ClientId, Ended, GlobalId, Interface, ObjectId, Sent};
use yuna_wayland_reference::libwayland::{JudgedClient, JudgedGlobal, Libwayland, Value};

use crate::client::{Event, RawClient, bind, content, file, get_registry, words};
use crate::compositor::*;

pub const SERVERS_FIRST: u32 = 0xff00_0000;

/// The numbers of objects that are looked at, more than a session makes.
fn numbers() -> impl Iterator<Item = u32> {
    (1..128).chain(SERVERS_FIRST..SERVERS_FIRST + 64)
}

/// Yuna's wire and libwayland, side by side.
pub struct Both {
    pub yuna: Compositor,
    pub libwayland: Libwayland,
    pub globals: Vec<(GlobalId, JudgedGlobal)>,
    /// Whether a request made two objects of one number: the one message that Yuna refuses and libwayland lets pass.
    /// Nothing is compared any more.
    pub parted: bool,
}

/// A client of each.
pub struct Pair {
    pub of_yuna: RawClient,
    pub of_libwayland: RawClient,
    pub id: ClientId,
    pub judged: JudgedClient,
    /// The numbers that a right client believes used.
    pub used: BTreeSet<u32>,
    /// The numbers of its registries: a message that is spoilt may make one too.
    pub registries: BTreeSet<u32>,
    /// The numbers told free by one of the two, and not yet by the other: each sends them with the next event,
    /// which comes in another round where the rounds are not of one size.
    pub ahead: [VecDeque<Event>; 2],
}

impl Both {
    pub fn new() -> Self {
        let yuna = Compositor::new();
        let mut libwayland = Libwayland::new(UNREAD_LIMIT);
        let first = libwayland.offer(&THING, THING.version);
        Self {
            globals: vec![(yuna.global, first)],
            yuna,
            libwayland,
            parted: false,
        }
    }

    /// Offers the same global by both.
    pub fn offer(&mut self, interface: &'static Interface, version: u32) {
        let global = self.yuna.server.offer(interface, version, |_| true);
        let judged = self.libwayland.offer(interface, version);
        self.globals.push((global, judged));
    }

    pub fn connect(&mut self) -> Pair {
        let (of_yuna, id) = self.yuna.connect(Trust::Any);
        let (of_libwayland, socket) = RawClient::pair();
        Pair {
            of_yuna,
            of_libwayland,
            id,
            judged: self.libwayland.connect(socket),
            used: BTreeSet::from([1]),
            registries: BTreeSet::new(),
            ahead: Default::default(),
        }
    }

    /// A client with a registry and a thing.
    pub fn join(&mut self, version: u32) -> Pair {
        let mut pair = self.connect();
        let global = self.yuna.global.number();
        pair.send(&get_registry(REGISTRY));
        pair.send(&bind(REGISTRY, global, THING.name, version, THING_NUMBER));
        pair.used.extend([REGISTRY, THING_NUMBER]);
        self.compare(&mut pair, "joining");
        pair
    }

    /// A round of each, then everything that may be seen of both.
    pub fn compare(&mut self, pair: &mut Pair, after: &str) {
        if self.parted {
            return;
        }
        // Those that may have heard of a global since the last comparison lived at its end.
        let registries = self.living(pair, wl_registry::INTERFACE);
        pair.registries
            .extend(registries.iter().map(|(number, _)| number));
        // One round of Yuna's reads once, up to where descriptors came: the steps since the last comparison
        // sent fewer of these than so many.
        for _ in 0..70 {
            self.yuna.round();
        }
        for _ in 0..3 {
            self.libwayland.round();
        }
        let judged = self.libwayland.take_requests();
        let twice = judged
            .iter()
            .position(|(_, name, said)| name == "make_two" && said[0] == said[1]);
        let notes = &mut self.yuna.notes;
        let requests: Vec<_> = notes
            .requests
            .drain(..)
            .map(|(object, name, said)| (object, name.to_owned(), said))
            .collect();
        if let Some(twice) = twice {
            self.parted = true;
            assert_eq!(requests, judged[..twice], "requests before it, {after}");
            let ended = notes.ended.last();
            assert!(
                matches!(ended, Some((id, Ended::Error(_))) if *id == pair.id),
                "{ended:?}, {after}"
            );
            return;
        }
        assert_eq!(requests, judged, "requests, {after}");
        let destroyed: Vec<_> = notes.destroyed.drain(..).map(ObjectId::number).collect();
        assert_eq!(
            destroyed,
            self.libwayland.take_destroyed(),
            "destroyed, {after}"
        );
        let received: Vec<_> = notes.descriptors.drain(..).map(content).collect();
        let judged = self.libwayland.take_descriptors();
        let judged: Vec<_> = judged.into_iter().map(content).collect();
        assert_eq!(received, judged, "descriptors received, {after}");
        let ended = u32::try_from(notes.ended.len()).expect("a few");
        assert_eq!(
            ended,
            self.libwayland.clients_ended(),
            "clients ended, {after}"
        );

        for (global, judged) in &self.globals {
            assert_eq!(
                self.yuna.server.is_known(*global),
                self.libwayland.is_known(*judged),
                "{global:?}, {after}"
            );
        }

        let [ours, judged] = &mut pair.ahead;
        ours.extend(comparable(pair.of_yuna.events(), &pair.registries));
        judged.extend(comparable(pair.of_libwayland.events(), &pair.registries));
        while let (Some(event), Some(right)) = (ours.front(), judged.front()) {
            assert_eq!(event, right, "events, {after}");
            ours.pop_front();
            judged.pop_front();
        }
        for event in ours.iter().chain(&*judged) {
            assert_eq!(
                (event.object, event.opcode),
                (1, 1),
                "events of one alone, {after}"
            );
        }
        assert_eq!(
            pair.of_yuna.closed, pair.of_libwayland.closed,
            "closed, {after}"
        );
        let sent: Vec<_> = pair.of_yuna.descriptors.drain(..).map(content).collect();
        let judged: Vec<_> = pair
            .of_libwayland
            .descriptors
            .drain(..)
            .map(content)
            .collect();
        assert_eq!(sent, judged, "descriptors sent, {after}");
        for number in numbers() {
            let version = self.version(pair, number);
            assert_eq!(
                version,
                self.libwayland.version(pair.judged, number),
                "{number}, {after}"
            );
        }
    }

    pub fn version(&self, pair: &Pair, number: u32) -> Option<u32> {
        let object = self.yuna.server.object_at(pair.id, number)?;
        Some(self.yuna.server.object(object)?.1)
    }

    /// The objects of this kind that live, by number.
    pub fn living(&self, pair: &Pair, kind: &Interface) -> Vec<(u32, ObjectId)> {
        numbers()
            .filter_map(|number| {
                let object = self.yuna.server.object_at(pair.id, number)?;
                let (interface, _) = self.yuna.server.object(object)?;
                interface.is(kind).then_some((number, object))
            })
            .collect()
    }
}

impl Pair {
    /// Sends bytes, unless the last comparison found that both ended the client.
    pub fn send(&mut self, bytes: &[u8]) {
        if self.of_yuna.closed {
            return;
        }
        self.of_yuna.send(bytes);
        self.of_libwayland.send(bytes);
    }

    /// Sends bytes with descriptors, which `names` tell apart.
    pub fn send_with(&mut self, bytes: &[u8], names: &[String]) {
        if self.of_yuna.closed {
            return;
        }
        for client in [&mut self.of_yuna, &mut self.of_libwayland] {
            let files: Vec<_> = names.iter().map(|name| file(name)).collect();
            let files: Vec<BorrowedFd<'_>> = files.iter().map(AsFd::as_fd).collect();
            client.send_with(bytes, &files);
        }
    }

    /// The number that a right client gives its next object.
    pub fn next_number(&self) -> u32 {
        (1..)
            .find(|number| !self.used.contains(number))
            .expect("a number")
    }
}

/// The events without what may differ: the text of each error, and so its length; and the order in which two
/// registries of a client hear the same, which libwayland changes with the order of their making.
pub fn comparable(mut events: Vec<Event>, registries: &BTreeSet<u32>) -> Vec<Event> {
    for event in &mut events {
        if (event.object, event.opcode) == (1, 0) {
            event.body.truncate(8);
        }
    }
    let the_same = |one: &Event, next: &Event| {
        let of_registries = [one, next].map(|event| registries.contains(&event.object));
        of_registries == [true; 2] && (one.opcode, &one.body) == (next.opcode, &next.body)
    };
    for heard in events.chunk_by_mut(the_same) {
        heard.sort_by_key(|event| event.object);
    }
    events
}

/// How the bytes of a step are spoilt.
#[derive(Clone, Debug)]
pub enum Spoil {
    /// A byte takes another value.
    Byte(usize, u8),
    /// A word takes another value.
    Word(usize, u32),
    /// The end is missing.
    Cut(usize),
}

pub fn spoil() -> impl Strategy<Value = Spoil> {
    let near_a_bound = prop_oneof![
        Just(0),
        1..12u32,
        SERVERS_FIRST - 1..SERVERS_FIRST + 3,
        (0..20u32).prop_map(|back| u32::MAX - back),
        // Headers: a size, then a request.
        (0..64u32, 0..12u32).prop_map(|(size, opcode)| size << 16 | opcode),
        (4090..4104u32).prop_map(|size| size << 16),
        any::<u32>(),
    ];
    prop_oneof![
        (0..200usize, any::<u8>()).prop_map(|(at, byte)| Spoil::Byte(at, byte)),
        (0..12usize, near_a_bound).prop_map(|(at, word)| Spoil::Word(at, word)),
        (1..16usize).prop_map(Spoil::Cut),
    ]
}

pub fn spoilt(mut bytes: Vec<u8>, spoil: &Spoil) -> Vec<u8> {
    match spoil {
        Spoil::Byte(at, byte) => {
            let at = at % bytes.len();
            bytes[at] = *byte;
        }
        Spoil::Word(at, word) => {
            let at = at % (bytes.len() / 4) * 4;
            bytes[at..at + 4].copy_from_slice(&word.to_ne_bytes());
        }
        Spoil::Cut(count) => bytes.truncate(bytes.len().saturating_sub(*count)),
    }
    bytes
}

pub fn some_text() -> impl Strategy<Value = Vec<u8>> {
    // Any byte but the zero: libwayland checks no encoding.
    prop::collection::vec(1..=u8::MAX, 0..40)
}

/// A text of any bytes, as the wire carries it.
pub fn bytes_of_text(content: &[u8]) -> Vec<u8> {
    let mut bytes = words(&[u32::try_from(content.len()).expect("short") + 1]);
    bytes.extend(content);
    bytes.push(0);
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    bytes
}

/// Sends the same event by both.
pub fn tell(
    both: &mut Both,
    pair: &Pair,
    thing: (u32, ObjectId),
    opcode: u16,
    arguments: &[Sent<'_>],
) {
    let (number, object) = thing;
    // It is refused where libwayland does nothing either: for a client that ends.
    let _ = both.yuna.server.send(object, opcode, arguments);
    let values: Vec<_> = arguments
        .iter()
        .map(|argument| match argument {
            Argument::NewObject(object) | Argument::Object(Some(object)) => {
                Value::Object(object.number())
            }
            plain => Value::Plain(plain),
        })
        .collect();
    both.libwayland.send(pair.judged, number, opcode, &values);
}

/// 400 cases of each test, about ten seconds, or as many as `PROPTEST_CASES` asks. A case that fails is written in the
/// faults' list or in a test: no seed is kept, which the next change of a step would make another case.
pub fn sessions() -> ProptestConfig {
    let asked = std::env::var("PROPTEST_CASES").ok();
    ProptestConfig {
        cases: asked.and_then(|cases| cases.parse().ok()).unwrap_or(400),
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}
