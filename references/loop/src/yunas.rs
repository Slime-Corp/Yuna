//! Yuna's side.

use std::time::Duration;

use yuna_loop::{
    After, EventLoop, LoopHandle, Ready, Rearm, Received, SourceKey, Woken, channel, waker,
};

use crate::{Answer, BOUND, Feed, Kind, Script, Side, World, due, pipe, read_one};

/// Yuna's loop, playing a script.
pub struct Yunas(LoopHandle<World<Yunas>>);

impl Woken for World<Yunas> {
    type Name = usize;

    fn woken_by(&mut self, id: usize) {
        self.woken.push((self.round, id));
    }
}

impl Yunas {
    /// Plays `script`.
    pub fn play(script: &Script) -> World<Yunas> {
        let mut event_loop = EventLoop::new().expect("a loop");
        let mut world = World::new(Yunas(event_loop.handle()));
        world.play(script, |world| {
            event_loop
                .round(world, Some(Duration::ZERO), None)
                .expect("a round");
        });
        world
    }
}

impl Side for Yunas {
    type Key = SourceKey;

    fn insert(&self, id: usize, kind: Kind) -> (SourceKey, Feed) {
        let (key, feed) = match kind {
            Kind::Pipe => {
                let (read, write) = pipe();
                let watched = self.0.watch(id, read, Ready::ToRead, move |file, world| {
                    read_one(file);
                    match world.run(id, "byte") {
                        Answer::Stay => After::Continue,
                        Answer::Disable => After::Disable,
                        Answer::Leave => After::Remove,
                    }
                });
                (watched, Feed::Pipe(write))
            }
            Kind::Wakes => {
                let (waker, wakes) = waker().expect("a waker");
                let inserted = self.0.on_wake(id, wakes, move |world| {
                    world.run(id, "wake");
                });
                (inserted, Feed::Wakes(Box::new(move || waker.wake())))
            }
            Kind::Channel => {
                let (sender, messages) = channel(BOUND).expect("a channel");
                let inserted = self.0.on_message(id, messages, move |received, world| {
                    world.run(
                        id,
                        match received {
                            Received::Message(()) => "message",
                            Received::Closed => "closed",
                        },
                    );
                });
                let send = move || sender.try_send(()).expect("a place");
                (inserted, Feed::Channel(Box::new(send)))
            }
            Kind::Timer(rank) => {
                let armed =
                    self.0
                        .timer_at(id, due(rank, id), move |world| match world.run(id, "due") {
                            Answer::Leave => Rearm::Never,
                            Answer::Stay | Answer::Disable => Rearm::After(Duration::ZERO),
                        });
                (armed, Feed::None)
            }
        };
        (key.expect("inserted"), feed)
    }

    fn remove(&self, key: SourceKey) {
        self.0.remove(key);
    }

    fn disable(&self, key: SourceKey) {
        self.0.disable(key).expect("disabled");
    }

    fn enable(&self, key: SourceKey) {
        self.0.enable(key).expect("enabled");
    }
}
