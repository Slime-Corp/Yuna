//! The same script runs the same callbacks, in the same order and the same rounds, on calloop and on Yuna's
//! loop; and where the two differ on purpose, each does what the crate's documentation says.

#![expect(
    clippy::disallowed_methods,
    reason = "calloop's own insertion is what is compared here: no wake of Yuna's goes uncounted"
)]

use std::collections::HashSet;
use std::time::Duration;

use proptest::prelude::*;
use yuna_loop_reference::{Act, Answer, Calloops, Kind, Run, Script, Yunas};

fn kind() -> impl Strategy<Value = Kind> {
    prop_oneof![
        Just(Kind::Pipe),
        Just(Kind::Wakes),
        Just(Kind::Channel),
        (0..4u8).prop_map(Kind::Timer),
    ]
}

fn act(depth: u32) -> BoxedStrategy<Act> {
    let which = 0..8usize;
    let plain = prop_oneof![
        2 => which.clone().prop_map(Act::Remove),
        2 => which.clone().prop_map(Act::Disable),
        3 => which.clone().prop_map(Act::Enable),
        8 => which.clone().prop_map(Act::Feed),
        1 => which.prop_map(Act::Close),
    ];
    if depth == 0 {
        return plain.boxed();
    }
    let insert = (kind(), prop::collection::vec(run(depth - 1), 0..4))
        .prop_map(|(kind, runs)| Act::Insert(kind, runs));
    prop_oneof![3 => plain, 1 => insert].boxed()
}

fn run(depth: u32) -> impl Strategy<Value = Run> {
    let answer = prop_oneof![
        4 => Just(Answer::Stay),
        1 => Just(Answer::Disable),
        1 => Just(Answer::Leave),
    ];
    (prop::collection::vec(act(depth), 0..4), answer)
        .prop_map(|(acts, answer)| Run { acts, answer })
}

