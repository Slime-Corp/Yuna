//! What a loop does in its rounds. Its order beside calloop's is compared in `references/loop`.

#![allow(
    clippy::disallowed_methods,
    reason = "the threads that wake the loop from outside are the test's, not Yuna's"
)]

use std::cell::Cell;
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::rc::Rc;
use std::time::{Duration, Instant};

use rustix::pipe::{PipeFlags, pipe_with};
use yuna_loop::{
    After, EventLoop, LoopHandle, Ready, Rearm, Received, SourceKey, TrySendError, Woken, channel,
    waker,
};

const MS: Duration = Duration::from_millis(1);
const NOW: Option<Duration> = Some(Duration::ZERO);

/// What the callbacks did, and who woke the loop.
#[derive(Default)]
struct Log {
    woken: Vec<&'static str>,
    ran: Vec<String>,
    key: Option<SourceKey>,
}

impl Woken for Log {
    type Name = &'static str;

    fn woken_by(&mut self, name: &'static str) {
        self.woken.push(name);
    }
}

impl Log {
    fn ran(&mut self, what: impl ToString) {
        self.ran.push(what.to_string());
    }

    fn take_ran(&mut self) -> Vec<String> {
        std::mem::take(&mut self.ran)
    }
}

fn event_loop() -> (EventLoop<Log>, LoopHandle<Log>, Log) {
    let event_loop = EventLoop::new().expect("a loop");
    let handle = event_loop.handle();
    (event_loop, handle, Log::default())
}

fn pipe() -> (OwnedFd, OwnedFd) {
    pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK).expect("a pipe")
}

/// A pipe's end that is always ready, watched as `name`.
fn always_ready(handle: &LoopHandle<Log>, name: &'static str) -> SourceKey {
    let (_, write) = pipe();
    let (read, held) = pipe();
    drop(held);
    drop(write);
    handle
        .watch(name, read, Ready::ToRead, move |_, log: &mut Log| {
            log.ran(name);
            After::Continue
        })
        .expect("watched")
}

#[test]
fn a_descriptor_ready_runs_its_callback_in_each_round_until_it_is_read() {
    let (mut event_loop, handle, mut log) = event_loop();
    let (read, write) = pipe();
    handle
        .watch("pipe", read, Ready::ToRead, |file, log: &mut Log| {
            let mut byte = [0];
            let read = rustix::io::read(file, &mut byte).expect("a byte");
            log.ran(format!("{read}:{}", byte[0]));
            After::Continue
        })
        .expect("watched");
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert!(log.ran.is_empty());
    rustix::io::write(&write, b"ab").expect("written");
    event_loop.round(&mut log, None, None).expect("a round");
    event_loop.round(&mut log, None, None).expect("a round");
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert_eq!(log.ran, ["1:97", "1:98"]);
    assert_eq!(log.woken, ["pipe", "pipe"]);
}

#[test]
fn a_descriptor_watched_for_its_hang_up_alone_says_nothing_else() {
    let (mut event_loop, handle, mut log) = event_loop();
    let (ours, theirs) = std::os::unix::net::UnixStream::pair().expect("a pair");
    handle
        .watch("end", ours, Ready::HungUp, |_, log: &mut Log| {
            log.ran("gone");
            After::Remove
        })
        .expect("watched");
    io::Write::write_all(&mut &theirs, b"news").expect("written");
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert!(log.ran.is_empty());
    drop(theirs);
    event_loop.round(&mut log, None, None).expect("a round");
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert_eq!(log.ran, ["gone"]);
}

#[test]
fn a_descriptor_watched_to_write_runs_once_it_has_room() {
    let (mut event_loop, handle, mut log) = event_loop();
    let (read, write) = pipe();
    while rustix::io::write(&write, &[0; 4096]).is_ok() {}
    handle
        .watch("full", write, Ready::ToWrite, |_, log: &mut Log| {
            log.ran("room");
            After::Remove
        })
        .expect("watched");
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert!(log.ran.is_empty());
    while rustix::io::read(&read, &mut [0; 4096]).is_ok() {}
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert_eq!(log.ran, ["room"]);
}

