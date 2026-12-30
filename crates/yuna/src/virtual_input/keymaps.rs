//! The keymaps that clients give their virtual keyboards, each read by a process of its own,
//! `yuna-keymap`, which ends at once ([the rules](../../../../docs/rules/keyboards.md)).
//!
//! While one is read, what all of its client's virtual devices do waits behind it, in order: a
//! client's keys are read with the keymap that it gave before them, and a click that it makes after
//! a key comes after it. The other clients wait for nothing.

use std::collections::VecDeque;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use calloop::generic::Generic;
use calloop::timer::{TimeoutAction, Timer};
use calloop::{Interest, LoopHandle, Mode, PostAction, RegistrationToken};
use rustc_hash::FxHashMap;
use rustix::fs::{MemfdFlags, memfd_create};
use yuna_input::{GivenKeymap, KeymapRefusal};
use yuna_process::End;
use yuna_seat::Device;
use yuna_types::{ClientId, SeatId};

use super::protocol::DeviceAsks;
use crate::rest::{Source, Wake, insert_source};
use crate::state::State;

/// The executable that reads a keymap.
const READER: &str = "yuna-keymap";

/// How long a reader may take, on real time: past it, it is ended. It reads real keymaps in some
/// tens of milliseconds; on a loaded machine it waits for its turn.
const READING_TAKES_AT_MOST: Duration = Duration::from_secs(5);

/// The most that a client's virtual devices do while one of its keymaps is read: some seconds of a
/// fast mouse. A client that does more is ended, for what it does cannot be lost silently.
const MAX_WAITING: usize = 4_096;

/// The most keymaps among them: each holds a file.
const MAX_WAITING_KEYMAPS: usize = 16;

/// What waits for a client's keymap.
#[derive(Debug)]
pub(super) enum Step {
    /// A virtual device does this.
    Asked(Device, DeviceAsks),
    /// A virtual device is gone.
    Gone(Device),
}

impl Step {
    fn is_keymap(&self) -> bool {
        matches!(self, Step::Asked(_, DeviceAsks::Keymap { .. }))
    }
}

/// A client that has a keymap read, and what waits behind it.
#[derive(Debug)]
struct Waiting {
    reading: Reading,
    steps: VecDeque<Step>,
    /// Whether it did more than may wait: only the ends of its devices still do.
    is_over: bool,
}

/// The keymaps being read: one at a time for each client.
#[derive(Debug, Default)]
pub(crate) struct KeymapReadings {
    of: FxHashMap<ClientId, Waiting>,
    /// The number of the last reading.
    last: u64,
    /// What watched readings that are over.
    unwatched: Vec<RegistrationToken>,
    /// The processes ended before the round's end that would have watched them: each is watched there
    /// until it is reaped.
    unreaped: Vec<Arc<OwnedFd>>,
}

/// A process that reads a keymap. It is ended with this.
#[derive(Debug)]
struct Reading {
    number: u64,
    /// The virtual keyboard that brings it.
    device: Device,
    /// Names the process: readable once it has ended.
    process: Arc<OwnedFd>,
    output: File,
    /// Its end's watch, and its time's: none until the round's end.
    watches: Option<[RegistrationToken; 2]>,
    /// Whether the loop reaps its process, whenever that ends: its time is over, or its client left.
    is_reaped_by_the_loop: bool,
}

impl Drop for Reading {
    fn drop(&mut self) {
        if self.is_reaped_by_the_loop {
            // A file that never answers may hold it in the kernel: nothing waits for that.
            yuna_process::kill(&self.process);
        } else {
            // Harmless for one that has ended, which its descriptor still names.
            yuna_process::kill_and_reap(&self.process);
        }
    }
}

impl Reading {
    /// Starts `reader` on the `size` bytes of `keymap`, a client's own file: Yuna passes it on, and
    /// never reads it.
    fn start(
        reader: &Path,
        (number, device): (u64, Device),
        (keymap, size): (OwnedFd, u32),
    ) -> io::Result<Reading> {
        let output = File::from(memfd_create("yuna-keymap-read", MemfdFlags::CLOEXEC)?);
        let mut reader = Command::new(reader);
        reader
            .arg(size.to_string())
            .env_clear()
            .stdin(Stdio::from(keymap))
            .stdout(Stdio::from(output.try_clone()?))
            .stderr(Stdio::null());
        // Where XKB's own files are, when it is not where libxkbcommon was built to look.
        if let Some(root) = std::env::var_os("XKB_CONFIG_ROOT") {
            reader.env("XKB_CONFIG_ROOT", root);
        }
        let process = yuna_process::spawn_own_process(reader, &[])?;
        Ok(Reading {
            number,
            device,
            process: Arc::new(process.pidfd),
            output,
            watches: None,
            is_reaped_by_the_loop: false,
        })
    }

