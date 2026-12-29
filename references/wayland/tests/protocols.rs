//! libwayland judges the protocols that Yuna has the code of: what each says as data, as `wayland-scanner` writes it in
//! C, and each of their messages, read and written as its type by Yuna, and by libwayland.
//!
//! What the two are given and compare is in `both`.

#[allow(dead_code, reason = "shared with the tests of the wire")]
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
mod typed;

use std::collections::BTreeSet;
use std::os::fd::{AsFd, OwnedFd};

use proptest::prelude::*;
use yuna_wayland::protocol::{wayland, xdg_shell};
use yuna_wayland::wire::{Argument, Fixed, Interface, Kind, Message, ObjectId, Sent};
use yuna_wayland_reference::libwayland::{self, Value, signature};

use both::*;
use client::{bind, file, get_registry, message, sync, words};

fn interfaces() -> impl Iterator<Item = &'static Interface> {
    wayland::INTERFACES.iter().chain(&xdg_shell::INTERFACES)
}

#[test]
fn the_interfaces_are_those_that_wayland_scanner_describes() {
    let messages = |messages: &[Message]| -> Vec<libwayland::Described> {
        let described = messages.iter().map(|message| {
            let named = message.arguments.iter().map(|kind| match kind {
                Kind::Object { interface, .. } | Kind::NewObject { interface } => {
                    interface.map(|interface| interface.name.to_owned())
                }
                _ => None,
            });
            (message.name.to_owned(), signature(message), named.collect())
        });
        described.collect()
    };
    let mut ours: Vec<_> = interfaces()
        .map(|interface| {
            (
                interface.name.to_owned(),
                interface.version,
                messages(interface.requests),
                messages(interface.events),
            )
        })
        .collect();
    let mut judged = libwayland::descriptions();
    ours.sort();
    judged.sort();
    assert_eq!(ours.len(), 28);
    assert_eq!(ours, judged);
}

/// The table of an interface does not say which messages end their object. For a request, C's code of the client does.
/// For an event, only the description does: the two protocols have one.
#[test]
fn the_messages_that_end_their_object_are_those_of_wayland_scanner() {
    let ended = |messages: fn(&Interface) -> &'static [Message]| -> BTreeSet<String> {
        interfaces()
            .flat_map(|interface| messages(interface).iter().map(move |it| (interface, it)))
            .filter(|(_, message)| message.destructor)
            .map(|(interface, message)| {
                format!("{}_{}", interface.name, message.name).to_uppercase()
            })
            .collect()
    };
    let judged = include_str!(concat!(env!("OUT_DIR"), "/destructors"));
    let judged: BTreeSet<_> = judged.lines().map(str::to_owned).collect();
    assert_eq!(judged.len(), 23);
    assert_eq!(ended(|it| it.requests), judged);
    assert_eq!(
        ended(|it| it.events),
        ["WL_CALLBACK_DONE".to_owned()].into()
    );
}

#[test]
fn the_enumerations_are_those_that_wayland_scanner_describes() {
    let judged = libwayland::enumerations();
    let names: BTreeSet<_> = judged.iter().map(|(name, _)| name.clone()).collect();
    let ours: BTreeSet<_> = typed::ENUMERATIONS
        .iter()
        .map(|(interface, name, _)| format!("{interface}_{name}"))
        .collect();
    assert_eq!(ours, names);

    // The small numbers, each bit, those near the end, and every code of four letters, `wl_shm`'s formats.
    let letters = || (b'0'..=b'9').chain(b'A'..=b'Z').chain(*b" ");
    let mut numbers: Vec<u32> = (0..=1 << 12).chain(u32::MAX - 16..=u32::MAX).collect();
    numbers.extend((0..32).map(|bit| 1 << bit));
    let codes = letters().flat_map(|first| {
        letters().flat_map(move |second| {
            letters().flat_map(move |third| {
                letters().map(move |fourth| u32::from_le_bytes([first, second, third, fourth]))
            })
        })
    });
    for (interface, name, read) in typed::ENUMERATIONS {
        let full_name = format!("{interface}_{name}");
        let (_, is_valid) = judged
            .iter()
            .find(|(judged, _)| *judged == full_name)
            .expect("compared above");
        let latest = interfaces()
            .find(|known| known.name == *interface)
            .expect("its interface")
            .version;
        let mut meanings = 0;
        let mut compare = |raw: u32| {
            for version in 1..=latest + 1 {
                let ours = read(raw, version);
                let right = if is_valid(raw, version) {
                    Ok(raw)
                } else {
                    Err(raw)
                };
                assert_eq!(ours, right, "{full_name}, {raw:#x} in version {version}");
                meanings += u32::from(ours.is_ok());
            }
        };
        numbers.iter().copied().for_each(&mut compare);
        if full_name == "wl_shm_format" {
            codes.clone().for_each(&mut compare);
        }
        assert!(meanings > 0, "{full_name}: no number was one of it");
    }
}