/// The kernel watches what a descriptor is open on, not its number: a copy of it keeps that there.
#[test]
fn a_source_removed_wakes_nobody_though_a_copy_of_its_descriptor_is_ready() {
    let (mut event_loop, handle, mut log) = event_loop();
    let (read, write) = pipe();
    let _copy = read.try_clone().expect("a copy");
    let key = handle
        .watch("copied", read, Ready::ToRead, |_, log: &mut Log| {
            log.ran("copied");
            After::Continue
        })
        .expect("watched");
    rustix::io::write(&write, b"x").expect("written");
    handle.remove(key);
    let before = Instant::now();
    event_loop
        .round(&mut log, Some(30 * MS), None)
        .expect("a round");
    assert!(before.elapsed() >= 30 * MS);
    assert!(log.ran.is_empty());
}

/// A source whose descriptor changes under the loop, against what [`LoopHandle::watch`] asks: the kernel then refuses to
/// watch it no more.
#[test]
fn a_round_tells_the_kernels_error_once_every_source_ran() {
    use std::os::fd::{AsFd, BorrowedFd};
    struct Changing {
        ends: [OwnedFd; 2],
        second: Rc<Cell<bool>>,
    }
    impl AsFd for Changing {
        fn as_fd(&self) -> BorrowedFd<'_> {
            self.ends[usize::from(self.second.get())].as_fd()
        }
    }
    let (mut event_loop, handle, mut log) = event_loop();
    let (read, held) = pipe();
    drop(held);
    let second = Rc::new(Cell::new(false));
    let file = Changing {
        ends: [read, pipe().0],
        second: second.clone(),
    };
    handle
        .watch("changing", file, Ready::ToRead, move |_, _| {
            second.set(true);
            After::Disable
        })
        .expect("watched");
    always_ready(&handle, "other");
    handle
        .timer("timer", Duration::ZERO, |log: &mut Log| {
            log.ran("timer");
            Rearm::Never
        })
        .expect("armed");
    let failed = event_loop.round(&mut log, NOW, None).expect_err("refused");
    assert_eq!(failed.kind(), io::ErrorKind::NotFound);
    assert_eq!(log.ran, ["other", "timer"]);
}

#[test]
fn a_regular_file_is_refused_as_not_pollable_and_leaves_nothing() {
    let (_event_loop, handle, _log) = event_loop();
    let file = File::open("/proc/self/exe").expect("this test's own program");
    let held = Rc::new(());
    let weak = Rc::downgrade(&held);
    let refused = handle
        .watch("file", file, Ready::ToRead, move |_, _| {
            let _held = &held;
            After::Continue
        })
        .expect_err("a regular file");
    assert_eq!(
        refused.raw_os_error(),
        Some(rustix::io::Errno::PERM.raw_os_error())
    );
    assert!(weak.upgrade().is_none(), "what it holds was dropped");
}

#[test]
fn a_source_removed_or_disabled_by_one_before_it_does_not_run_in_that_round() {
    let (mut event_loop, handle, mut log) = event_loop();
    let others: Rc<Cell<Vec<SourceKey>>> = Rc::default();
    let (held, of_the_first) = (others.clone(), handle.clone());
    let (wake, wakes) = waker().expect("a waker");
    handle
        .on_wake("first", wakes, move |log: &mut Log| {
            log.ran("first");
            let keys = held.take();
            of_the_first.remove(keys[0]);
            of_the_first.disable(keys[1]).expect("still there");
            of_the_first.remove(keys[2]);
            held.set(keys);
        })
        .expect("inserted");
    // Ready before the others: the kernel gives them in that order.
    wake.wake();
    let removed = always_ready(&handle, "removed");
    let disabled = always_ready(&handle, "disabled");
    let timer = handle
        .timer("timer", Duration::ZERO, |log: &mut Log| {
            log.ran("timer");
            Rearm::Never
        })
        .expect("armed");
    others.set(vec![removed, disabled, timer]);
    event_loop.round(&mut log, NOW, None).expect("a round");
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert_eq!(log.take_ran(), ["first"]);
    assert_eq!(log.woken, ["first"]);
    handle.enable(disabled).expect("still there");
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert_eq!(log.ran, ["disabled"]);
    assert!(handle.enable(removed).is_err(), "it left the loop");
    assert!(handle.disable(timer).is_err(), "it left the loop");
}

