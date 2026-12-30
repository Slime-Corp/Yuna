//! Random devices that share the seat's keymap, press keys, ask modifiers and go, in any order: what
//! one that goes leaves, whoever else holds or asks something.
//!
//! `PROPTEST_CASES` gives the number of sequences, [`CASES`] without it.

use std::time::Duration;

use proptest::prelude::*;
use proptest::test_runner::{FileFailurePersistence, TestRunner};
use yuna_input::{Act, Input, KeyboardLayout, SeatKeymap};
use yuna_seat::{Device, Modifiers, Origin, Space, Stamp, Target};
use yuna_types::{ClientId, Point, SurfaceId};

/// A step: what to do, by which device, and how.
type Step = [u8; 3];
const CASES: u32 = 4_096;
const DEVICES: u8 = 4;
/// Linux's numbers of A, left Shift, right Shift and left Ctrl, with what each depresses.
const KEYS: [(u32, u32); 4] = [(30, 0), (42, 1), (54, 1), (29, 4)];

struct Nowhere;

impl Space for Nowhere {
    fn under(&mut self, _place: Point) -> Option<Target> {
        None
    }

    fn origin(&mut self, _surface: SurfaceId) -> Option<Point> {
        None
    }

    fn window(&mut self, _surface: SurfaceId) -> Option<SurfaceId> {
        None
    }
}

fn device(number: u8) -> Device {
    Device {
        origin: Origin::Client(ClientId(1)),
        number: u64::from(number),
    }
}

/// The devices of one seat, and what each asked that nothing ended since.
struct Shared {
    input: Input,
    stamps: u32,
    /// The last to have asked, whose group it is, is the last.
    asked: Vec<(u8, Modifiers)>,
    held: Vec<(u8, usize)>,
}

impl Shared {
    fn stamp(&mut self) -> Stamp {
        self.stamps += 1;
        Stamp {
            serial: self.stamps,
            time: Duration::ZERO,
        }
    }

    fn now(&self) -> Modifiers {
        self.input.seat().modifiers()
    }

    /// What is no longer in effect is asked no more.
    fn keep(&mut self) {
        let now = self.now();
        for (_, asked) in &mut self.asked {
            asked.depressed &= now.depressed;
            asked.latched &= now.latched;
            asked.locked &= now.locked;
        }
    }

    fn step(&mut self, [what, by, how]: Step) {
        let (by, stamp) = (by % DEVICES, self.stamp());
        match what % 8 {
            0..=3 => {
                let key = usize::from(how) % KEYS.len();
                let pressed = what % 2 == 0;
                let act = Act::Key {
                    key: KEYS[key].0,
                    pressed,
                };
                let out = &mut Vec::new();
                let done = self.input.handle(device(by), act, stamp, &mut Nowhere, out);
                if done.is_ok() {
                    self.held.retain(|held| *held != (by, key));
                    if pressed {
                        self.held.push((by, key));
                    }
                }
                self.keep();
            }
            4 | 5 => {
                let asked = Modifiers {
                    depressed: u32::from(how & 0b0101),
                    latched: u32::from(how >> 2 & 1),
                    locked: u32::from(how >> 3 & 0b10),
                    group: u32::from(how >> 6) % 3,
                };
                let act = Act::Modifiers(asked);
                let out = &mut Vec::new();
                let done = self.input.handle(device(by), act, stamp, &mut Nowhere, out);
                assert_eq!((done, self.now()), (Ok(()), asked));
                self.asked.retain(|it| it.0 != by);
                self.asked.push((by, asked));
                self.keep();
            }
            _ => self.gone(by, stamp),
        }
    }

    fn gone(&mut self, by: u8, stamp: Stamp) {
        let before = self.now();
        let released: Vec<usize> = self
            .held
            .iter()
            .filter(|it| it.0 == by)
            .map(|it| it.1)
            .collect();
        self.held.retain(|held| held.0 != by);
        let out = &mut Vec::new();
        self.input
            .device_gone(device(by), || stamp, &mut Nowhere, out);
        let now = self.now();
        let was_the_last = self.asked.last().is_some_and(|it| it.0 == by);
        self.asked.retain(|it| it.0 != by);
        // A key that it releases ends what others asked of the same modifier, as any release does.
        let ended = released
            .iter()
            .filter(|key| self.held.iter().all(|held| held.1 != **key))
            .fold(0, |all, key| all | KEYS[*key].1);
        for (_, asked) in &self.asked {
            assert_eq!(asked.depressed & !now.depressed & !ended, 0, "asked still");
            assert_eq!(
                (asked.latched & !now.latched, asked.locked & !now.locked),
                (0, 0)
            );
        }
        let by_keys = self.held.iter().fold(0, |all, held| all | KEYS[held.1].1);
        let lost = before.depressed & !now.depressed;
        assert_eq!(lost & by_keys & !ended, 0, "keys hold it still");
        if was_the_last {
            assert_eq!(by_keys & !now.depressed, 0, "what keys hold comes back");
        }
        if self.asked.is_empty() {
            assert_eq!(now.depressed, by_keys, "keys alone");
        }
        let last = self.asked.last().map_or(0, |(_, asked)| asked.group);
        assert_eq!(now.group, last, "the group of the last to have asked");
        self.keep();
    }
}

#[test]
fn a_device_that_goes_takes_what_is_its_own_and_nothing_else() {
    let mut config = ProptestConfig::with_failure_persistence(FileFailurePersistence::Direct(
        "tests/properties.proptest-regressions",
    ));
    if std::env::var_os("PROPTEST_CASES").is_none() {
        config.cases = CASES;
    }
    let names = KeyboardLayout {
        layout: "us,fr,de".to_owned(),
        variant: String::new(),
        options: String::new(),
    };
    let keymap = SeatKeymap::compile(names).expect("the layouts compile");
    let mut runner = TestRunner::new(config);
    let sequences = prop::collection::vec(any::<Step>(), 0..40);
    let ran = runner.run(&sequences, |steps| {
        let mut shared = Shared {
            input: Input::new(&keymap),
            stamps: 0,
            asked: Vec::new(),
            held: Vec::new(),
        };
        for step in steps {
            shared.step(step);
        }
        for by in 0..DEVICES {
            let stamp = shared.stamp();
            shared.gone(by, stamp);
        }
        assert_eq!(shared.now(), Modifiers::default(), "nobody holds nor asks");
        Ok(())
    });
    if let Err(failure) = ran {
        panic!("{failure}");
    }
}
