//! The cursors that programs only name (`cursor-shape-v1`: an arrow, a hand), as the machine's theme draws them, for the
//! captures that ask what shows at the pointer ([the captures](../../../../docs/rules/captures.md)).
//!
//! A cursor is read once a capture first needs it, at the size nearest to the theme's times its output's scale, then kept:
//! its files hold every size, megabytes of which one serves. The read waits for the disk, so it has a thread of its own
//! ([`Task::Cursors`]), which ends with it; on the manual clock the loop reads in its place. Until then the captures that ask
//! the pointer wait, for [`WAIT_BOUND`] at most: a disk that does not answer costs them the cursor, and nothing else. A theme
//! changed since is not seen for the cursors already read right.
//!
//! Where no theme has a cursor, Yuna's own arrow shows; it is looked for again [`WRONG_KEPT`] later, once a capture needs it,
//! which has the arrow meanwhile.
//!
//! An animated cursor changes by the clock alone. Its next picture is a deadline only while a capture waits for something new:
//! at rest nothing runs, and the output draws no frame for it.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use yuna_cursor::{Found, LARGEST_SIDE, Picture, Theme};
use yuna_loop::Waker;

use crate::clock::Deadline;
use crate::drawing::capture::PendingCapture;
use crate::drawing::capture_task::PingedAtTheEnd;
use crate::seat_protocol::Cursor;
use crate::state::State;
use crate::tasks::{Task, TaskThread, spawn};

/// How long a capture waits for the cursors that it needs, all together, and how long any waits for one read.
const WAIT_BOUND: Duration = Duration::from_millis(250);

/// How long another shows in the place of a cursor that was not found, or a file of which was refused, before it is looked
/// for again.
const WRONG_KEPT: Duration = Duration::from_secs(10);

/// The most bytes of pictures kept, but for those that an output needs now: the cursor named, at its scale, of 32 MiB at most
/// (`yuna-cursor`). What a client is known to have copied may hold one longer. One of 48 pixels has 9 KiB, and 38 times that when it moves.
const MOST_KEPT: usize = 16 << 20;

/// A cursor's name, and the size wanted, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Asked {
    name: &'static str,
    size: u32,
}

/// A picture of a cursor read, with a number that no other has.
#[derive(Debug)]
pub(crate) struct NamedPicture {
    pub id: u64,
    pub picture: Picture,
}

/// A named cursor, as it shows on an output.
#[derive(Debug, Clone)]
pub(crate) struct NamedShown {
    pub picture: Arc<NamedPicture>,
    /// The output's pixel where its top-left corner lies.
    pub corner: (i32, i32),
}

impl PartialEq for NamedShown {
    fn eq(&self, other: &NamedShown) -> bool {
        (self.picture.id, self.corner) == (other.picture.id, other.corner)
    }
}

/// The theme, and what was read of it.
#[derive(Debug, Default)]
pub(crate) struct NamedCursors {
    /// None shows no named cursor.
    theme: Option<Theme>,
    /// Wakes the loop once a read is over; none when the loop reads itself.
    answered: Option<Waker>,
    /// The oldest first. One that was not found is here too, with Yuna's own arrow.
    read: Vec<ReadCursor>,
    /// One at a time.
    reading: Option<Reading>,
    /// Whether a test keeps reads from ending ([`Compositor::hold_cursor_reads`](crate::Compositor::hold_cursor_reads)).
    is_held: bool,
    /// Whether [`Deadline::Cursors`] is armed.
    is_armed: bool,
    last_picture: u64,
}

#[derive(Debug)]
struct ReadCursor {
    asked: Asked,
    pictures: Vec<Arc<NamedPicture>>,
    /// When its first picture began.
    since: Duration,
    /// The files refused while it was looked for.
    refused: Vec<PathBuf>,
    /// From when it is looked for again, if it may not be the right one.
    again_from: Option<Duration>,
}

/// A read on its thread.
#[derive(Debug)]
struct Reading {
    asked: Asked,
    found: Receiver<Found>,
    thread: TaskThread,
    /// Until when captures wait for it; none once they do no more.
    until: Option<Duration>,
}