#[test]
fn what_takes_the_place_of_a_source_gone_is_never_taken_for_it() {
    let (mut event_loop, handle, mut log) = event_loop();
    let (wake, wakes) = waker().expect("a waker");
    let gone: Rc<Cell<Option<SourceKey>>> = Rc::default();
    let (held, inside) = (gone.clone(), handle.clone());
    handle
        .on_wake("first", wakes, move |_| {
            let key = held.get().expect("a source to replace");
            inside.remove(key);
            always_ready(&inside, "new");
        })
        .expect("inserted");
    wake.wake();
    let old = always_ready(&handle, "old");
    gone.set(Some(old));
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert_eq!(log.woken, ["first"], "the new one waits for the next round");
    handle.remove(old);
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert_eq!(log.woken, ["first", "new"]);
}

#[test]
fn a_callback_may_remove_disable_and_enable_its_own_source() {
    let (mut event_loop, handle, mut log) = event_loop();
    let inside = handle.clone();
    let (read, held) = pipe();
    drop(held);
    // Another descriptor of the same pipe's end: epoll would go on watching it once the source's is closed.
    let copy = read.try_clone().expect("a copy");
    let key = handle
        .watch("own", read, Ready::ToRead, move |_, log: &mut Log| {
            let key = log.key.expect("its key");
            log.ran("own");
            match log.ran.len() {
                1 => {
                    inside.disable(key).expect("there");
                    inside.enable(key).expect("there");
                }
                2 => inside.disable(key).expect("there"),
                _ => inside.remove(key),
            }
            After::Continue
        })
        .expect("watched");
    log.key = Some(key);
    for _ in 0..3 {
        event_loop.round(&mut log, NOW, None).expect("a round");
    }
    assert_eq!(log.ran.len(), 2, "disabled at the second");
    handle.enable(key).expect("still there");
    for _ in 0..3 {
        event_loop.round(&mut log, NOW, None).expect("a round");
    }
    assert_eq!(log.ran.len(), 3, "gone at the third");
    let before = Instant::now();
    event_loop
        .round(&mut log, Some(20 * MS), None)
        .expect("a round");
    assert!(before.elapsed() >= 20 * MS, "nothing watches the copy");
    drop(copy);
}

#[test]
fn a_source_dropped_may_reach_its_loop() {
    struct Removes(LoopHandle<Log>, SourceKey);
    impl Drop for Removes {
        fn drop(&mut self) {
            self.0.remove(self.1);
        }
    }
    let (mut event_loop, handle, mut log) = event_loop();
    let other = always_ready(&handle, "other");
    let removes = Removes(handle.clone(), other);
    let key = handle
        .timer("holds", 3600 * 1000 * MS, move |_| {
            let _ = &removes;
            Rearm::Never
        })
        .expect("armed");
    handle.remove(key);
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert!(log.ran.is_empty());
    let last = always_ready(&handle, "last");
    let removes = Removes(handle.clone(), last);
    handle
        .timer("holds", 3600 * 1000 * MS, move |_| {
            let _ = &removes;
            Rearm::Never
        })
        .expect("armed");
    drop(event_loop);
}

#[test]
fn a_loop_dropped_drops_its_sources_even_those_that_hold_a_handle_of_it() {
    let (event_loop, handle, _log) = event_loop();
    let held = Rc::new(());
    let (inside, copy) = (handle.clone(), held.clone());
    let key = handle
        .timer("holds", 3600 * 1000 * MS, move |_| {
            let _ = (&inside, &copy);
            Rearm::Never
        })
        .expect("armed");
    drop(event_loop);
    assert_eq!(Rc::strong_count(&held), 1);
    handle.remove(key);
}