    /// The keymap that its process wrote, once it has ended.
    fn keymap(&self) -> Result<GivenKeymap, KeymapRefusal> {
        let end = yuna_process::reap(self.process.as_fd());
        // What it wrote is judged alone; its end says why there is nothing.
        GivenKeymap::from_reader(&self.output).map_err(|unwritten| match end {
            Some(End::Exited(code)) => KeymapRefusal::of_code(code).unwrap_or(unwritten),
            _ => unwritten,
        })
    }
}

impl KeymapReadings {
    /// How many are being read.
    pub(crate) fn count(&self) -> usize {
        self.of.len()
    }

    /// Whether what `client`'s devices do waits.
    pub(super) fn is_waiting(&self, client: ClientId) -> bool {
        self.of.contains_key(&client)
    }

    /// `step` waits behind the keymap that `client` has read. False when too much waits: the client
    /// is to be ended.
    pub(super) fn wait(&mut self, client: ClientId, step: Step) -> bool {
        let Some(waiting) = self.of.get_mut(&client) else {
            return true;
        };
        if waiting.is_over {
            if matches!(step, Step::Gone(_)) {
                waiting.steps.push_back(step);
            }
            return true;
        }
        let keymaps = || waiting.steps.iter().filter(|step| step.is_keymap()).count();
        let is_full = waiting.steps.len() >= MAX_WAITING
            || (step.is_keymap() && keymaps() >= MAX_WAITING_KEYMAPS);
        waiting.steps.push_back(step);
        if is_full {
            waiting.is_over = true;
            waiting.steps.retain(|step| matches!(step, Step::Gone(_)));
        }
        !is_full
    }

    /// `client` left: when nothing that it did waits, its keymap is read for no one, and the reading
    /// ends. Gives the ends of its devices that waited, to be done now.
    pub(super) fn client_gone(&mut self, client: ClientId) -> VecDeque<Step> {
        let does = |step: &Step| matches!(step, Step::Asked(_, DeviceAsks::Act(_)));
        let waits_for_nothing = |waiting: &Waiting| !waiting.steps.iter().any(does);
        if !self.of.get(&client).is_some_and(waits_for_nothing) {
            return VecDeque::new();
        }
        let mut steps = self.end(client).map_or_else(VecDeque::new, |it| it.steps);
        steps.retain(|step| matches!(step, Step::Gone(_)));
        steps
    }

    /// Has `keymap`, a file and its size, read for `device` of `client`, `behind` waiting for it.
    pub(super) fn start(
        &mut self,
        client: ClientId,
        device: Device,
        keymap: (OwnedFd, u32),
        behind: VecDeque<Step>,
    ) -> Result<(), (io::Error, VecDeque<Step>)> {
        self.last += 1;
        let started = crate::own_executables::own_executable(READER)
            .and_then(|reader| Reading::start(&reader, (self.last, device), keymap));
        match started {
            Ok(reading) => {
                let waiting = Waiting {
                    reading,
                    steps: behind,
                    is_over: false,
                };
                self.of.insert(client, waiting);
                Ok(())
            }
            Err(error) => Err((error, behind)),
        }
    }

    /// Ends every reading; what waited goes with them. Gives the devices whose end waited.
    pub(super) fn end_all(&mut self) -> Vec<Device> {
        let clients: Vec<ClientId> = self.of.keys().copied().collect();
        let mut gone = Vec::new();
        for client in clients {
            let waiting = self.end(client);
            gone.extend(waiting.into_iter().flat_map(|it| it.steps).filter_map(
                |step| match step {
                    Step::Gone(device) => Some(device),
                    Step::Asked(..) => None,
                },
            ));
        }
        gone
    }