/// What an argument is made from, whatever its kind.
#[derive(Clone, Debug)]
struct Seed {
    number: u32,
    bytes: Vec<u8>,
    /// Whether what may be absent is, and what is typed is of another interface.
    odd: bool,
}

fn seed() -> impl Strategy<Value = Seed> {
    let number = prop_oneof![0..8u32, Just(u32::MAX), Just(1 << 31), any::<u32>()];
    let bytes = prop::collection::vec(any::<u8>(), 0..40);
    (number, bytes, prop::bool::weighted(0.05)).prop_map(|(number, bytes, odd)| Seed {
        number,
        bytes,
        odd,
    })
}

/// As many as a message has arguments, at most.
fn seeds() -> impl Strategy<Value = Vec<Seed>> {
    prop::collection::vec(seed(), 8)
}

/// Both, with a global of each interface that a compositor makes objects of.
fn start() -> Both {
    let mut both = Both::new();
    for interface in interfaces().filter(|it| !is_the_displays(it)) {
        both.offer(interface, interface.version);
    }
    both
}

/// Whether an interface's objects come from the display alone.
fn is_the_displays(interface: &Interface) -> bool {
    ["wl_display", "wl_registry"].contains(&interface.name)
}

/// A session, and what it knows.
struct Session {
    both: Both,
    pair: Pair,
    /// The globals that were withdrawn, by their place in [`Both::globals`].
    withdrawn: BTreeSet<usize>,
    offered: Vec<&'static Interface>,
}

/// A request to send, and the names of its descriptors.
type Asked = (Vec<u8>, Vec<String>);

impl Session {
    fn new() -> Self {
        let mut both = start();
        let pair = both.connect();
        // The first is the tests' own, which `Both` offers.
        let offered = std::iter::once(&compositor::THING)
            .chain(interfaces().filter(|it| !is_the_displays(it)))
            .collect();
        let mut session = Self {
            both,
            pair,
            withdrawn: BTreeSet::new(),
            offered,
        };
        session.registry();
        session
    }

    /// Asks for a registry.
    fn registry(&mut self) {
        let number = self.pair.next_number();
        self.pair.used.insert(number);
        self.pair.send(&get_registry(number));
        self.compare("a registry");
    }

    fn compare(&mut self, after: &str) {
        self.both.compare(&mut self.pair, after);
        let living = (1..128).filter(|number| self.both.version(&self.pair, *number).is_some());
        self.pair.used = living.collect();
    }

    /// The objects that live and that a compositor's handler knows, by number.
    fn objects(&self) -> Vec<(u32, ObjectId, &'static Interface)> {
        interfaces()
            .filter(|interface| !is_the_displays(interface))
            .flat_map(|interface| {
                let living = self.both.living(&self.pair, interface);
                living
                    .into_iter()
                    .map(move |(number, object)| (number, object, interface))
            })
            .collect()
    }

    /// Binds a global of this interface. Its number, if there is one and a registry to ask.
    fn bind(&mut self, interface: &'static Interface, version: u32) -> Option<u32> {
        let registries = self
            .both
            .living(&self.pair, wayland::wl_registry::INTERFACE);
        let (registry, _) = *registries.first()?;
        let at = (0..self.offered.len())
            .find(|at| self.offered[*at].is(interface) && !self.withdrawn.contains(at))?;
        let number = self.pair.next_number();
        self.pair.used.insert(number);
        let global = self.both.globals[at].0.number();
        self.pair
            .send(&bind(registry, global, interface.name, version, number));
        self.compare("a global bound");
        self.both.version(&self.pair, number)?;
        Some(number)
    }

    /// An object of this interface, bound if none lives.
    fn an_object(&mut self, interface: &'static Interface, pick: u32) -> Option<(u32, ObjectId)> {
        let mut living = self.both.living(&self.pair, interface);
        if living.is_empty() && !is_the_displays(interface) {
            self.bind(interface, interface.version)?;
            living = self.both.living(&self.pair, interface);
        }
        let count = u32::try_from(living.len()).expect("a few");
        Some(living[pick.checked_rem(count)? as usize])
    }