/// Some sources, then up to eight rounds, each after a few acts.
fn script() -> impl Strategy<Value = Script> {
    let first = prop::collection::vec(
        (kind(), prop::collection::vec(run(2), 0..5))
            .prop_map(|(kind, runs)| Act::Insert(kind, runs)),
        1..6,
    );
    let rounds = prop::collection::vec(prop::collection::vec(act(2), 0..8), 1..8);
    (first, rounds).prop_map(|(first, mut rounds)| {
        rounds.insert(0, first);
        rounds
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 4000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn the_same_callbacks_run_in_the_same_order(script in script()) {
        let (theirs, ours) = (Calloops::play(&script), Yunas::play(&script));
        prop_assert_eq!(&theirs.ran, &ours.ran);
        // Each source that ran was named once in its round, and no other was.
        let ran: HashSet<_> = ours.ran.iter().map(|&(round, id, _)| (round, id)).collect();
        let named: HashSet<_> = ours.woken.iter().copied().collect();
        prop_assert_eq!(named.len(), ours.woken.len());
        prop_assert_eq!(ran, named);
    }
}

/// The random scripts reach what they are for: were they to insert sources that never run, the two loops
/// would agree on nothing.
#[test]
fn the_scripts_run_many_callbacks_of_each_kind_that_change_the_others() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::TestRunner;
    let mut runner = TestRunner::deterministic();
    let mut counts = std::collections::HashMap::<&str, usize>::new();
    let mut together = 0;
    for _ in 0..500 {
        let script = script().new_tree(&mut runner).expect("a script").current();
        let ran = Yunas::play(&script).ran;
        for (_, _, what) in &ran {
            *counts.entry(what).or_default() += 1;
        }
        together += ran
            .chunk_by(|one, next| one.0 == next.0)
            .filter(|round| round.len() >= 3)
            .count();
    }
    for what in ["byte", "wake", "message", "closed", "due"] {
        assert!(counts.get(what).is_some_and(|&ran| ran > 50), "{counts:?}");
    }
    assert!(together > 300, "{together} rounds ran three callbacks");
}

/// calloop wakes once for a waker that nobody holds any more; Yuna's loop sleeps on.
#[test]
fn a_waker_dropped_wakes_calloop_alone() {
    let long = Duration::from_millis(30);
    let mut theirs = calloop::EventLoop::<()>::try_new().expect("a loop");
    let (ping, source) = calloop::ping::make_ping().expect("a ping");
    theirs
        .handle()
        .insert_source(source, |(), _, _| panic!("nobody called it"))
        .expect("inserted");
    drop(ping);
    let before = std::time::Instant::now();
    theirs.dispatch(Some(long), &mut ()).expect("a round");
    assert!(before.elapsed() < long);

    struct Nothing;
    impl yuna_loop::Woken for Nothing {
        type Name = ();
        fn woken_by(&mut self, (): ()) {
            panic!("nobody called it");
        }
    }
    let mut ours = yuna_loop::EventLoop::new().expect("a loop");
    let (waker, wakes) = yuna_loop::waker().expect("a waker");
    ours.handle().on_wake((), wakes, |_| {}).expect("inserted");
    drop(waker);
    let before = std::time::Instant::now();
    ours.round(&mut Nothing, Some(long), None).expect("a round");
    assert!(before.elapsed() >= long);
}

/// What a script leaves out, as calloop does it: `yuna-loop`'s own tests show what Yuna's loop does instead.
#[test]
fn calloop_refuses_a_second_disable_and_runs_twice_a_timer_enabled_again_once_due() {
    use calloop::RegistrationToken;
    use calloop::timer::{TimeoutAction, Timer};
    #[derive(Default)]
    struct Seen {
        timer: Option<RegistrationToken>,
        ran: usize,
    }
    let mut event_loop = calloop::EventLoop::<Seen>::try_new().expect("a loop");
    let (handle, inside) = (event_loop.handle(), event_loop.handle());
    let mut seen = Seen::default();
    let (ping, source) = calloop::ping::make_ping().expect("a ping");
    let first = handle
        .insert_source(source, move |(), _, seen: &mut Seen| {
            let timer = seen.timer.expect("its token");
            inside.disable(&timer).expect("disabled");
            inside.enable(&timer).expect("enabled");
        })
        .expect("inserted");
    ping.ping();
    let timer = handle.insert_source(Timer::immediate(), |_, _, seen: &mut Seen| {
        seen.ran += 1;
        TimeoutAction::ToDuration(Duration::from_secs(3600))
    });
    seen.timer = Some(timer.expect("inserted"));
    for _ in 0..3 {
        event_loop
            .dispatch(Some(Duration::ZERO), &mut seen)
            .expect("a round");
    }
    assert_eq!(seen.ran, 2);

    handle.disable(&first).expect("disabled");
    assert!(handle.disable(&first).is_err());
}

/// The messages that wait come all the same once a channel's callback disabled its own source.
#[test]
fn calloop_gives_the_messages_of_a_channel_that_disabled_itself() {
    use calloop::RegistrationToken;
    use calloop::channel::{Event, sync_channel};
    #[derive(Default)]
    struct Seen {
        own: Option<RegistrationToken>,
        messages: Vec<u32>,
    }
    let mut event_loop = calloop::EventLoop::<Seen>::try_new().expect("a loop");
    let (handle, inside) = (event_loop.handle(), event_loop.handle());
    let (sender, messages) = sync_channel(2);
    let own = handle.insert_source(messages, move |received, _, seen: &mut Seen| {
        if let Event::Msg(number) = received {
            seen.messages.push(number);
        }
        let _ = inside.disable(&seen.own.expect("its token"));
    });
    let mut seen = Seen {
        own: Some(own.expect("inserted")),
        ..Seen::default()
    };
    sender.send(1).expect("sent");
    sender.send(2).expect("sent");
    event_loop
        .dispatch(Some(Duration::ZERO), &mut seen)
        .expect("a round");
    assert_eq!(seen.messages, [1, 2]);
}

/// The last thing that a script leaves out.
#[test]
#[should_panic(expected = "already borrowed")]
fn calloop_panics_when_a_callback_enables_its_own_source() {
    use calloop::{Interest, Mode, PostAction, RegistrationToken, generic::Generic};
    let mut event_loop =
        calloop::EventLoop::<Option<RegistrationToken>>::try_new().expect("a loop");
    let (handle, inside) = (event_loop.handle(), event_loop.handle());
    let (read, write) = rustix::pipe::pipe().expect("a pipe");
    drop(write);
    let source = Generic::new(read, Interest::READ, Mode::Level);
    let own = handle.insert_source(source, move |_, _, own: &mut Option<RegistrationToken>| {
        let _ = inside.enable(&own.expect("its token"));
        Ok(PostAction::Continue)
    });
    let mut own = Some(own.expect("inserted"));
    let _ = event_loop.dispatch(Some(Duration::ZERO), &mut own);
}