    /// Ends the reading of `client`, whose keymap is for no one any more, without waiting for its
    /// process: a file that never answers may hold it.
    fn end(&mut self, client: ClientId) -> Option<Waiting> {
        let mut ended = self.of.remove(&client)?;
        let reading = &mut ended.reading;
        match reading.watches {
            Some([_, late]) => self.unwatched.push(late),
            None => self.unreaped.push(reading.process.clone()),
        }
        reading.is_reaped_by_the_loop = true;
        Some(ended)
    }

    /// Takes the reading of `client`, whose process has ended.
    fn take(&mut self, client: ClientId) -> Option<Waiting> {
        let mut waiting = self.of.remove(&client)?;
        let watches = waiting.reading.watches.take();
        self.unwatched.extend(watches.into_iter().flatten());
        Some(waiting)
    }

    /// The reading `number` of `client`, which takes too long, and what waited for it: none if it is
    /// over. Its end stays watched, since only then can its process be reaped.
    fn take_late(&mut self, client: ClientId, number: u64) -> Option<Waiting> {
        let is_late = |waiting: &Waiting| waiting.reading.number == number;
        if !self.of.get(&client).is_some_and(is_late) {
            return None;
        }
        let mut late = self.of.remove(&client)?;
        late.reading.is_reaped_by_the_loop = true;
        Some(late)
    }
}

impl State {
    /// At the round's end: watches the processes that began to read a keymap in it, and no longer
    /// those that are over.
    pub(crate) fn watch_keymap_readers(&mut self, handle: &LoopHandle<'static, State>) {
        let seat = self.serving.served.id();
        let mut unwatchable = Vec::new();
        let readings = &mut self.serving.virtual_input.keymaps;
        if readings.of.is_empty() && readings.unwatched.is_empty() && readings.unreaped.is_empty() {
            return;
        }
        for token in readings.unwatched.drain(..) {
            handle.remove(token);
        }
        for process in readings.unreaped.drain(..) {
            if let Err(error) = watch_end(handle, seat, process, |_| {}) {
                tracing::error!(%error, "a keymap's reader, ended, cannot be reaped");
            }
        }
        for (&client, waiting) in &mut readings.of {
            if waiting.reading.watches.is_some() {
                continue;
            }
            match watch(handle, seat, client, &waiting.reading) {
                Ok(watches) => waiting.reading.watches = Some(watches),
                Err(error) => {
                    tracing::error!(%error, "a keymap's reader cannot be watched");
                    unwatchable.push(client);
                }
            }
        }
        for client in unwatchable {
            self.keymap_is_read(client, None);
        }
    }

    /// The process that read `client`'s keymap has ended, the reading `number` if one is named: the
    /// keymap is its keyboard's, or refused, and what waited for it is done.
    fn keymap_is_read(&mut self, client: ClientId, number: Option<u64>) {
        let readings = &mut self.serving.virtual_input.keymaps;
        let is_that = |waiting: &Waiting| number.is_none_or(|it| it == waiting.reading.number);
        if !readings.of.get(&client).is_some_and(is_that) {
            return;
        }
        let Some(waiting) = readings.take(client) else {
            return;
        };
        let device = waiting.reading.device;
        let keymap = waiting.reading.keymap();
        // Its process has ended: nothing is waited for.
        drop(waiting.reading);
        self.keymap_given(client, device, keymap);
        self.do_what_waited(client, waiting.steps);
    }

    /// The reading `number` of `client` takes too long: its keymap is refused, its process ended, and
    /// what waited for it is done, even if that process cannot end yet.
    fn keymap_is_late(&mut self, client: ClientId, number: u64) {
        let readings = &mut self.serving.virtual_input.keymaps;
        let Some(late) = readings.take_late(client, number) else {
            return;
        };
        let device = late.reading.device;
        drop(late.reading);
        self.keymap_given(client, device, Err(KeymapRefusal::Late));
        self.do_what_waited(client, late.steps);
    }
}

/// Watches for the end of `reading`, and for the end of its time.
fn watch(
    handle: &LoopHandle<'static, State>,
    seat: SeatId,
    client: ClientId,
    reading: &Reading,
) -> Result<[RegistrationToken; 2], calloop::Error> {
    let number = reading.number;
    let ended = watch_end(handle, seat, reading.process.clone(), move |state| {
        state.keymap_is_read(client, Some(number));
    })?;
    let late = insert_source(
        handle,
        Wake::of_seat(Source::ClientKeymapTimeout, seat),
        Timer::from_duration(READING_TAKES_AT_MOST),
        move |_, _, state| {
            state.keymap_is_late(client, number);
            TimeoutAction::Drop
        },
    );
    match late {
        Ok(late) => Ok([ended, late]),
        Err(error) => {
            handle.remove(ended);
            Err(error.error)
        }
    }
}