impl ReadCursor {
    fn bytes(&self) -> usize {
        self.pictures.iter().map(|it| it.picture.pixels.len()).sum()
    }

    /// The picture that shows at `now`, and when the next one does, if any does. The pictures follow one another without end,
    /// but for one whose delay is 0, which stays.
    fn shown_at(&self, now: Duration) -> Option<(&Arc<NamedPicture>, Option<Duration>)> {
        let delay = |it: &Arc<NamedPicture>| Duration::from_millis(it.picture.delay_ms.into());
        if let [alone] = &self.pictures[..] {
            return Some((alone, None));
        }
        let mut elapsed = now.saturating_sub(self.since);
        if self.pictures.iter().all(|it| !delay(it).is_zero()) {
            let whole: Duration = self.pictures.iter().map(delay).sum();
            elapsed = remainder(elapsed, whole);
        }
        for picture in &self.pictures {
            let delay = delay(picture);
            if delay.is_zero() {
                return Some((picture, None));
            }
            match elapsed.checked_sub(delay) {
                Some(left) => elapsed = left,
                None => return Some((picture, Some(now.saturating_add(delay - elapsed)))),
            }
        }
        None
    }
}

/// What is left of `time` once `whole`, more than nothing, is taken from it as often as it holds.
fn remainder(time: Duration, whole: Duration) -> Duration {
    const SECOND: u128 = 1_000_000_000;
    let left = time.as_nanos() % whole.as_nanos().max(1);
    // At most `time`, whose seconds hold in 64 bits.
    Duration::new((left / SECOND) as u64, (left % SECOND) as u32)
}

impl NamedCursors {
    /// Those of `theme`, read on a thread that wakes the loop by `answered`, or by the loop itself without one.
    pub(crate) fn of_theme(theme: Theme, answered: Option<Waker>) -> NamedCursors {
        let mut named = NamedCursors::default();
        (named.theme, named.answered) = (Some(theme), answered);
        named
    }

    fn find(&self, asked: Asked) -> Option<&ReadCursor> {
        self.read.iter().find(|read| read.asked == asked)
    }

    /// Whether the cursor `asked` is to read: it never was, or in vain and not lately.
    fn is_to_read(&self, asked: Asked, now: Duration) -> bool {
        let again_from = self.find(asked).map(|read| read.again_from);
        again_from.is_none_or(|from| from.is_some_and(|from| from <= now))
    }

    /// Keeps `found`, read for `asked`, whose first picture shows from `now` on, and lets go of the oldest past
    /// [`MOST_KEPT`], but for those `in_use`: dropped, they would be read again at once, and drop this one.
    fn keep(&mut self, asked: Asked, found: Found, now: Duration, in_use: &[Asked]) {
        let last = self.read.iter().position(|read| read.asked == asked);
        let last = last.map(|at| self.read.remove(at));
        // Looked for again, the same is not told again.
        let told = last.as_ref().map_or(&[][..], |last| &last.refused);
        for refused in &found.refused {
            if !told.contains(&refused.path) {
                tracing::warn!(cursor = asked.name, path = ?refused.path, why = %refused.why, "a cursor's file is refused");
            }
        }
        let refused: Vec<PathBuf> = found.refused.into_iter().map(|it| it.path).collect();
        let is_right = !found.pictures.is_empty() && refused.is_empty();
        let again_from = (!is_right).then(|| now.saturating_add(WRONG_KEPT));
        let mut pictures = found.pictures;
        if pictures.is_empty() {
            if last.is_none() {
                tracing::info!(
                    cursor = asked.name,
                    "no cursor theme has it: Yuna's own arrow shows"
                );
            }
            pictures.push(yuna_cursor::arrow(asked.size));
        }
        let is_the_same =
            |last: &ReadCursor| last.pictures.iter().map(|it| &it.picture).eq(&pictures);
        let (pictures, since) = match last {
            // No news to those who copied it.
            Some(last) if is_the_same(&last) => (last.pictures, last.since),
            _ => {
                let pictures = pictures.into_iter().map(|picture| {
                    self.last_picture += 1;
                    Arc::new(NamedPicture {
                        id: self.last_picture,
                        picture,
                    })
                });
                (pictures.collect(), now)
            }
        };
        let read = ReadCursor {
            asked,
            pictures,
            since,
            refused,
            again_from,
        };
        let mut bytes = read.bytes() + self.read.iter().map(ReadCursor::bytes).sum::<usize>();
        self.read.retain(|kept| {
            let goes = bytes > MOST_KEPT && !in_use.contains(&kept.asked);
            if goes {
                bytes -= kept.bytes();
            }
            !goes
        });
        self.read.push(read);
    }