    /// The bytes of a request, right but for an odd object, or nothing if an object that it takes cannot be had.
    fn asked(
        &mut self,
        object: u32,
        interface: &'static Interface,
        opcode: usize,
        seeds: &[Seed],
    ) -> Option<Asked> {
        let kinds = interface.requests[opcode].arguments;
        let (mut body, mut names) = (Vec::new(), Vec::new());
        // Bound first: a number is taken in the order that the server hears.
        let mut objects = Vec::new();
        for (kind, seed) in kinds.iter().zip(seeds) {
            if let Kind::Object {
                interface: Some(interface),
                nullable,
            } = kind
            {
                objects.push(match (seed.odd, nullable) {
                    (true, true) => 0,
                    (true, false) => object,
                    (false, _) => self.an_object(interface, seed.number)?.0,
                });
            }
        }
        let mut objects = objects.into_iter();
        for (kind, seed) in kinds.iter().zip(seeds) {
            match kind {
                // A number of a global, which `wl_fixes` alone asks for.
                Kind::Uint if interface.name == "wl_fixes" => {
                    // One that is gone, most often: the others are a fault to name.
                    let gone = self.withdrawn.iter().rev();
                    let gone = gone.copied().nth(seed.number as usize % 4);
                    let at = gone.unwrap_or(seed.number as usize % self.both.globals.len());
                    body.extend(words(&[self.both.globals[at].0.number()]));
                }
                Kind::Int | Kind::Uint | Kind::Fixed => body.extend(words(&[seed.number])),
                Kind::Text { nullable: true } if seed.odd => body.extend(words(&[0])),
                Kind::Text { .. } => body.extend(bytes_of_text(&without_zeros(&seed.bytes))),
                Kind::Object { .. } => body.extend(words(&[objects.next().expect("as many")])),
                Kind::NewObject { .. } => {
                    let number = self.pair.next_number();
                    self.pair.used.insert(number);
                    body.extend(words(&[number]));
                }
                Kind::Array => {
                    body.extend(words(&[u32::try_from(seed.bytes.len()).expect("short")]));
                    body.extend(&seed.bytes);
                    body.resize(body.len().next_multiple_of(4), 0);
                }
                Kind::Descriptor => names.push(seed.number.to_string()),
            }
        }
        let opcode = u16::try_from(opcode).expect("a few");
        Some((message(object, opcode, &body), names))
    }

    /// Tells an event by both, as its type by Yuna. Whether the objects that it names could be had.
    fn tell(
        &mut self,
        object: (u32, ObjectId),
        interface: &'static Interface,
        opcode: usize,
        seeds: &[Seed],
    ) -> Option<()> {
        let kinds = interface.events[opcode].arguments;
        let (_, version) = self.both.yuna.server.object(object.1)?;
        let texts: Vec<_> = seeds.iter().map(|it| without_zeros(&it.bytes)).collect();
        // A file each: a pipe is read once.
        let files: Vec<[OwnedFd; 2]> = seeds
            .iter()
            .map(|seed| [(); 2].map(|()| file(&seed.number.to_string())))
            .collect();
        let (mut ours, mut judged): (Vec<Sent<'_>>, Vec<Sent<'_>>) = (Vec::new(), Vec::new());
        for (at, (kind, seed)) in kinds.iter().zip(seeds).enumerate() {
            let of = |file: usize| match kind {
                Kind::Int => Argument::Int(seed.number.cast_signed()),
                Kind::Uint => Argument::Uint(seed.number),
                Kind::Fixed => Argument::Fixed(Fixed::from_bits(seed.number.cast_signed())),
                Kind::Text { nullable } => {
                    Argument::Text((!(*nullable && seed.odd)).then_some(&*texts[at]))
                }
                Kind::Array => Argument::Array(&seed.bytes),
                Kind::Descriptor => Argument::Descriptor(files[at][file].as_fd()),
                Kind::Object { .. } | Kind::NewObject { .. } => Argument::Object(None),
            };
            let pair = match kind {
                Kind::Object { nullable: true, .. } if seed.odd => [of(0), of(1)],
                Kind::Object {
                    interface: Some(interface),
                    ..
                } => {
                    let (_, named) = self.an_object(interface, seed.number)?;
                    [(); 2].map(|()| Argument::Object(Some(named)))
                }
                Kind::NewObject {
                    interface: Some(interface),
                } => {
                    let made = self
                        .both
                        .yuna
                        .server
                        .create(self.pair.id, interface, version);
                    let of_libwayland =
                        self.both
                            .libwayland
                            .create(self.pair.judged, interface, version);
                    assert_eq!(made.map(ObjectId::number), of_libwayland);
                    let made = made?;
                    [(); 2].map(|()| Argument::NewObject(made))
                }
                _ => [of(0), of(1)],
            };
            let [our, right] = pair;
            ours.push(our);
            judged.push(right);
        }
        let opcode = u16::try_from(opcode).expect("a few");
        let server = &mut self.both.yuna.server;
        // A request sent before may have ended it as another object was bound, and its number be that one's.
        server.object(object.1)?;
        // So may one that the event names, as the next was bound.
        let is_gone = |named: &Sent<'_>| match named {
            Argument::Object(Some(named)) => server.object(*named).is_none(),
            _ => false,
        };
        if ours.iter().any(is_gone) {
            return None;
        }
        // It is refused where libwayland does nothing either: for a client that ends.
        let _ = typed::tell(server, object.1, (interface.name, opcode), &ours);
        let values: Vec<_> = judged
            .iter()
            .map(|argument| match argument {
                Argument::NewObject(object) | Argument::Object(Some(object)) => {
                    Value::Object(object.number())
                }
                plain => Value::Plain(plain),
            })
            .collect();
        self.both
            .libwayland
            .send(self.pair.judged, object.0, opcode, &values);
        Some(())
    }
}