/// Has `when_ended` called once `process` ends, then reaps it if that did not.
fn watch_end(
    handle: &LoopHandle<'static, State>,
    seat: SeatId,
    process: Arc<OwnedFd>,
    when_ended: impl Fn(&mut State) + 'static,
) -> Result<RegistrationToken, calloop::Error> {
    let wake = Wake::of_seat(Source::ClientKeymap, seat);
    let ended = Generic::new(process, Interest::READ, Mode::Level);
    let token = insert_source(handle, wake, ended, move |_, process, state| {
        when_ended(state);
        yuna_process::reap(process.as_fd());
        Ok(PostAction::Remove)
    })?;
    Ok(token)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use yuna_seat::Origin;

    use super::super::protocol::VirtualAct;
    use super::*;

    const CLIENT: ClientId = ClientId(1);
    const KEYBOARD: Device = Device {
        origin: Origin::Client(CLIENT),
        number: 1,
    };

    /// A reading by a shell with this script, in place of `yuna-keymap`.
    fn reading_by(name: &str, script: &str) -> Reading {
        let name = format!("yuna-reader-{}-{name}", std::process::id());
        let reader = std::env::temp_dir().join(name);
        // Written by another process: a test that starts one while this one wrote it would hold it
        // open there, and it could not be started.
        let script = format!("#!/bin/sh\nprintf ''; {script}\n");
        let written = Command::new("/bin/sh")
            .args(["-c", "printf %s \"$1\" > \"$2\" && chmod 700 \"$2\"", "sh"])
            .args([std::ffi::OsStr::new(&script), reader.as_os_str()])
            .status();
        assert!(written.expect("a shell").success());
        let given = File::from(memfd_create("given", MemfdFlags::CLOEXEC).expect("a memfd"));
        (&given).write_all(b"given\0").expect("written");
        let reading = Reading::start(&reader, (1, KEYBOARD), (given.into(), 6));
        let reading = reading.expect("started");
        // It goes with a script that ends; one that goes on is not to need it.
        ends_within(&reading, Duration::from_secs(1));
        std::fs::remove_file(&reader).expect("removed");
        reading
    }

    fn ends_within(reading: &Reading, time: Duration) -> bool {
        has_ended_within(&reading.process, time)
    }

    fn has_ended_within(process: &OwnedFd, time: Duration) -> bool {
        let mut ended = [PollFd::new(process, PollFlags::IN)];
        let time = Timespec::try_from(time).expect("a time");
        poll(&mut ended, Some(&time)).expect("polled") == 1
    }

    fn refusal(reading: &Reading) -> KeymapRefusal {
        assert!(ends_within(reading, Duration::from_secs(20)));
        let Err(refusal) = reading.keymap() else {
            panic!("a keymap");
        };
        refusal
    }

    #[test]
    fn a_reader_that_fails_gives_no_keymap() {
        let include = KeymapRefusal::Include;
        let refuses = format!("exit {}", include.code());
        for (name, script, why) in [
            ("silent", "exit 0", KeymapRefusal::Unwritten),
            ("unknown", "exit 99", KeymapRefusal::Unwritten),
            ("refuses", refuses.as_str(), include),
            ("killed", "kill -KILL $$", KeymapRefusal::Unwritten),
        ] {
            assert_eq!(refusal(&reading_by(name, script)), why, "{script}");
        }
    }

    #[test]
    fn a_reader_that_writes_no_whole_keymap_gives_none() {
        let without_bound = "s=xxxxxxxx; for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16; \
                             do s=$s$s; done; printf \"$s\\000\"";
        for (name, script, why) in [
            ("cut", "printf 'xkb_keymap {'", KeymapRefusal::Unwritten),
            ("other", r"printf 'nothing\000'", KeymapRefusal::Malformed),
            ("bytes", r"printf '\377\000'", KeymapRefusal::Unwritten),
            ("large", without_bound, KeymapRefusal::Unwritten),
        ] {
            assert_eq!(refusal(&reading_by(name, script)), why, "{script}");
        }
    }

    #[test]
    fn a_reader_out_of_time_is_ended_and_waited_for_no_more() {
        let reading = reading_by("late", "while :; do read -r line; done");
        assert!(!ends_within(&reading, Duration::ZERO));
        let mut readings = KeymapReadings::default();
        let waiting = Waiting {
            reading,
            steps: VecDeque::new(),
            is_over: false,
        };
        readings.of.insert(CLIENT, waiting);
        assert!(readings.take_late(CLIENT, 2).is_none(), "another reading");
        let late = readings.take_late(CLIENT, 1).expect("the late one");
        assert!(!readings.is_waiting(CLIENT));
        let process = late.reading.process.clone();
        assert!(!has_ended_within(&process, Duration::ZERO));
        drop(late);
        assert!(has_ended_within(&process, Duration::from_secs(20)));
        assert_eq!(
            yuna_process::reap(process.as_fd()),
            Some(End::Killed(rustix::process::Signal::KILL.as_raw())),
            "left to its end's watch, which reaps it"
        );
    }

    /// A client that leaves waits for its reader's end no more than one whose time is over.
    #[test]
    fn a_reader_whose_client_leaves_is_ended_and_not_waited_for() {
        let events = calloop::EventLoop::<State>::try_new().expect("a loop");
        for is_watched in [false, true] {
            let mut reading = reading_by("leaves", "while :; do read -r line; done");
            let watched = watch(&events.handle(), SeatId(2), CLIENT, &reading);
            reading.watches = is_watched.then(|| watched.expect("watched"));
            let late = reading.watches.map(|[_, late]| late);
            let process = reading.process.clone();
            let mut readings = KeymapReadings::default();
            let waiting = Waiting {
                reading,
                steps: VecDeque::from([Step::Gone(KEYBOARD)]),
                is_over: false,
            };
            readings.of.insert(CLIENT, waiting);
            assert_eq!(readings.client_gone(CLIENT).len(), 1);
            assert_eq!(readings.unwatched.first(), late.as_ref(), "its time's");
            assert_eq!(readings.unreaped.len(), usize::from(!is_watched));
            assert!(has_ended_within(&process, Duration::from_secs(20)));
            assert_eq!(
                yuna_process::reap(process.as_fd()),
                Some(End::Killed(rustix::process::Signal::KILL.as_raw())),
                "left to the loop, which reaps it"
            );
        }
    }

    #[test]
    fn a_reader_goes_with_yuna() {
        let reading = reading_by("left", "while :; do read -r line; done");
        let process = reading.process.clone();
        drop(reading);
        // Ended and waited for: the kernel knows no such process.
        let known = rustix::process::pidfd_send_signal(&process, rustix::process::Signal::TERM);
        assert_eq!(known, Err(rustix::io::Errno::SRCH));
    }

    #[test]
    fn what_waits_for_a_keymap_is_bounded_and_the_ends_of_devices_are_kept() {
        let mut readings = KeymapReadings::default();
        let waiting = Waiting {
            reading: reading_by("bounded", "exit 0"),
            steps: VecDeque::new(),
            is_over: false,
        };
        readings.of.insert(CLIENT, waiting);
        let act = || {
            Step::Asked(
                KEYBOARD,
                DeviceAsks::Act(VirtualAct::MoveBy { dx: 1.0, dy: 0.0 }),
            )
        };
        for _ in 0..MAX_WAITING {
            assert!(readings.wait(CLIENT, act()));
        }
        assert!(!readings.wait(CLIENT, act()), "the client is to be ended");
        assert!(readings.wait(CLIENT, act()), "once");
        assert!(readings.wait(CLIENT, Step::Gone(KEYBOARD)));
        assert_eq!(readings.end_all(), [KEYBOARD]);
    }

    #[test]
    fn the_ends_of_devices_that_wait_are_bounded_too() {
        let mut readings = KeymapReadings::default();
        let waiting = Waiting {
            reading: reading_by("ends", "exit 0"),
            steps: VecDeque::new(),
            is_over: false,
        };
        readings.of.insert(CLIENT, waiting);
        for _ in 0..MAX_WAITING {
            assert!(readings.wait(CLIENT, Step::Gone(KEYBOARD)));
        }
        assert!(!readings.wait(CLIENT, Step::Gone(KEYBOARD)));
        assert!(readings.wait(CLIENT, Step::Gone(KEYBOARD)), "once");
        assert_eq!(readings.end_all().len(), MAX_WAITING + 2, "all are let go");
    }
}