    /// Starts to read `asked` on a thread, which `answered` tells of.
    fn start_to_read(
        &mut self,
        asked: Asked,
        theme: Theme,
        answered: Waker,
        now: Duration,
    ) -> io::Result<()> {
        let (answer, found) = mpsc::sync_channel(1);
        let thread = spawn(Task::Cursors, move || {
            // Dropped last, a panic included: the loop then finds the channel closed.
            let _answered = PingedAtTheEnd(answered);
            let answer = answer;
            // Read unless Yuna stops.
            let _ = answer.send(theme.cursor(asked.name, asked.size));
        })?;
        self.reading = Some(Reading {
            asked,
            found,
            thread,
            until: Some(now.saturating_add(WAIT_BOUND)),
        });
        Ok(())
    }
}

impl Drop for NamedCursors {
    fn drop(&mut self) {
        if let Some(reading) = self.reading.take() {
            let until = Instant::now() + Task::Cursors.join_bound();
            reading.thread.join_by(until);
        }
    }
}

impl State {
    /// The cursor that the program under the pointer names, at output `index`'s scale; none without a theme, nor where the
    /// pointer is too far for a cursor to show on that output.
    fn cursor_named(&self, index: usize) -> Option<Asked> {
        let theme = self.captures.named.theme.as_ref()?;
        let place = self.pointer_place()?;
        let Cursor::Named(name) = self.seat()?.protocol.cursor() else {
            return None;
        };
        let output = &self.outputs[index];
        let scale = output.mode.scale().get();
        let is_near = |place: f64, side: u32| {
            let farthest = f64::from(LARGEST_SIDE);
            (-farthest..=f64::from(side) + farthest).contains(&(place * scale))
        };
        if !is_near(place.x - output.rect.x, output.mode.width())
            || !is_near(place.y - output.rect.y, output.mode.height())
        {
            return None;
        }
        let size = f64::from(theme.size()) * scale;
        Some(Asked {
            name,
            size: size.round().max(1.0) as u32,
        })
    }

    /// The cursor named, if it is still to read for output `index`, and worth waiting for.
    pub(crate) fn cursor_to_read(&self, index: usize) -> Option<Asked> {
        let asked = self.cursor_named(index)?;
        let named = &self.captures.named;
        let is_late = named
            .reading
            .as_ref()
            .is_some_and(|reading| reading.until.is_none());
        (!is_late && named.is_to_read(asked, self.clock.now())).then_some(asked)
    }

    /// Whether the cursor named is still to read for output `index`, and has no picture to show meanwhile.
    fn lacks_cursor(&self, index: usize) -> bool {
        let to_read = self.cursor_to_read(index);
        to_read.is_some_and(|asked| self.captures.named.find(asked).is_none())
    }

    /// The cursors that the outputs' captures would show now.
    fn cursors_in_use(&self) -> Vec<Asked> {
        let outputs = 0..self.outputs.len();
        outputs
            .filter_map(|index| self.cursor_named(index))
            .collect()
    }

    /// Whether the waiting capture at `at`, of output `index`, has a cursor to wait for, as it is told then.
    pub(crate) fn capture_waits_for_cursor(&mut self, at: usize, index: usize) -> bool {
        // One looked for again shows meanwhile as it did.
        if !self.is_cursor_being_read(index) || !self.lacks_cursor(index) {
            return false;
        }
        let now = self.clock.now();
        let pending = &mut self.captures.pending[at];
        let ends = now.saturating_add(WAIT_BOUND);
        let ends = *pending.cursor_wait_ends.get_or_insert(ends);
        pending.waits_for_cursor = now < ends;
        pending.waits_for_cursor
    }