/// A handle may outlive its loop, and what a loop drops may reach for it: nothing would ever run what they insert, nor
/// drop it.
#[test]
fn a_loop_gone_takes_no_source() {
    struct InsertsWhenDropped(LoopHandle<Log>, Rc<Cell<Option<bool>>>);
    impl Drop for InsertsWhenDropped {
        fn drop(&mut self) {
            let inserted = self.0.timer("late", Duration::ZERO, |_| Rearm::Never);
            self.1.set(Some(inserted.is_ok()));
        }
    }
    let (event_loop, handle, _) = event_loop();
    let taken = Rc::new(Cell::new(None));
    let held = InsertsWhenDropped(handle.clone(), taken.clone());
    let old = handle
        .timer("timer", Duration::ZERO, move |_| {
            let _held = &held;
            Rearm::Never
        })
        .expect("armed");
    drop(event_loop);
    assert_eq!(taken.get(), Some(false));
    let held = Rc::new(());
    let weak = Rc::downgrade(&held);
    let refused = handle.timer("later", Duration::ZERO, move |_| {
        let _held = &held;
        Rearm::Never
    });
    assert!(refused.is_err());
    assert!(weak.upgrade().is_none(), "what it holds was dropped");
    assert!(handle.enable(old).is_err());
}

#[test]
fn timers_due_run_the_earliest_first_and_after_the_descriptors() {
    let (mut event_loop, handle, mut log) = event_loop();
    for (name, after) in [("c", 3), ("a", 1), ("b", 2)] {
        handle
            .timer(name, after * MS, move |log: &mut Log| {
                log.ran(name);
                Rearm::Never
            })
            .expect("armed");
    }
    std::thread::sleep(4 * MS);
    always_ready(&handle, "file");
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert_eq!(log.ran, ["file", "a", "b", "c"]);
}

#[test]
fn a_timer_never_runs_early_and_runs_again_only_when_asked() {
    let (mut event_loop, handle, mut log) = event_loop();
    let start = Instant::now();
    let mut left = 2;
    handle
        .timer("timer", 5 * MS, move |log: &mut Log| {
            log.ran(start.elapsed().as_millis() / 5);
            left -= 1;
            if left > 0 {
                Rearm::After(5 * MS)
            } else {
                Rearm::Never
            }
        })
        .expect("armed");
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert!(log.ran.is_empty());
    event_loop.round(&mut log, None, None).expect("a round");
    assert!(start.elapsed() >= 5 * MS);
    event_loop.round(&mut log, None, None).expect("a round");
    assert!(start.elapsed() >= 10 * MS);
    assert_eq!(log.woken, ["timer", "timer"]);
    let before = Instant::now();
    event_loop
        .round(&mut log, Some(12 * MS), None)
        .expect("a round");
    assert!(before.elapsed() >= 12 * MS);
    assert_eq!(log.ran.len(), 2);
}

#[test]
fn a_timer_armed_in_a_round_waits_for_the_next_even_if_it_is_due() {
    let (mut event_loop, handle, mut log) = event_loop();
    let inside = handle.clone();
    handle
        .timer("first", Duration::ZERO, move |log: &mut Log| {
            log.ran("first");
            inside
                .timer("second", Duration::ZERO, |log: &mut Log| {
                    log.ran("second");
                    Rearm::Never
                })
                .expect("armed");
            Rearm::After(Duration::ZERO)
        })
        .expect("armed");
    event_loop.round(&mut log, None, None).expect("a round");
    assert_eq!(log.take_ran(), ["first"]);
    event_loop.round(&mut log, None, None).expect("a round");
    assert_eq!(log.take_ran(), ["second", "first"]);
}

#[test]
fn a_time_too_far_to_count_never_comes() {
    let (mut event_loop, handle, mut log) = event_loop();
    handle
        .timer("never", Duration::MAX, |log: &mut Log| {
            log.ran("never");
            Rearm::Never
        })
        .expect("armed");
    let (wake, wakes) = waker().expect("a waker");
    handle
        .on_wake("wake", wakes, |log: &mut Log| log.ran("wake"))
        .expect("inserted");
    wake.wake();
    event_loop.round(&mut log, None, None).expect("a round");
    assert_eq!(log.ran, ["wake"]);
}

