//! libwayland judges Yuna's wire: both are sent the same bytes and told the same events, and each must
//! read, answer and end the same.
//!
//! Bytes are compared whole, but for an error's text, which is Yuna's own. A random session has one client at a time,
//! which reads all that it is told. In the wire's own tests alone: what one client does to another, a full socket, a
//! client that leaves, a global that some clients do not see, a number made a [`Fixed`]. A message with a descriptor is
//! never spoilt here.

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
#[path = "../../../crates/yuna-wayland/tests/wire/fault_list.rs"]
mod fault_list;

use std::collections::{BTreeSet, VecDeque};
use std::os::fd::{AsFd, BorrowedFd};

use proptest::prelude::*;
use yuna_wayland::wire::{
    Argument, ClientId, Ended, Fixed, GlobalId, Interface, ObjectId, Sent, WL_CALLBACK, WL_DISPLAY,
    WL_REGISTRY,
};
use yuna_wayland_reference::libwayland::{
    JudgedClient, JudgedGlobal, Libwayland, Value, signature, the_wires_own,
};

use client::{Event, RawClient, bind, content, file, get_registry, message, sync, text, words};
use compositor::*;

const SERVERS_FIRST: u32 = 0xff00_0000;

/// Yuna's wire and libwayland, side by side.
struct Both {
    yuna: Compositor,
    libwayland: Libwayland,
    globals: Vec<(GlobalId, JudgedGlobal)>,
    /// Whether a request made two objects of one number: the one message that Yuna refuses and libwayland lets pass.
    /// Nothing is compared any more.
    parted: bool,
}

/// A client of each.
struct Pair {
    of_yuna: RawClient,
    of_libwayland: RawClient,
    id: ClientId,
    judged: JudgedClient,
    /// The numbers that a right client believes used.
    used: BTreeSet<u32>,
    /// The numbers of its registries: a message that is spoilt may make one too.
    registries: BTreeSet<u32>,
    /// The numbers told free by one of the two, and not yet by the other: each sends them with the next event,
    /// which comes in another round where the rounds are not of one size.
    ahead: [VecDeque<Event>; 2],
}

impl Both {
    fn new() -> Self {
        let yuna = Compositor::new();
        let mut libwayland = Libwayland::new(&THING, UNREAD_LIMIT);
        let first = libwayland.offer(THING.version);
        Self {
            globals: vec![(yuna.global, first)],
            yuna,
            libwayland,
            parted: false,
        }
    }

    fn connect(&mut self) -> Pair {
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
    fn join(&mut self, version: u32) -> Pair {
        let mut pair = self.connect();
        let global = self.yuna.global.number();
        pair.send(&get_registry(REGISTRY));
        pair.send(&bind(REGISTRY, global, THING.name, version, THING_NUMBER));
        pair.used.extend([REGISTRY, THING_NUMBER]);
        self.compare(&mut pair, "joining");
        pair
    }

    /// A round of each, then everything that may be seen of both.
    fn compare(&mut self, pair: &mut Pair, after: &str) {
        if self.parted {
            return;
        }
        // Those that may have heard of a global since the last comparison lived at its end.
        let registries = self.living(pair, &WL_REGISTRY);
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
        for number in (1..64).chain(SERVERS_FIRST..SERVERS_FIRST + 16) {
            let version = self.version(pair, number);
            assert_eq!(
                version,
                self.libwayland.version(pair.judged, number),
                "{number}, {after}"
            );
        }
    }

    fn version(&self, pair: &Pair, number: u32) -> Option<u32> {
        let object = self.yuna.server.object_at(pair.id, number)?;
        Some(self.yuna.server.object(object)?.1)
    }

    /// The objects of this kind that live, by number.
    fn living(&self, pair: &Pair, kind: &Interface) -> Vec<(u32, ObjectId)> {
        (1..64)
            .chain(SERVERS_FIRST..SERVERS_FIRST + 16)
            .filter_map(|number| {
                let object = self.yuna.server.object_at(pair.id, number)?;
                let (interface, _) = self.yuna.server.object(object)?;
                interface.is(kind).then_some((number, object))
            })
            .collect()
    }
}

impl Pair {
    fn send(&mut self, bytes: &[u8]) {
        self.of_yuna.send(bytes);
        self.of_libwayland.send(bytes);
    }