    /// Whether the cursor named is still to read for output `index`: it is then being read, or will be once the one being
    /// read is.
    fn is_cursor_being_read(&mut self, index: usize) -> bool {
        let Some(asked) = self.cursor_to_read(index) else {
            return false;
        };
        if self.captures.named.reading.is_some() {
            return true;
        }
        let (now, in_use) = (self.clock.now(), self.cursors_in_use());
        let named = &mut self.captures.named;
        let Some(theme) = named.theme.clone() else {
            return false;
        };
        let Some(answered) = named.answered.clone() else {
            let found = theme.cursor(asked.name, asked.size);
            named.keep(asked, found, now, &in_use);
            return false;
        };
        match named.start_to_read(asked, theme, answered, now) {
            Ok(()) => true,
            Err(error) => {
                tracing::error!(cursor = asked.name, %error, "no thread to read a cursor on: Yuna's own arrow shows");
                named.keep(asked, Found::default(), now, &in_use);
                false
            }
        }
    }

    /// At output `index`'s refresh: its captures that ask the pointer wait for the cursor named, if it is not read yet, rather
    /// than be of this frame without it.
    pub(crate) fn have_captures_wait_for_cursor(&mut self, index: usize) {
        let output = self.outputs[index].id;
        let mut waits = false;
        for at in 0..self.captures.pending.len() {
            let pending = &self.captures.pending[at];
            let asks = pending.is_queued()
                && pending.output == Some(output)
                && pending.frame.is_none()
                && pending.destination.with_pointer();
            waits |= asks && self.capture_waits_for_cursor(at, index);
        }
        if waits {
            self.arm_cursors();
        }
    }

    /// The thread that read a cursor is over: keeps what it read, and the captures that waited for it go on.
    pub(crate) fn cursor_read(&mut self) {
        let (now, in_use) = (self.clock.now(), self.cursors_in_use());
        let named = &mut self.captures.named;
        if named.is_held {
            return;
        }
        let Some(reading) = &named.reading else {
            return;
        };
        let asked = reading.asked;
        let found = match reading.found.try_recv() {
            Ok(found) => found,
            Err(TryRecvError::Empty) => return,
            // Only a panic of its own ends it so, which the hook logged.
            Err(TryRecvError::Disconnected) => {
                tracing::error!(
                    cursor = asked.name,
                    "reading a cursor failed: Yuna's own arrow shows"
                );
                Found::default()
            }
        };
        named.reading = None;
        named.keep(asked, found, now, &in_use);
        self.end_waits_for_cursor(|_| true);
    }

    /// The captures that wait for a cursor, and that `ends` names, wait no more, or for another one that they need now.
    fn end_waits_for_cursor(&mut self, ends: impl Fn(&PendingCapture) -> bool) {
        let mut waiting = Vec::new();
        for pending in &mut self.captures.pending {
            if pending.waits_for_cursor && ends(pending) {
                pending.waits_for_cursor = false;
                waiting.push(pending.capture);
            }
        }
        for capture in waiting {
            self.capture_ready(capture);
        }
        self.arm_cursors();
    }

    /// A cursor's next picture is due, or the end of the captures' wait for one being read.
    pub(crate) fn cursors_due(&mut self) {
        self.captures.named.is_armed = false;
        let now = self.clock.now();
        if let Some(reading) = &mut self.captures.named.reading
            && reading.until.take_if(|until| *until <= now).is_some()
        {
            tracing::warn!(
                cursor = reading.asked.name,
                "a cursor is not read yet: the captures go on without it"
            );
            self.end_waits_for_cursor(|_| true);
        }
        self.end_waits_for_cursor(|pending| {
            pending.cursor_wait_ends.is_some_and(|ends| ends <= now)
        });
        self.reconsider_waiting_captures();
    }

