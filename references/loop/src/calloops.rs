//! calloop's side.

#![expect(
    clippy::disallowed_methods,
    reason = "calloop's own insertion is what is compared here: no wake of Yuna's goes uncounted"
)]

use std::time::{Duration, Instant};

use calloop::channel::{Event, sync_channel};
use calloop::generic::Generic;
use calloop::ping::make_ping;
use calloop::timer::{TimeoutAction, Timer};
use calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction, RegistrationToken};

use crate::{Answer, BOUND, Feed, Kind, Script, Side, World, due, pipe, read_one};

/// calloop, playing a script.
pub struct Calloops {
    handle: LoopHandle<'static, World<Calloops>>,
    /// The time that `CLOCK_MONOTONIC` starts at, as calloop's timers count.
    zero: Instant,
}

impl Calloops {
    /// Plays `script`.
    pub fn play(script: &Script) -> World<Calloops> {
        let mut event_loop = EventLoop::try_new().expect("a loop");
        let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
        let now = Duration::try_from(now).expect("a time after the boot");
        let mut world = World::new(Calloops {
            handle: event_loop.handle(),
            zero: Instant::now() - now,
        });
        world.play(script, |world| {
            event_loop
                .dispatch(Some(Duration::ZERO), world)
                .expect("a round");
        });
        world
    }
}

impl Side for Calloops {
    type Key = RegistrationToken;

    fn insert(&self, id: usize, kind: Kind) -> (RegistrationToken, Feed) {
        match kind {
            Kind::Pipe => {
                let (read, write) = pipe();
                let source = Generic::new(read, Interest::READ, Mode::Level);
                let inserted = self.handle.insert_source(source, move |_, file, world| {
                    read_one(file);
                    Ok(match world.run(id, "byte") {
                        Answer::Stay => PostAction::Continue,
                        Answer::Disable => PostAction::Disable,
                        Answer::Leave => PostAction::Remove,
                    })
                });
                (inserted.expect("inserted"), Feed::Pipe(write))
            }
            Kind::Wakes => {
                let (ping, source) = make_ping().expect("a ping");
                let inserted = self.handle.insert_source(source, move |(), _, world| {
                    world.run(id, "wake");
                });
                (
                    inserted.expect("inserted"),
                    Feed::Wakes(Box::new(move || ping.ping())),
                )
            }
            Kind::Channel => {
                let (sender, channel) = sync_channel(BOUND);
                let inserted = self.handle.insert_source(channel, move |event, _, world| {
                    world.run(
                        id,
                        match event {
                            Event::Msg(()) => "message",
                            Event::Closed => "closed",
                        },
                    );
                });
                let send = move || sender.try_send(()).expect("a place");
                (inserted.expect("inserted"), Feed::Channel(Box::new(send)))
            }
            Kind::Timer(rank) => {
                let timer = Timer::from_deadline(self.zero + due(rank, id));
                let inserted = self.handle.insert_source(timer, move |_, _, world| {
                    match world.run(id, "due") {
                        Answer::Leave => TimeoutAction::Drop,
                        Answer::Stay | Answer::Disable => TimeoutAction::ToDuration(Duration::ZERO),
                    }
                });
                (inserted.expect("inserted"), Feed::None)
            }
        }
    }

    fn remove(&self, key: RegistrationToken) {
        self.handle.remove(key);
    }

    fn disable(&self, key: RegistrationToken) {
        self.handle.disable(&key).expect("disabled");
    }

    fn enable(&self, key: RegistrationToken) {
        self.handle.enable(&key).expect("enabled");
    }
}