#[test]
fn a_timer_disabled_keeps_its_time() {
    let (mut event_loop, handle, mut log) = event_loop();
    let key = handle
        .timer("timer", 2 * MS, |log: &mut Log| {
            log.ran("timer");
            Rearm::Never
        })
        .expect("armed");
    handle.disable(key).expect("there");
    event_loop
        .round(&mut log, Some(5 * MS), None)
        .expect("a round");
    assert!(log.ran.is_empty());
    handle.enable(key).expect("there");
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert_eq!(log.ran, ["timer"]);
}

#[test]
fn the_datas_own_deadline_ends_a_round_and_is_told_by_its_name() {
    let (mut event_loop, _handle, mut log) = event_loop();
    let now = || {
        let clock = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
        Duration::try_from(clock).expect("a time")
    };
    // Far enough that a busy machine reaches the round before it.
    let ahead = 100 * MS;
    let deadline = Some((now() + ahead, "refresh"));
    event_loop.round(&mut log, NOW, deadline).expect("a round");
    assert!(log.woken.is_empty());
    event_loop.round(&mut log, None, deadline).expect("a round");
    assert_eq!(log.woken, ["refresh"]);
    // Not acted on, it is due still.
    event_loop.round(&mut log, None, deadline).expect("a round");
    assert_eq!(log.woken, ["refresh", "refresh"]);
    // A time that no longer counts wakes nobody.
    let later = Some((now() + ahead, "refresh"));
    event_loop.round(&mut log, NOW, later).expect("a round");
    event_loop
        .round(&mut log, Some(ahead + 20 * MS), None)
        .expect("a round");
    assert_eq!(log.woken.len(), 2);
}

#[test]
fn a_wake_from_another_thread_runs_once_however_many_came() {
    let (mut event_loop, handle, mut log) = event_loop();
    let (wake, wakes) = waker().expect("a waker");
    handle
        .on_wake("wake", wakes, |log: &mut Log| log.ran("wake"))
        .expect("inserted");
    let other = std::thread::spawn(move || {
        for _ in 0..3 {
            wake.wake();
        }
    });
    other.join().expect("it woke the loop");
    event_loop.round(&mut log, None, None).expect("a round");
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert_eq!(log.ran, ["wake"]);
    assert_eq!(log.woken, ["wake"]);
}

/// calloop ends the source of a waker dropped, and wakes the loop to do so.
#[test]
fn the_last_waker_dropped_wakes_nobody() {
    let (mut event_loop, handle, mut log) = event_loop();
    let (wake, wakes) = waker().expect("a waker");
    let key = handle
        .on_wake("wake", wakes, |log: &mut Log| log.ran("wake"))
        .expect("inserted");
    drop(wake);
    let before = Instant::now();
    event_loop
        .round(&mut log, Some(10 * MS), None)
        .expect("a round");
    assert!(before.elapsed() >= 10 * MS);
    assert!(log.woken.is_empty());
    handle.disable(key).expect("it stays");
}

#[test]
fn a_waker_whose_source_is_gone_does_nothing() {
    let (event_loop, handle, _log) = event_loop();
    let (wake, wakes) = waker().expect("a waker");
    let key = handle.on_wake("wake", wakes, |_| {}).expect("inserted");
    handle.remove(key);
    wake.wake();
    drop(event_loop);
    wake.wake();
}

fn log_messages(handle: &LoopHandle<Log>, messages: yuna_loop::Messages<u32>) -> SourceKey {
    handle
        .on_message(
            "channel",
            messages,
            |received, log: &mut Log| match received {
                Received::Message(number) => log.ran(number),
                Received::Closed => log.ran("closed"),
            },
        )
        .expect("inserted")
}