    /// Has the captures that wait for a cursor go on where none is to read any more: the program hid it, or shows another.
    pub(crate) fn end_needless_waits_for_cursor(&mut self) {
        if !self.captures.pending.iter().any(|it| it.waits_for_cursor) {
            return;
        }
        let outputs = 0..self.outputs.len();
        let needed = outputs.filter(|&index| self.lacks_cursor(index));
        let needed: Vec<_> = needed.map(|index| Some(self.outputs[index].id)).collect();
        self.end_waits_for_cursor(|pending| !needed.contains(&pending.output));
    }

    /// Arms the next time that [`State::cursors_due`] has something to do, and no other.
    pub(crate) fn arm_cursors(&mut self) {
        let named = &self.captures.named;
        if named.theme.is_none() || (self.captures.pending.is_empty() && !named.is_armed) {
            return;
        }
        let read_by = named.reading.as_ref().and_then(|reading| reading.until);
        let waiting = self.captures.pending.iter().filter(|pending| {
            pending.new_content
                && pending.is_queued()
                && pending.frame.is_none()
                && pending.destination.with_pointer()
        });
        let next_picture = waiting.filter_map(|pending| {
            let index = self.output_index(pending.output?)?;
            self.named_at_pointer(index)?;
            self.captures
                .named
                .find(self.cursor_named(index)?)?
                .shown_at(self.clock.now())?
                .1
        });
        let waits = self.captures.pending.iter();
        let waits = waits.filter(|pending| pending.waits_for_cursor);
        let waits = waits.flat_map(|pending| [pending.cursor_wait_ends, read_by]);
        let next = next_picture.chain(waits.flatten()).min();
        if self.captures.named.is_armed {
            self.clock.disarm(Deadline::Cursors);
        }
        if let Some(next) = next {
            self.clock.arm(Deadline::Cursors, next);
        }
        self.captures.named.is_armed = next.is_some();
    }

    /// The cursor named, where it shows on output `index`: its picture pixel for pixel, its hotspot at the pixel nearest to
    /// the pointer. None before it is read, nor where nothing of it is on the output.
    pub(crate) fn named_at_pointer(&self, index: usize) -> Option<NamedShown> {
        let read = self.captures.named.find(self.cursor_named(index)?)?;
        let (shown, _) = read.shown_at(self.clock.now())?;
        let output = &self.outputs[index];
        let (place, scale) = (self.pointer_place()?, output.mode.scale().get());
        let along = |place: f64, hotspot: u32| {
            // Both within the layout and a picture's sides: far from the bounds.
            (place * scale).round() as i32 - hotspot as i32
        };
        let picture = &shown.picture;
        let corner = (
            along(place.x - output.rect.x, picture.hotspot.0),
            along(place.y - output.rect.y, picture.hotspot.1),
        );
        let shows = |corner: i32, side: u32, of: u32| {
            i64::from(corner) < i64::from(of) && i64::from(corner) + i64::from(side) > 0
        };
        let is_on = shows(corner.0, picture.width, output.mode.width())
            && shows(corner.1, picture.height, output.mode.height());
        is_on.then(|| NamedShown {
            picture: Arc::clone(shown),
            corner,
        })
    }