fn without_zeros(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().copied().filter(|byte| *byte != 0).collect()
}

/// What may be done of a session, its choices resolved as it runs.
#[derive(Clone, Debug)]
enum Step {
    /// A global bound, in a version.
    Bind(usize, u32),
    /// A request of an object that lives.
    Ask(usize, usize, Vec<Seed>),
    /// An event of one.
    Tell(usize, usize, Vec<Seed>),
    /// The compositor ends an object.
    End(usize),
    Sync,
    Registry,
    Offer(usize),
    Withdraw(usize),
    Forget(usize),
}

fn step() -> impl Strategy<Value = Step> {
    let pick = || 0..1000usize;
    prop_oneof![
        5 => (pick(), 0..12u32).prop_map(|(at, version)| Step::Bind(at, version)),
        15 => (pick(), pick(), seeds()).prop_map(|(at, of, seeds)| Step::Ask(at, of, seeds)),
        10 => (pick(), pick(), seeds()).prop_map(|(at, of, seeds)| Step::Tell(at, of, seeds)),
        1 => pick().prop_map(Step::End),
        1 => Just(Step::Sync),
        1 => Just(Step::Registry),
        2 => pick().prop_map(Step::Offer),
        3 => pick().prop_map(Step::Withdraw),
        1 => pick().prop_map(Step::Forget),
    ]
}

/// What the client sends for a step, or nothing for one that is the compositor's, done here.
fn play(session: &mut Session, step: &Step) -> Option<Asked> {
    let plain = |bytes| Some((bytes, Vec::new()));
    let objects = session.objects();
    let object = |at: usize| Some(objects[at.checked_rem(objects.len())?]);
    // The messages that an object has in its version, and one in ten that comes later.
    let one_of = |messages: &[Message], version: u32, of: usize| {
        let known = |message: &Message| message.since <= version || of.is_multiple_of(10);
        let known: Vec<_> = (0..messages.len())
            .filter(|at| known(&messages[*at]))
            .collect();
        Some(known[of.checked_rem(known.len())?])
    };
    match step {
        Step::Bind(at, version) => {
            let interface = session.offered[at % session.offered.len()];
            // Rarely one that the global does not have.
            let version = match version {
                11 => interface.version + 1,
                version => (*version).clamp(1, interface.version),
            };
            session.bind(interface, version);
            None
        }
        Step::Ask(at, of, seeds) => {
            let (number, _, interface) = object(*at)?;
            let version = session.both.version(&session.pair, number)?;
            let opcode = one_of(interface.requests, version, *of)?;
            session.asked(number, interface, opcode, seeds)
        }
        Step::Tell(at, of, seeds) => {
            let (number, object, interface) = object(*at)?;
            let version = session.both.version(&session.pair, number)?;
            let opcode = one_of(interface.events, version, *of)?;
            // One of a later version is a fault of the compositor, which C does not see.
            if interface.events[opcode].since <= version {
                session.tell((number, object), interface, opcode, seeds);
            }
            None
        }
        Step::End(at) => {
            let (number, object, _) = object(*at)?;
            let ended = session.both.yuna.server.destroy(object);
            let judged = session.pair.judged;
            assert_eq!(ended, session.both.libwayland.destroy(judged, number));
            None
        }
        Step::Sync => {
            let number = session.pair.next_number();
            session.pair.used.insert(number);
            plain(sync(number))
        }
        Step::Registry => {
            let number = session.pair.next_number();
            session.pair.used.insert(number);
            plain(get_registry(number))
        }
        Step::Offer(at) => {
            let interface = session.offered[at % session.offered.len()];
            session.both.offer(interface, interface.version);
            session.offered.push(interface);
            None
        }
        Step::Withdraw(at) => {
            let at = at % session.both.globals.len();
            if session.withdrawn.insert(at) {
                let (global, judged) = session.both.globals[at];
                session.both.yuna.server.withdraw(global);
                session.both.libwayland.withdraw(judged);
            }
            None
        }
        Step::Forget(at) => {
            let at = at % session.both.globals.len();
            session.withdrawn.insert(at);
            let (global, judged) = session.both.globals[at];
            session.both.yuna.server.forget(global);
            session.both.libwayland.forget(judged);
            None
        }
    }
}