#[test]
fn messages_come_in_order_then_the_end_once_every_sender_is_gone() {
    let (mut event_loop, handle, mut log) = event_loop();
    let (sender, messages) = channel(4).expect("a channel");
    let other = sender.clone();
    log_messages(&handle, messages);
    sender.send(1).expect("sent");
    other.send(2).expect("sent");
    event_loop.round(&mut log, None, None).expect("a round");
    assert_eq!(log.take_ran(), ["1", "2"]);
    assert_eq!(log.woken, ["channel"], "one wake for the round's messages");
    drop(sender);
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert!(log.ran.is_empty(), "one sender is left");
    other.send(3).expect("sent");
    drop(other);
    event_loop.round(&mut log, None, None).expect("a round");
    assert_eq!(log.take_ran(), ["3", "closed"]);
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert_eq!(log.woken.len(), 2);
}

#[test]
fn a_channel_full_refuses_and_is_emptied_in_one_round() {
    let (mut event_loop, handle, mut log) = event_loop();
    let (sender, messages) = channel(2).expect("a channel");
    log_messages(&handle, messages);
    sender.try_send(1).expect("a place");
    sender.try_send(2).expect("a place");
    assert!(matches!(sender.try_send(3), Err(TrySendError::Full(3))));
    event_loop.round(&mut log, None, None).expect("a round");
    assert_eq!(log.ran, ["1", "2"]);
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert_eq!(log.woken.len(), 1, "it was known to be empty");
}

#[test]
fn a_channels_messages_wait_while_it_is_disabled() {
    let (mut event_loop, handle, mut log) = event_loop();
    let (sender, messages) = channel(2).expect("a channel");
    let key = log_messages(&handle, messages);
    handle.disable(key).expect("there");
    sender.send(1).expect("sent");
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert!(log.ran.is_empty());
    handle.enable(key).expect("there");
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert_eq!(log.ran, ["1"]);
    handle.remove(key);
    assert!(sender.send(2).is_err());
}

/// What a callback changes holds at once, for its own source too, whatever waits in its channel.
#[test]
fn a_channel_that_disables_or_removes_itself_gives_no_other_message() {
    let (mut event_loop, handle, mut log) = event_loop();
    let (sender, messages) = channel(3).expect("a channel");
    let own = handle.clone();
    let key = handle
        .on_message("channel", messages, move |received, log: &mut Log| {
            let key = log.key.expect("its key");
            match received {
                Received::Message(1) => own.disable(key).expect("there"),
                Received::Message(2) => own.remove(key),
                _ => {}
            }
            log.ran(format!("{received:?}"));
        })
        .expect("inserted");
    log.key = Some(key);
    for number in 1..=3 {
        sender.try_send(number).expect("a place");
    }
    event_loop.round(&mut log, NOW, None).expect("a round");
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert_eq!(log.take_ran(), ["Message(1)"]);
    handle.enable(key).expect("there");
    event_loop.round(&mut log, NOW, None).expect("a round");
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert_eq!(log.take_ran(), ["Message(2)"]);
    assert!(sender.send(4).is_err(), "the source left");
}

/// Were a sender to wake the loop before its message is in the channel, or before it has left it, the loop could find
/// nothing and sleep on. The loop turns without a pause here, to fall between the two.
#[test]
fn what_a_sender_did_is_there_once_it_woke_the_loop() {
    use std::sync::atomic::{AtomicBool, Ordering};
    const TIMES: usize = 10_000;
    let (mut event_loop, handle, mut log) = event_loop();
    let (work, given) = std::sync::mpsc::sync_channel::<(yuna_loop::Sender<u32>, _)>(1);
    let thread = std::thread::spawn(move || {
        for (sender, done) in given {
            let done: std::sync::Arc<AtomicBool> = done;
            sender.try_send(1).expect("a place");
            done.store(true, Ordering::Release);
            while done.load(Ordering::Acquire) {
                // Both may share one processor: never held while the other has something to do.
                std::thread::yield_now();
            }
            drop(sender);
            done.store(true, Ordering::Release);
        }
    });
    for _ in 0..TIMES {
        let (sender, messages) = channel(1).expect("a channel");
        log_messages(&handle, messages);
        let done = std::sync::Arc::new(AtomicBool::new(false));
        work.send((sender, done.clone())).expect("the thread runs");
        for what in ["1", "closed"] {
            while !done.load(Ordering::Acquire) {
                event_loop.round(&mut log, NOW, None).expect("a round");
                std::thread::yield_now();
            }
            event_loop.round(&mut log, NOW, None).expect("a round");
            assert_eq!(log.take_ran(), [what]);
            done.store(false, Ordering::Release);
        }
    }
    drop(work);
    thread.join().expect("it ran");
}