    /// Has the reads of cursors kept from ending, or ends the one kept: a test's.
    pub(crate) fn hold_cursor_reads(&mut self, hold: bool) {
        self.captures.named.is_held = hold;
        self.cursor_read();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CURSOR: Asked = Asked {
        name: "wait",
        size: 24,
    };

    fn pictures(delays: &[u32]) -> Found {
        let picture = |&delay_ms: &u32| Picture {
            width: 1,
            height: 1,
            hotspot: (0, 0),
            delay_ms,
            pixels: vec![0; 4],
        };
        Found {
            pictures: delays.iter().map(picture).collect(),
            refused: Vec::new(),
        }
    }

    /// The numbers of the pictures shown at these milliseconds after the read, each with the time until the next.
    fn shown(delays: &[u32], at: &[u64]) -> Vec<(u64, Option<u64>)> {
        let mut named = NamedCursors::default();
        let since = Duration::from_secs(5);
        named.keep(CURSOR, pictures(delays), since, &[]);
        let read = named.find(CURSOR).expect("it was read");
        let shown_at = |&at: &u64| {
            let now = since + Duration::from_millis(at);
            let (picture, next) = read.shown_at(now).expect("a picture");
            let next = next.map(|next| u64::try_from((next - now).as_millis()).expect("soon"));
            (picture.id, next)
        };
        at.iter().map(shown_at).collect()
    }

    #[test]
    fn the_pictures_follow_one_another_without_end() {
        let shown = shown(&[100, 50], &[0, 99, 100, 149, 150, 1_600]);
        let next = |picture, after| (picture, Some(after));
        assert_eq!(
            shown,
            [
                next(1, 100),
                next(1, 1),
                next(2, 50),
                next(2, 1),
                next(1, 100),
                next(2, 50)
            ]
        );
    }

    #[test]
    fn a_picture_without_a_delay_stays() {
        assert_eq!(shown(&[0, 50], &[0, 70]), [(1, None), (1, None)]);
        assert_eq!(
            shown(&[50, 0, 50], &[0, 50, 9_999]),
            [(1, Some(50)), (2, None), (2, None)]
        );
        assert_eq!(shown(&[50], &[0, 70]), [(1, None), (1, None)], "alone");
    }

    #[test]
    fn the_longest_delays_hold() {
        let longest = [u32::MAX; 3];
        assert_eq!(shown(&longest, &[0]), [(1, Some(u32::MAX.into()))]);
    }

    /// A cursor looked for again, and found the same, is no news and goes on where it was; another takes its place.
    #[test]
    fn the_same_cursor_read_again_stays_as_it_was() {
        let mut named = NamedCursors::default();
        let at = Duration::from_secs;
        let shown = |named: &NamedCursors| {
            let read = named.find(CURSOR).expect("it was read");
            let ids: Vec<u64> = read.pictures.iter().map(|it| it.id).collect();
            (named.read.len(), ids, read.since)
        };
        assert!(named.is_to_read(CURSOR, at(1)));
        named.keep(CURSOR, Found::default(), at(1), &[]);
        assert!(!named.is_to_read(CURSOR, at(10)));
        assert!(named.is_to_read(CURSOR, at(11)));
        named.keep(CURSOR, Found::default(), at(11), &[]);
        assert_eq!(shown(&named), (1, vec![1], at(1)), "Yuna's arrow");
        assert!(!named.is_to_read(CURSOR, at(20)));
        named.keep(CURSOR, pictures(&[100, 200]), at(21), &[]);
        assert_eq!(shown(&named), (1, vec![2, 3], at(21)));
        assert!(!named.is_to_read(CURSOR, at(1000)), "found");
        named.keep(CURSOR, pictures(&[100, 200]), at(1000), &[]);
        assert_eq!(shown(&named), (1, vec![2, 3], at(21)));
    }

    /// The oldest cursors read go first; the last stays however large it is, and those that an output needs.
    #[test]
    fn the_pictures_kept_are_bounded() {
        let of = |megabytes: usize| Found {
            pictures: vec![Picture {
                width: 1,
                height: 1,
                hotspot: (0, 0),
                delay_ms: 0,
                pixels: vec![0; megabytes << 20],
            }],
            refused: Vec::new(),
        };
        let mut named = NamedCursors::default();
        let mut keep = |size, megabytes, in_use: &[u32]| {
            let asked = |&size: &u32| Asked { size, ..CURSOR };
            let in_use: Vec<Asked> = in_use.iter().map(asked).collect();
            named.keep(asked(&size), of(megabytes), Duration::ZERO, &in_use);
            named
                .read
                .iter()
                .map(|read| read.asked.size)
                .collect::<Vec<_>>()
        };
        assert_eq!(keep(1, 6, &[]), [1]);
        assert_eq!(keep(2, 10, &[]), [1, 2]);
        assert_eq!(keep(3, 1, &[]), [2, 3]);
        assert_eq!(keep(4, 20, &[]), [4]);
        assert_eq!(keep(5, 20, &[4, 5]), [4, 5]);
        assert_eq!(keep(6, 1, &[4]), [4, 6]);
    }
}