    /// Sends bytes with descriptors, which `names` tell apart.
    fn send_with(&mut self, bytes: &[u8], names: &[String]) {
        for client in [&mut self.of_yuna, &mut self.of_libwayland] {
            let files: Vec<_> = names.iter().map(|name| file(name)).collect();
            let files: Vec<BorrowedFd<'_>> = files.iter().map(AsFd::as_fd).collect();
            client.send_with(bytes, &files);
        }
    }

    /// The number that a right client gives its next object.
    fn next_number(&self) -> u32 {
        (1..)
            .find(|number| !self.used.contains(number))
            .expect("a number")
    }
}

/// The events without what may differ: the text of each error, and so its length; and the order in which two
/// registries of a client hear the same, which libwayland changes with the order of their making.
fn comparable(mut events: Vec<Event>, registries: &BTreeSet<u32>) -> Vec<Event> {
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

#[test]
fn the_wires_own_interfaces_are_libwaylands() {
    let described = [&WL_DISPLAY, &WL_REGISTRY, &WL_CALLBACK].map(|interface: &Interface| {
        let messages = |messages: &[yuna_wayland::wire::Message]| {
            let described = messages.iter();
            described
                .map(|message| (message.name.to_owned(), signature(message)))
                .collect()
        };
        (
            interface.name.to_owned(),
            interface.version,
            messages(interface.requests),
            messages(interface.events),
        )
    });
    assert_eq!(described, the_wires_own());
}

#[test]
fn each_faulty_message_has_libwaylands_answer() {
    let global = Compositor::new().global.number();
    for (name, bytes, object, code) in fault_list::faults(global) {
        let mut both = Both::new();
        let mut other = both.join(1);
        let mut faulty = both.join(1);
        faulty.send(&bytes);
        both.libwayland.round();
        // The list says what the wire's own tests expect: libwayland must say the same.
        let events = faulty.of_libwayland.events();
        let errors: Vec<_> = events
            .iter()
            .filter(|event| (event.object, event.opcode) == (1, 0))
            .map(|event| (event.word(0), event.word(1)))
            .collect();
        assert_eq!(errors, [(object, code)], "{name}");
        assert!(faulty.of_libwayland.closed, "{name}");
        both.yuna.round();
        assert_eq!(
            comparable(faulty.of_yuna.events(), &faulty.registries),
            comparable(events, &faulty.registries),
            "{name}"
        );
        both.compare(&mut faulty, name);
        other.send(&sync(NEXT));
        both.compare(&mut other, name);
        assert!(!other.of_yuna.closed, "{name}");
    }
}

/// What may be done of a session, its choices resolved as it runs.
#[derive(Clone, Debug)]
enum Step {
    /// A request of one of the things that live.
    Say(usize, Said),
    Make(usize),
    MakeBeside(usize, usize),
    MakeTwo(usize),
    /// `say`, with a text as long as a message or nearly.
    SayMuch(usize, usize),
    Destroy(usize),
    Join(usize, Option<usize>),
    JoinAny(usize, Option<usize>),
    Give(usize, u32),
    GiveTwo(usize, u32),
    /// A descriptor with a message that takes none: a later one takes it.
    Astray(usize, u32),
    Late(usize),
    Sync,
    Registry,
    Bind(usize, u32),
    /// Descriptors that come before the message that takes them.
    Ahead(usize, usize),
    /// Events and what else a compositor does.
    Tell(usize, Said),
    TellText(usize, usize),
    Hand(usize, u32),
    TellJoined(usize, Option<usize>),
    Create(usize, u32),
    End(usize),
    Refuse(usize, u32),
    /// An error while a request is handled, with others behind it.
    RefuseWithin(usize, u32),
    Serial,
    Offer(u32),
    Withdraw(usize),
    Forget(usize),
}

/// The arguments of `say` and of `said`.
#[derive(Clone, Debug)]
struct Said {
    int: i32,
    uint: u32,
    fixed: i32,
    text: Vec<u8>,
    nullable: Option<Vec<u8>>,
    array: Vec<u8>,
}

/// How the bytes of a step are spoilt.
#[derive(Clone, Debug)]
enum Spoil {
    /// A byte takes another value.
    Byte(usize, u8),
    /// A word takes another value.
    Word(usize, u32),
    /// The end is missing.
    Cut(usize),
}

fn some_text() -> impl Strategy<Value = Vec<u8>> {
    // Any byte but the zero: libwayland checks no encoding.
    prop::collection::vec(1..=u8::MAX, 0..40)
}

fn said() -> impl Strategy<Value = Said> {
    let array = prop::collection::vec(any::<u8>(), 0..40);
    let nullable = prop::option::of(some_text());
    (
        any::<i32>(),
        any::<u32>(),
        any::<i32>(),
        some_text(),
        nullable,
        array,
    )
        .prop_map(|(int, uint, fixed, text, nullable, array)| Said {
            int,
            uint,
            fixed,
            text,
            nullable,
            array,
        })
}

fn step() -> impl Strategy<Value = Step> {
    let pick = || 0..8usize;
    let maybe = || prop::option::weighted(0.95, pick());
    prop_oneof![
        4 => (pick(), said()).prop_map(|(at, said)| Step::Say(at, said)),
        4 => pick().prop_map(Step::Make),
        1 => (pick(), pick()).prop_map(|(at, other)| Step::MakeBeside(at, other)),
        1 => pick().prop_map(Step::MakeTwo),
        1 => (pick(), 4040..4060usize).prop_map(|(at, length)| Step::SayMuch(at, length)),
        3 => pick().prop_map(Step::Destroy),
        2 => (pick(), maybe()).prop_map(|(at, other)| Step::Join(at, other)),
        2 => (pick(), maybe()).prop_map(|(at, other)| Step::JoinAny(at, other)),
        2 => (pick(), any::<u32>()).prop_map(|(at, number)| Step::Give(at, number)),
        1 => (pick(), any::<u32>()).prop_map(|(at, number)| Step::GiveTwo(at, number)),
        1 => (pick(), any::<u32>()).prop_map(|(at, number)| Step::Astray(at, number)),
        1 => pick().prop_map(Step::Late),
        2 => Just(Step::Sync),
        1 => Just(Step::Registry),
        2 => (pick(), 0..5u32).prop_map(|(at, version)| Step::Bind(at, version)),
        1 => (pick(), 1..32usize).prop_map(|(at, count)| Step::Ahead(at, count)),
        4 => (pick(), said()).prop_map(|(at, said)| Step::Tell(at, said)),
        1 => (pick(), 0..4083usize).prop_map(|(at, length)| Step::TellText(at, length)),
        2 => (pick(), 1..60u32).prop_map(|(at, count)| Step::Hand(at, count)),
        2 => (pick(), prop::option::of(pick())).prop_map(|(at, other)| Step::TellJoined(at, other)),
        2 => (pick(), 1..4u32).prop_map(|(at, version)| Step::Create(at, version)),
        2 => pick().prop_map(Step::End),
        1 => (pick(), any::<u32>()).prop_map(|(at, code)| Step::Refuse(at, code)),
        1 => (pick(), any::<u32>()).prop_map(|(at, code)| Step::RefuseWithin(at, code)),
        1 => Just(Step::Serial),
        1 => (1..4u32).prop_map(Step::Offer),
        1 => pick().prop_map(Step::Withdraw),
        1 => pick().prop_map(Step::Forget),
    ]
}

fn spoil() -> impl Strategy<Value = Spoil> {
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

/// A text of any bytes, as the wire carries it.
fn bytes_of_text(content: &[u8]) -> Vec<u8> {
    let mut bytes = words(&[u32::try_from(content.len()).expect("short") + 1]);
    bytes.extend(content);
    bytes.push(0);
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    bytes
}

impl Said {
    fn body(&self) -> Vec<u8> {
        let mut body = words(&[
            self.int.cast_unsigned(),
            self.uint,
            self.fixed.cast_unsigned(),
        ]);
        body.extend(bytes_of_text(&self.text));
        match &self.nullable {
            Some(content) => body.extend(bytes_of_text(content)),
            None => body.extend(words(&[0])),
        }
        body.extend(words(&[u32::try_from(self.array.len()).expect("short")]));
        body.extend(&self.array);
        body.resize(body.len().next_multiple_of(4), 0);
        body
    }

    fn arguments(&self) -> [Sent<'_>; 6] {
        [
            Argument::Int(self.int),
            Argument::Uint(self.uint),
            Argument::Fixed(Fixed::from_bits(self.fixed)),
            Argument::Text(Some(&self.text)),
            Argument::Text(self.nullable.as_deref()),
            Argument::Array(&self.array),
        ]
    }
}

/// Sends the same event by both.
fn tell(both: &mut Both, pair: &Pair, thing: (u32, ObjectId), opcode: u16, arguments: &[Sent<'_>]) {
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

/// What the client sends for a step, or nothing for one that is the compositor's, done here.
fn play(both: &mut Both, pair: &mut Pair, step: &Step) -> Vec<u8> {
    let things = both.living(pair, &THING);
    if things.is_empty() {
        return Vec::new();
    }
    let thing = |at: usize| things[at % things.len()];
    let number = |at: usize| thing(at).0;
    let next = pair.next_number();
    match step {
        Step::Say(at, said) => message(number(*at), SAY, &said.body()),
        Step::Make(at) => {
            pair.used.insert(next);
            message(number(*at), MAKE, &words(&[next]))
        }
        Step::MakeBeside(at, other) => {
            pair.used.insert(next);
            message(number(*at), MAKE_BESIDE, &words(&[next, number(*other)]))
        }
        Step::MakeTwo(at) => {
            pair.used.insert(next);
            let second = pair.next_number();
            pair.used.insert(second);
            message(number(*at), MAKE_TWO, &words(&[next, second]))
        }
        Step::SayMuch(at, length) => {
            let said = Said {
                int: 0,
                uint: 0,
                fixed: 0,
                text: vec![b'x'; *length],
                nullable: None,
                array: Vec::new(),
            };
            message(number(*at), SAY, &said.body())
        }
        Step::Destroy(at) => {
            pair.used.remove(&number(*at));
            message(number(*at), DESTROY, &[])
        }
        Step::Join(at, other) => {
            let other = other.map_or(0, number);
            message(number(*at), JOIN, &words(&[other]))
        }
        Step::JoinAny(at, other) => {
            let other = other.map_or(0, number);
            message(number(*at), JOIN_ANY, &words(&[other]))
        }
        Step::Give(at, given) => {
            let bytes = message(number(*at), GIVE, &words(&[*given]));
            pair.send_with(&bytes, &[given.to_string()]);
            Vec::new()
        }
        Step::GiveTwo(at, given) => {
            let names = [given, &given.wrapping_add(1)].map(u32::to_string);
            pair.send_with(&message(number(*at), GIVE_TWO, &[]), &names);
            Vec::new()
        }
        Step::Astray(at, given) => {
            pair.send_with(&message(number(*at), WORK, &[]), &[given.to_string()]);
            Vec::new()
        }
        Step::Late(at) => message(number(*at), LATE, &[]),
        Step::Sync => sync(next),
        Step::Registry => {
            pair.used.insert(next);
            get_registry(next)
        }
        Step::Bind(at, version) => {
            let global = both.globals[at % both.globals.len()].0.number();
            pair.used.insert(next);
            bind(REGISTRY, global, THING.name, *version, next)
        }
        Step::Ahead(at, count) => {
            let give = |given: usize| {
                let given = u32::try_from(given).expect("a few");
                message(number(*at), GIVE, &words(&[given]))
            };
            let bytes: Vec<u8> = (0..*count).flat_map(give).collect();
            let names: Vec<_> = (0..*count).map(|given| given.to_string()).collect();
            pair.send_with(&bytes[..1], &names);
            bytes[1..].to_vec()
        }
        Step::Tell(at, said) => {
            tell(both, pair, thing(*at), SAID, &said.arguments());
            Vec::new()
        }
        Step::TellText(at, length) => {
            let text = vec![b'x'; *length];
            tell(both, pair, thing(*at), TEXT, &[Argument::Text(Some(&text))]);
            Vec::new()
        }
        Step::Hand(at, count) => {
            for given in 0..*count {
                // A file each: a pipe is read once.
                let [ours, judged] = [(); 2].map(|()| file(&given.to_string()));
                let (number, object) = thing(*at);
                let given = [Argument::Descriptor(ours.as_fd())];
                let _ = both.yuna.server.send(object, GIVEN, &given);
                let given = Argument::Descriptor(judged.as_fd());
                let given = [Value::Plain(&given)];
                both.libwayland.send(pair.judged, number, GIVEN, &given);
            }
            Vec::new()
        }
        Step::TellJoined(at, other) => {
            let other = other.map(|other| thing(other).1);
            tell(both, pair, thing(*at), JOINED, &[Argument::Object(other)]);
            Vec::new()
        }
        Step::Create(at, version) => {
            let made = both.yuna.server.create(pair.id, &THING, *version);
            let judged = both.libwayland.create(pair.judged, *version);
            assert_eq!(made.map(ObjectId::number), judged);
            if let Some(made) = made {
                tell(both, pair, thing(*at), MADE, &[Argument::NewObject(made)]);
            }
            Vec::new()
        }
        Step::End(at) => {
            let (number, object) = thing(*at);
            let ended = both.yuna.server.destroy(object);
            assert_eq!(ended, both.libwayland.destroy(pair.judged, number));
            pair.used.remove(&number);
            Vec::new()
        }
        Step::Refuse(at, code) => {
            both.compare(pair, "before an error");
            let (number, object) = thing(*at);
            if both.yuna.server.object(object).is_none() {
                return Vec::new();
            }
            both.yuna.server.error(object, *code, "refused");
            both.libwayland.error(pair.judged, number, *code, "refused");
            // The one difference that is meant: libwayland ends a client at its next request, and has that request
            // handled. Yuna's wire ends it at once.
            pair.send(&message(number, WORK, &[]));
            both.yuna.round();
            both.libwayland.round();
            assert!(both.yuna.notes.requests.is_empty());
            // That request may have made an object, or taken a descriptor: the client's end is compared, not these.
            both.libwayland.take_requests();
            both.libwayland.take_destroyed();
            both.libwayland.take_descriptors();
            both.yuna.notes.destroyed.clear();
            Vec::new()
        }
        Step::RefuseWithin(at, code) => {
            both.compare(pair, "before an error in a request");
            let (number, object) = thing(*at);
            if both.yuna.server.object(object).is_none() {
                return Vec::new();
            }
            both.yuna.notes.refuse_next = Some((None, *code, "refused".to_owned()));
            both.libwayland.refuse_next(*code);
            // In one write, so that both have what follows the refused one when they refuse it.
            pair.send(&message(number, WORK, &[]).repeat(3));
            both.compare(pair, "an error in a request");
            // A message cut before this one may have made another fault of it.
            both.yuna.notes.refuse_next = None;
            both.libwayland.forget_refusal();
            Vec::new()
        }
        Step::Serial => {
            assert_eq!(
                both.yuna.server.next_serial(),
                both.libwayland.next_serial()
            );
            Vec::new()
        }
        Step::Offer(version) => {
            let global = both.yuna.server.offer(&THING, *version, |_| true);
            both.globals.push((global, both.libwayland.offer(*version)));
            Vec::new()
        }
        Step::Withdraw(_) | Step::Forget(_) if both.globals.len() == 1 => Vec::new(),
        Step::Withdraw(at) => {
            // Withdrawn once: it is forgotten in the same step's end or in a later one.
            let at = 1 + at % (both.globals.len() - 1);
            let (global, judged) = both.globals.remove(at);
            both.yuna.server.withdraw(global);
            both.libwayland.withdraw(judged);
            let bytes = bind(REGISTRY, global.number(), THING.name, 1, next);
            pair.used.insert(next);
            pair.send(&bytes);
            both.compare(pair, "a global withdrawn and bound");
            both.yuna.server.forget(global);
            both.libwayland.forget(judged);
            Vec::new()
        }
        Step::Forget(at) => {
            let at = 1 + at % (both.globals.len() - 1);
            let (global, judged) = both.globals.remove(at);
            both.yuna.server.forget(global);
            both.libwayland.forget(judged);
            bind(REGISTRY, global.number(), THING.name, 1, next)
        }
    }
}

fn spoilt(mut bytes: Vec<u8>, spoil: &Spoil) -> Vec<u8> {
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

/// Plays steps on one client after another, each new one as the last ends.
fn play_all(steps: &[(Step, Option<Spoil>, bool)]) {
    let mut both = Both::new();
    let mut pair = both.join(2);
    for (step, spoil, with_the_next) in steps {
        let mut bytes = play(&mut both, &mut pair, step);
        if let (Some(spoil), false) = (spoil, bytes.is_empty()) {
            bytes = spoilt(bytes, spoil);
        }
        pair.send(&bytes);
        if *with_the_next && bytes.len() < 200 {
            continue;
        }
        both.compare(&mut pair, &format!("{step:?}"));
        if both.parted {
            return;
        }
        if pair.of_yuna.closed {
            pair = both.join(3);
        }
    }
    both.compare(&mut pair, "the end");
    if !pair.of_yuna.closed && steps.iter().all(|(_, spoil, _)| spoil.is_none()) {
        // Its answer brings every number that is free: none may be missing then. After a message cut, it would be taken
        // for the end of that one.
        pair.send(&sync(pair.next_number()));
        both.compare(&mut pair, "the end's answer");
        if !pair.of_yuna.closed {
            assert_eq!(pair.ahead, [VecDeque::new(), VecDeque::new()]);
        }
    }
}

/// 400 cases of each test, about ten seconds, or as many as `PROPTEST_CASES` asks. A case that fails is written in the
/// faults' list or in a test: no seed is kept, which the next change of a step would make another case.
fn sessions() -> ProptestConfig {
    let asked = std::env::var("PROPTEST_CASES").ok();
    ProptestConfig {
        cases: asked.and_then(|cases| cases.parse().ok()).unwrap_or(400),
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

proptest! {
    #![proptest_config(sessions())]

    /// Right messages, in any order, 60 to a session.
    #[test]
    fn a_session_is_the_same(steps in prop::collection::vec((step(), Just(None), any::<bool>()), 60)) {
        play_all(&steps);
    }

    /// The same, one message in five spoilt.
    #[test]
    fn a_session_with_faults_is_the_same(
        steps in prop::collection::vec((step(), prop::option::weighted(0.2, spoil()), any::<bool>()), 60)
    ) {
        play_all(&steps);
    }

    /// Words of any kind.
    #[test]
    fn random_words_are_the_same(random in prop::collection::vec(prop_oneof![0..12u32, any::<u32>()], 1..200)) {
        let mut both = Both::new();
        let mut pair = both.join(1);
        pair.send(&words(&random));
        both.compare(&mut pair, "random words");
    }
}

#[test]
fn texts_of_the_tests_own_are_the_wires() {
    assert_eq!(bytes_of_text(b"abc"), text("abc"));
}