/// The channel's wakes are taken before its messages, and a sender that waited for a place wakes the loop once its message
/// has it: the loop never sleeps on a message.
#[test]
fn a_message_that_waited_for_a_place_wakes_the_loop() {
    const FOREVER: Duration = Duration::from_secs(20);
    for _ in 0..10_000 {
        let (mut event_loop, handle, mut log) = event_loop();
        let (sender, messages) = channel(1).expect("a channel");
        log_messages(&handle, messages);
        sender.try_send(1).expect("a place");
        // Held until both came, or its end would wake the loop for the message.
        let held = sender.clone();
        let other = std::thread::spawn(move || sender.send(2).expect("the loop is there"));
        while log.ran.len() < 2 {
            let start = Instant::now();
            event_loop
                .round(&mut log, Some(FOREVER), None)
                .expect("a round");
            assert!(start.elapsed() < FOREVER, "asleep after {:?}", log.ran);
        }
        other.join().expect("it was sent");
        drop(held);
        assert_eq!(log.ran, ["1", "2"]);
    }
}

/// A round takes one more than the channel holds: its end, when it was full.
#[test]
fn the_end_of_a_full_channel_is_told_with_its_messages() {
    let (mut event_loop, handle, mut log) = event_loop();
    let (sender, messages) = channel(2).expect("a channel");
    log_messages(&handle, messages);
    sender.try_send(1).expect("a place");
    sender.try_send(2).expect("a place");
    drop(sender);
    event_loop.round(&mut log, NOW, None).expect("a round");
    assert_eq!(log.ran, ["1", "2", "closed"]);
}

/// The bound of a round: a sender that never stops, one descriptor always ready and one timer always due share
/// each round, and none keeps another out of it.
#[test]
fn a_source_that_never_empties_delays_no_other_past_a_round() {
    let (mut event_loop, handle, mut log) = event_loop();
    let (sender, messages) = channel(8).expect("a channel");
    let refill = sender.clone();
    handle
        .on_message("flood", messages, move |_: Received<u32>, _| {
            // As fast as it is emptied.
            refill.try_send(0).expect("the place of the one taken");
        })
        .expect("inserted");
    for number in 0..8 {
        sender.try_send(number).expect("a place");
    }
    always_ready(&handle, "file");
    handle
        .timer("timer", Duration::ZERO, |_| Rearm::After(Duration::ZERO))
        .expect("armed");
    for _ in 0..100 {
        log.woken.clear();
        event_loop.round(&mut log, None, None).expect("a round");
        log.woken.sort_unstable();
        assert_eq!(log.woken, ["file", "flood", "timer"]);
    }
}

/// More descriptors ready than one round serves: those left are the next round's first.
#[test]
fn past_the_most_that_a_round_serves_none_waits_for_two() {
    let limit = rustix::process::getrlimit(rustix::process::Resource::Nofile);
    if limit.current.is_some_and(|files| files < 1200) {
        rustix::process::setrlimit(
            rustix::process::Resource::Nofile,
            rustix::process::Rlimit {
                current: limit.maximum,
                ..limit
            },
        )
        .expect("a higher limit");
    }
    let (mut event_loop, handle, mut log) = event_loop();
    let mut ran = [0; 1100];
    for number in 0..ran.len() {
        let (wake, wakes) = waker().expect("a waker");
        wake.wake();
        handle
            .on_wake("one of many", wakes, move |log: &mut Log| {
                wake.wake();
                log.ran(number);
            })
            .expect("inserted");
    }
    for _ in 0..2 {
        event_loop.round(&mut log, None, None).expect("a round");
    }
    for number in log.take_ran() {
        ran[number.parse::<usize>().expect("a number")] += 1;
    }
    assert!(ran.iter().all(|&times| times >= 1));
}

