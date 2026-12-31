//! libwayland judges Yuna's wire: both are sent the same bytes and told the same events, and each must
//! read, answer and end the same.
//!
//! Bytes are compared whole, but for an error's text, which is Yuna's own. A random session has one client at a time,
//! which reads all that it is told. In the wire's own tests alone: what one client does to another, a full socket, a
//! client that leaves, a global that some clients do not see, a number made a [`Fixed`]. Descriptors that
//! wait for a spoilt message are compared as they come: Yuna alone reads no further than each
//! (`a_descriptor_that_comes_after_its_message_is_too_late`).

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

#[allow(dead_code, reason = "shared with the tests of the protocols' messages")]
mod both;
#[path = "../../../crates/yuna-wayland/tests/wire/typed.rs"]
#[allow(dead_code, reason = "shared with the tests of the protocols' messages")]
mod typed;

use std::collections::VecDeque;
use std::os::fd::AsFd;

use proptest::prelude::*;
use yuna_wayland::wire::{Argument, Ended, Fixed, ObjectId, Sent};
use yuna_wayland_reference::libwayland::Value;

use both::*;
use client::{bind, content, file, get_registry, message, sync, text, words};
use compositor::*;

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

impl Step {
    /// Whether the client sends descriptors with it.
    fn brings_descriptors(&self) -> bool {
        matches!(
            self,
            Step::Give(..) | Step::GiveTwo(..) | Step::Astray(..) | Step::Ahead(..)
        )
    }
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
            let judged = both.libwayland.create(pair.judged, &THING, *version);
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
            // A difference that is meant: libwayland ends a client at its next request, and has that request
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
            both.offer(&THING, *version);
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

/// Plays steps on one client after another, each new one as the last ends.
fn play_all(steps: &[(Step, Option<Spoil>, bool)]) {
    let mut both = Both::new();
    let mut pair = both.join(2);
    // Whether a message of this client's was spoilt: those after it may be read as others.
    let mut is_spoilt = false;
    // Whether descriptors were sent since the last comparison.
    let mut descriptors_wait = false;
    for (step, spoil, with_the_next) in steps {
        // One of these others may take more descriptors than those that came with it, the next ones too: libwayland
        // alone may have read these already (`a_descriptor_that_comes_after_its_message_is_too_late`).
        if is_spoilt && descriptors_wait && step.brings_descriptors() {
            both.compare(&mut pair, &format!("before {step:?}"));
            descriptors_wait = false;
            if both.parted {
                return;
            }
            if pair.of_yuna.closed {
                pair = both.join(3);
                is_spoilt = false;
            }
        }
        descriptors_wait |= step.brings_descriptors();
        let mut bytes = play(&mut both, &mut pair, step);
        if let (Some(spoil), false) = (spoil, bytes.is_empty()) {
            bytes = spoilt(bytes, spoil);
            is_spoilt = true;
        }
        pair.send(&bytes);
        if *with_the_next && bytes.len() < 200 {
            continue;
        }
        both.compare(&mut pair, &format!("{step:?}"));
        descriptors_wait = false;
        if both.parted {
            return;
        }
        if pair.of_yuna.closed {
            pair = both.join(3);
            is_spoilt = false;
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

/// A message whose last descriptor comes with the next one. Yuna reads a socket once a round, and a read stops at the
/// first send that brings descriptors, so it finds the message whole without its last; libwayland reads on, and has both
/// if both were sent. No client of libwayland's sends one so: its descriptors go ahead of its bytes.
#[test]
fn a_descriptor_that_comes_after_its_message_is_too_late() {
    let mut both = Both::new();
    let mut pair = both.join(2);
    let give_two = message(THING_NUMBER, GIVE_TWO, &[]);
    pair.send_with(&give_two, &["first".to_owned()]);
    let work = message(THING_NUMBER, WORK, &[]);
    pair.send_with(&work, &["second".to_owned()]);
    for _ in 0..3 {
        both.yuna.round();
        both.libwayland.round();
    }
    let judged = both.libwayland.take_requests();
    let judged: Vec<_> = judged.iter().map(|(_, name, _)| name.as_str()).collect();
    assert_eq!(judged, ["give_two", "work"]);
    let taken = both.libwayland.take_descriptors().into_iter().map(content);
    assert_eq!(taken.collect::<Vec<_>>(), ["first", "second"]);
    let notes = &both.yuna.notes;
    assert!(notes.requests.is_empty(), "{:?}", notes.requests);
    let ended = notes.ended.last();
    assert!(
        matches!(ended, Some((id, Ended::Error(_))) if *id == pair.id),
        "{ended:?}"
    );
    // `wl_display.error`: a message that lacks something is an invalid method, told on the display.
    let events = pair.of_yuna.events();
    let error = events.last().expect("an error");
    assert_eq!((error.object, error.opcode), (1, 0));
    assert_eq!((error.word(0), error.word(1)), (1, 1));
}

#[test]
fn texts_of_the_tests_own_are_the_wires() {
    assert_eq!(bytes_of_text(b"abc"), text("abc"));
}