fn play_all(steps: &[(Step, Option<Spoil>, bool)]) {
    let mut session = Session::new();
    for (step, spoil, with_the_next) in steps {
        if let Some((mut bytes, names)) = play(&mut session, step) {
            if names.is_empty() {
                if let Some(spoil) = spoil {
                    bytes = spoilt(bytes, spoil);
                }
                session.pair.send(&bytes);
            } else {
                session.pair.send_with(&bytes, &names);
            }
        }
        if *with_the_next {
            continue;
        }
        session.compare(&format!("{step:?}"));
        if session.pair.of_yuna.closed {
            session.pair = session.both.connect();
            session.registry();
        }
    }
    session.compare("the end");
}

proptest! {
    #![proptest_config(sessions())]

    /// Right messages for most, in any order, 60 to a session.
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
}

/// `wl_data_device.enter` names a surface, and an offer, for which a global is bound: the server then hears that the
/// surface ended. libwayland ends a client that it is asked to tell of an object that is gone, where Yuna refuses the
/// compositor's event: a session must not come to it.
#[test]
fn no_event_names_an_object_that_ended_as_another_was_bound() {
    let mut session = Session::new();
    let seeds: Vec<_> = (0..8)
        .map(|_| Seed {
            number: 0,
            bytes: Vec::new(),
            odd: false,
        })
        .collect();
    let device = wayland::wl_data_device::INTERFACE;
    let device = (session.an_object(device, 0).expect("bound"), device);
    let surface = session.an_object(wayland::wl_surface::INTERFACE, 0);
    let (surface, _) = surface.expect("bound");
    let place = |messages: &[Message], name| messages.iter().position(|it| it.name == name);
    let destroy = place(wayland::wl_surface::INTERFACE.requests, "destroy").expect("one");
    let destroy = u16::try_from(destroy).expect("a few");
    session.pair.send(&message(surface, destroy, &[]));
    let enter = place(device.1.events, "enter").expect("one");
    let told = session.tell(device.0, device.1, enter, &seeds);
    assert!(told.is_none());
    session.compare("an event that could not be told");
    assert!(!session.pair.of_yuna.closed);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: sessions().cases.div_ceil(100), ..sessions() })]

    /// Every request and every event, each request from a client of its own.
    #[test]
    fn every_message_is_the_same(mut seeds in seeds()) {
        for seed in &mut seeds {
            seed.odd = false;
        }
        let mut session = Session::new();
        for interface in interfaces().filter(|it| !is_the_displays(it)) {
            for opcode in 0..interface.requests.len() {
                let (object, _) = session.an_object(interface, 0).expect("bound");
                let asked = session.asked(object, interface, opcode, &seeds);
                let (bytes, names) = asked.expect("every object can be had");
                if names.is_empty() {
                    session.pair.send(&bytes);
                } else {
                    session.pair.send_with(&bytes, &names);
                }
                let place = format!("{}.{}", interface.name, interface.requests[opcode].name);
                session.both.yuna.round();
                let noted = session.both.yuna.notes.requests.last();
                if interface.name != "wl_fixes" {
                    let (number, name, said) = noted.expect("one");
                    assert_eq!((*number, *name), (object, interface.requests[opcode].name));
                    assert_eq!(said.len(), interface.requests[opcode].arguments.len());
                }
                session.compare(&place);
                session.pair = session.both.connect();
                session.registry();
            }
            for opcode in 0..interface.events.len() {
                let object = session.an_object(interface, 0).expect("bound");
                let told = session.tell(object, interface, opcode, &seeds);
                told.expect("every object can be had");
                let place = format!("{}.{}", interface.name, interface.events[opcode].name);
                session.compare(&place);
                assert!(!session.pair.of_yuna.closed, "{place}");
            }
        }
    }
}