/// The kernel ends a wait early when its process is stopped then goes on, as it does for a signal that the process
/// handles. The test's own process is left alone: a copy of it, which runs this test only, is the one stopped.
#[test]
fn a_wait_cut_short_goes_on_until_its_time() {
    use rustix::process::{Pid, Signal, kill_process};
    const THE_COPY: &str = "YUNA_LOOP_TEST_WAITS";
    if std::env::var_os(THE_COPY).is_some() {
        let (mut event_loop, _, mut log) = event_loop();
        let before = Instant::now();
        event_loop
            .round(&mut log, Some(500 * MS), None)
            .expect("a round");
        assert!(before.elapsed() >= 500 * MS);
        return;
    }
    let mut copy = std::process::Command::new(std::env::current_exe().expect("this test"))
        .args(["--exact", "a_wait_cut_short_goes_on_until_its_time"])
        .env(THE_COPY, "1")
        .stdout(std::process::Stdio::null())
        .spawn()
        .expect("a copy of the test");
    let pid = Pid::from_child(&copy);
    let result = loop {
        if let Some(result) = copy.try_wait().expect("its end") {
            break result;
        }
        for signal in [Signal::STOP, Signal::CONT] {
            kill_process(pid, signal).expect("not reaped yet");
            std::thread::sleep(20 * MS);
        }
    };
    assert!(result.success());
}

/// A second of rest, which costs the thread no context switch but the one that ends it. The program's
/// ten seconds are in `crates/yuna/tests/applications.rs`.
#[test]
fn a_loop_at_rest_is_not_scheduled() {
    let switches = |thread: i32| {
        let status = std::fs::read_to_string(format!("/proc/self/task/{thread}/status"))
            .expect("the thread's status");
        status
            .lines()
            .filter_map(|line| line.split_once("ctxt_switches:"))
            .map(|(_, count)| count.trim().parse::<u64>().expect("a count"))
            .sum::<u64>()
    };
    let (wake, wakes) = waker().expect("a waker");
    let (told, asleep) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        let (mut event_loop, handle, mut log) = event_loop();
        handle
            .on_wake("wake", wakes, |log: &mut Log| log.ran("wake"))
            .expect("inserted");
        // A timer armed then removed leaves the timerfd set until the next wait, which unsets it.
        let key = handle
            .timer("gone", 200 * MS, |log: &mut Log| {
                log.ran("gone");
                Rearm::Never
            })
            .expect("armed");
        event_loop.round(&mut log, Some(MS), None).expect("a round");
        handle.remove(key);
        let thread = rustix::thread::gettid().as_raw_nonzero().get();
        told.send(thread).expect("told");
        event_loop.round(&mut log, None, None).expect("a round");
        assert_eq!(log.ran, ["wake"]);
    });
    let id = asleep.recv().expect("its number");
    std::thread::sleep(100 * MS);
    let before = switches(id);
    std::thread::sleep(1000 * MS);
    assert_eq!(switches(id), before);
    wake.wake();
    thread.join().expect("it ran");
}

#[test]
fn a_timer_due_then_disabled_and_enabled_in_that_round_runs_once() {
    let (mut event_loop, handle, mut log) = event_loop();
    let inside = handle.clone();
    let (wake, wakes) = waker().expect("a waker");
    handle
        .on_wake("first", wakes, move |log: &mut Log| {
            let timer = log.key.expect("its key");
            inside.disable(timer).expect("there");
            inside.enable(timer).expect("there");
        })
        .expect("inserted");
    wake.wake();
    let timer = handle.timer("timer", Duration::ZERO, |log: &mut Log| {
        log.ran("timer");
        Rearm::After(3600 * 1000 * MS)
    });
    log.key = Some(timer.expect("armed"));
    for _ in 0..3 {
        event_loop.round(&mut log, NOW, None).expect("a round");
    }
    assert_eq!(log.ran, ["timer"]);
}
