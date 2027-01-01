//! The frame loop ([ADR-0023](../../../../docs/adr/0023-frames-presentation-and-the-clock.md),
//! [ADR-0031](../../../../docs/adr/0031-frames-drawn-ahead-of-their-boundary.md)), and motion in it
//! ([ADR-0054](../../../../docs/adr/0054-motion-sampled-at-presentation-drawn-apart-from-told.md)).
//!
//! A commit of a surface shown on an output, or a change of the layout, arms that output's next
//! refresh; so does a refresh while the output's motion runs; nothing is armed otherwise. The
//! refresh is due at once when the output is idle: no frame waits for its refresh, and one could
//! begin now: at a fixed rate, the boundary after its last refresh has passed; under VRR, the
//! panel can start a refresh a vertical blank from now, and, with nothing new to draw, a shortest
//! refresh after the last one
//! ([ADR-0051](../../../../docs/adr/0051-emulated-vrr-as-the-monitors-traces-showed.md)).
//! Otherwise it is due at the refresh it can reach minus the output's *lead*, so that its
//! drawing ends before that refresh: at a fixed rate, the first boundary after its last refresh
//! whose time minus the lead is not yet past, and, while its motion runs, after the boundary its
//! last frame sampled (step 2 below). The lead is the longest drawing of the last
//! [`DRAWING_WINDOW`], each at least [`DRAWING_FLOOR`](yuna_output::DRAWING_FLOOR), plus
//! [`LEAD_MARGIN`](yuna_output::LEAD_MARGIN), at most one period;
//! a drawing is timed from its deadline to its end, which with Vulkan the GPU's own clock gives, or on the
//! processor the task that waits for it (`flights.rs`).
//!
//! With Vulkan, the refresh gives its frame to the GPU and the loop goes on: what follows the
//! drawing below waits for the GPU's end (`flights.rs`). An output whose frame is still being drawn
//! starts no other: its next refresh is armed when that one ends.
//!
//! At the refresh, in order:
//!
//! 1. If the layout changed, it is handed to the motion (`yuna_motion::Motion::update`, which
//!    arranges each output for itself), then arranged again for every output, as an animated
//!    change or, after an output was
//!    removed, an instant one; an output added starts at rest.
//!    The windows are told their sizes and states.
//! 2. The motion gives the output's frame at the time it is presented when on time: the boundary
//!    the refresh aims at; for a refresh due at once, the boundary its drawing reaches if it takes
//!    as long as the output's longest drawing of the last [`DRAWING_WINDOW`], or after rest its
//!    last one, at most one period, without the lead's floor and margin: on the manual clock with
//!    no draw hook, the first boundary at or after now. While the output's motion runs, each
//!    refresh samples a later time than the output's last frame did, at a fixed rate the
//!    boundary after at least, so that the motion never steps back: a frame drawn at once whose
//!    drawing ended sooner than predicted shows before the boundary it sampled, and at a fixed
//!    rate that boundary shows it again. Each window is drawn at its rectangle and alpha then;
//!    with animations off, or at rest, that is the arrangement. The output is drawn if anything on
//!    it is damaged, and keeps what it drew, which captures cut.
//! 3. The windows it shows, and those it tells they are visible, get their frame callbacks: once
//!    its frame is given to the GPU. The presentation feedback of those it shows is taken and held until the boundary the frame is
//!    presented at: the one it aimed at if its drawing ended by then, else the first after. It is
//!    sent at that boundary, through a deadline of its own. The captures that waited for the
//!    refresh are copied once it is drawn (`capture.rs`).
//! 4. While the motion is not over at the boundary sampled, the next refresh is armed as for
//!    something new, whether this one drew, found nothing changed or failed: the last frame is
//!    the arrangement, and then nothing is armed. Under VRR, a refresh of the motion that found
//!    nothing changed shows its frame again, so that the panel refreshes where the loop counts
//!    a refresh and the motion keeps the shortest refresh. So does any refresh that found nothing to
//!    draw and has presentation feedback to send: that says when the frame showed again.
//!
//! What a client is told follows its place, not its drawn rectangle: a window is told it is
//! visible, `enter` and full-rate callbacks, when its place comes onto the output, at an
//! arrangement; it stays told while the motion draws it, and is told it is hidden only at the
//! refresh where its output's motion ends, if its place is then off the output. A window that
//! only passes through the view is drawn and called back, never told. So each window gets at most
//! one such change per operation, never one per frame.
//!
//! What follows what is drawn, hit tests, the pointer's focus and MCP's `windows`, reads an
//! output's motion now, or at the time its last frame sampled if that is later
//! (`OutputState::motion_read_at`): never a motion that frame drew past. Once the refresh that
//! sampled a motion's end has run, they read the output at rest, as that frame shows it, though
//! the clock has not reached that end.
//!
//! A window shown on no output is hidden: it is told `suspended`, its content updates are
//! discarded, and its frame callbacks go out at most once a second, through one deadline armed
//! only while such a window waits for one. A window the layout refused to open is treated the
//! same way, so that its client never waits for ever. A minimised window is hidden too, but gets
//! no frame callback at all until it comes back: its client asked to disappear
//! ([ADR-0168](../../../../docs/adr/0168-yuna-minimises-a-window-out-of-the-layout-silent-back-in-its-place.md)).
//!
//! A window's popups go with it: drawn just above it, at its rectangle and alpha, called back,
//! reported presented or discarded, and entering or leaving outputs with its own surfaces.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::ops::Range;
use std::time::Duration;

use rustc_hash::FxHashMap;
use smithay::backend::renderer::utils::RendererSurfaceStateUserData;
use smithay::desktop::utils::with_surfaces_surface_tree;
use smithay::wayland::compositor::{
    SurfaceAttributes, SurfaceData, TraversalAction, with_surface_tree_downward,
};
use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_surface::WlSurface;
use yuna_layout::Placed;
use yuna_motion::{Change, Drawn, Frame};
use yuna_output::{Aim, Ask, RefreshAt, later};
use yuna_types::{FrameId, OutputId, Rect, WindowId};
use yuna_wayland::Display;

use crate::clock::Deadline;
use crate::command::refusal;
use crate::drawing::flights::{NOT_DRAWN, Refreshed};
use crate::output::OutputState;
use crate::presentation::TakenFeedback;
use crate::rest::{DrawCause, Source, Wake};
use crate::shell::Told;
use crate::state::State;
use crate::xwayland::ShownMenus;

/// The shortest time between two frame callbacks of a hidden window.
pub const HIDDEN_FRAME_INTERVAL: Duration = Duration::from_secs(1);

impl State {
    /// Marks the layout changed: every output arranges it again at its next refresh, a change of
    /// the layout among its causes. The changes made until then combine ([`Change::and`]): one
    /// that must show at once on some outputs ends their motions at that arrangement, however
    /// many animated changes come with it.
    pub(crate) fn mark_layout_changed(&mut self, change: Change) {
        self.mark_layout_dirty(change, Some(DrawCause::LayoutChange));
    }

    /// Marks the layout changed by a window its first buffer opened, as
    /// [`State::mark_layout_changed`] does, but with no cause: the frame that first shows the
    /// window has its client's commit for cause, which the arrangement notes on that frame's
    /// output alone ([`Toplevel::opening`](crate::shell::Toplevel)).
    pub(crate) fn mark_window_opened(&mut self, change: Change) {
        self.mark_layout_dirty(change, None);
    }

    fn mark_layout_dirty(&mut self, change: Change, cause: Option<DrawCause>) {
        self.layout_dirty = true;
        self.events.focus_may_have_moved();
        self.layout_change = std::mem::take(&mut self.layout_change).and(change);
        let ids: Vec<OutputId> = self.outputs.iter().map(|o| o.id).collect();
        for id in ids {
            if let Some(index) = self.output_index(id) {
                let output = &mut self.outputs[index];
                output.content_pending = true;
                if let Some(cause) = cause {
                    output.draw_causes.note(cause);
                }
            }
            self.arm_refresh(id);
        }
    }

    /// Arms `output`'s next refresh for something new to draw, `cause`: under VRR, unpaced, and
    /// sooner than a refresh armed already for nothing new.
    pub(crate) fn schedule_refresh_for_content(&mut self, output: OutputId, cause: DrawCause) {
        if let Some(index) = self.output_index(output) {
            self.outputs[index].content_pending = true;
        }
        self.schedule_refresh(output, cause);
    }

    /// Notes `cause` among the causes of `output`'s next frame (`rest.rs`), whose refresh is
    /// armed already.
    pub(crate) fn note_draw_cause(&mut self, output: OutputId, cause: DrawCause) {
        if let Some(index) = self.output_index(output) {
            self.outputs[index].draw_causes.note(cause);
        }
    }

    /// Arms `output`'s next refresh for `cause`, which is among the next frame's causes: see
    /// [`State::arm_refresh`].
    pub(crate) fn schedule_refresh(&mut self, output: OutputId, cause: DrawCause) {
        self.note_draw_cause(output, cause);
        self.arm_refresh(output);
    }

    /// Arms `output`'s next refresh, unless it is armed already: at once when the output is idle,
    /// else at the boundary it aims at minus its lead. See the module's documentation. Under VRR,
    /// a refresh armed for nothing new is paced; something new that comes before it arms it
    /// again, sooner. A refresh armed when none was takes a new [`FrameId`]; aimed again, it
    /// keeps it. Its causes are noted apart: a commit that brought nothing new arms the refresh
    /// that calls its client back, but is no cause of what that frame shows. While the output's
    /// last frame is in flight, the refresh is only noted wanted: it is armed when that one ends.
    pub(crate) fn arm_refresh(&mut self, output: OutputId) {
        self.arm_refresh_from(output, self.clock.now(), false);
    }

    /// Arms `output`'s next refresh, unless it is armed already, for captures alone, with nothing to
    /// draw on the output itself: it runs at the refresh it aims at, not its lead before, and shows
    /// nothing there, so it moves no other's. Whatever else arms one before has it as if this one were
    /// not, and takes the captures.
    pub(crate) fn arm_late_refresh(&mut self, output: OutputId) {
        self.arm_refresh_from(output, self.clock.now(), true);
    }

    /// Arms `output`'s next refresh as [`State::arm_refresh`] would have at `now`, or just before:
    /// one that waited for a frame is due when it would have been had the loop learned that frame's
    /// end at once, though it learned it later.
    fn arm_refresh_from(&mut self, output: OutputId, now: Duration, late: bool) {
        let deadline = Deadline::Refresh(output);
        let Some(index) = self.output_index(output) else {
            return;
        };
        self.look_at_unwatched_frames();
        if self.must_wait_to_draw(index) {
            self.outputs[index].want_refresh(now, late);
            return;
        }
        let output = &mut self.outputs[index];
        let paced = !output.content_pending || output.content_misses >= 2;
        // At a fixed rate nothing is paced: a refresh armed stands, as before VRR.
        let variable = output.screen.timing().is_variable();
        let armed = self.clock.is_armed(deadline);
        let stands = if output.armed_late {
            late
        } else {
            !variable || paced || output.armed_for_content
        };
        if armed && stands {
            return;
        }
        // While its motion runs, a frame is ready no sooner than just after the time its last
        // frame sampled, so that it samples a later refresh and the motion never steps back:
        // that frame, if drawn at once and faster than predicted, showed before the refresh it
        // sampled (ADR-0054). At rest, the frame is the arrangement whatever the time it
        // samples: a client's frames keep the soonest refresh they can reach.
        let samples_after = if output.in_motion {
            output.sampled_at.saturating_add(Duration::from_nanos(1))
        } else {
            Duration::ZERO
        };
        let timing = output.screen.timing();
        let aim = if late {
            // One a refresh at most: after the last one that was late, too.
            let mut last = later(output.last_refresh, output.last_late);
            if variable {
                // A panel at rest counts fewer refreshes: they take none of its numbers.
                last = RefreshAt {
                    at: output.last_refresh.at.max(output.last_late.at),
                    seq: output.last_refresh.seq,
                };
            }
            let refresh = timing.reachable(now, last, true);
            Aim {
                at: refresh.at,
                at_once: false,
                refresh,
                sample_at: refresh.at,
            }
        } else {
            let ask = Ask {
                now,
                last: output.last_refresh,
                paced,
                samples_after,
            };
            output.drawings.aim(timing, ask)
        };
        if armed && !output.armed_late && output.armed.at <= aim.at {
            // The refresh armed for nothing new comes first already: it draws the new content.
            output.armed_for_content = !paced;
            return;
        }
        if armed && output.armed_late {
            // The clock keeps the earlier of two times, and this one may be later.
            self.clock.disarm(deadline);
        }
        output.armed_for_content = !paced;
        output.armed_late = late;
        output.armed = aim;
        // A refresh armed anew is a new frame; one aimed again keeps its id (ADR-0155).
        if !armed {
            output.frame_armed_at = now;
            let frame = self.outputs.take_frame_id();
            self.outputs[index].frame = frame;
        }
        self.clock.arm(deadline, aim.at);
    }

    /// Arms `output`'s next refresh if one was wanted while it waited for a frame, which ended at
    /// `ended`.
    pub(crate) fn arm_refresh_if_wanted(&mut self, output: OutputId, ended: Duration) {
        if let Some(index) = self.output_index(output)
            && let Some(wanted) = self.outputs[index].refresh_wanted.take()
        {
            self.arm_refresh_from(output, wanted.since.max(ended), wanted.late);
        }
    }

    /// What a commit in the toplevel of `root` arms, `surfaces` those it applied: its output's next refresh
    /// when the window is shown; when no output shows it, its content update is discarded and
    /// its frame callbacks wait for the hidden windows' deadline. While the layout waits to be
    /// arranged, every output is armed already, and the arrangement decides for mapped windows.
    pub(crate) fn schedule_for_commit(&mut self, root: &WlSurface, surfaces: &[WlSurface]) {
        let Some(toplevel) = self.toplevels.get(&root.id()) else {
            self.schedule_for_popup_of_layer(root, surfaces);
            return;
        };
        let (mapped, shown_on, unseen) = (
            toplevel.window.is_some(),
            toplevel.shown_on,
            toplevel.is_unseen(),
        );
        if let Some(output) = shown_on {
            // A subsurface committed for the first time enters its window's output, even when
            // the layout waits: an arrangement that keeps the window there sends no `enter`.
            for surface in surfaces {
                self.surface_enters(output, &yuna_wayland::ObjectId::from_raw(surface.id()));
            }
        }
        // A commit is a cause of the frame that shows it only when it brought something new.
        let content = std::mem::take(&mut self.committed_content);
        let cause = DrawCause::Commit(self.committing_client);
        if mapped && self.layout_dirty && !self.outputs.is_empty() {
            // The arrangement arms every output; the commit is among its own output's causes. With
            // no output, it arms none: a hidden window waits below.
            if let Some(output) = shown_on
                && content
            {
                self.note_draw_cause(output, cause);
            }
            return;
        }
        if let Some(output) = shown_on {
            if content {
                self.schedule_refresh_for_content(output, cause);
            } else {
                self.arm_refresh(output);
            }
        } else if unseen {
            self.discard_feedback_of_window(root);
            if self.window_waits_for_frame(root) && !self.is_minimised(root) {
                self.hidden_window_waits(root);
            }
        }
    }

    /// As [`State::schedule_for_commit`], for a popup of the layer surface `root`. While the session is
    /// locked it shows nowhere, and is called back as a hidden window.
    fn schedule_for_popup_of_layer(&mut self, root: &WlSurface, surfaces: &[WlSurface]) {
        let id = yuna_wayland::ObjectId::from_raw(root.id());
        let Some((output, _)) = self.layer_shell.shown_at(&id) else {
            return;
        };
        for surface in surfaces {
            self.surface_enters(output, &yuna_wayland::ObjectId::from_raw(surface.id()));
        }
        let content = std::mem::take(&mut self.committed_content);
        if self.is_locked() {
            self.discard_feedback_of_window(root);
            self.arm_hidden_frames();
        } else if content {
            let cause = DrawCause::Commit(self.committing_client);
            self.schedule_refresh_for_content(output, cause);
        } else {
            self.arm_refresh(output);
        }
    }

    /// Whether the toplevel of `root` is a minimised window: hidden, it gets no frame callbacks
    /// at all, not even at the hidden windows' rate, until it comes back
    /// ([ADR-0168](../../../../docs/adr/0168-yuna-minimises-a-window-out-of-the-layout-silent-back-in-its-place.md)).
    pub(crate) fn is_minimised(&self, root: &WlSurface) -> bool {
        self.toplevels
            .get(&root.id())
            .and_then(|toplevel| toplevel.window)
            .is_some_and(|window| self.layout.is_minimised(window))
    }

    /// The toplevel of `root` has just been hidden by an arrangement, or refused by the layout or
    /// a cap on windows (`State::map`): if it waits for frame callbacks, it counts among the
    /// hidden windows waiting, unless it is minimised, which waits for nothing. A refusal may come
    /// outside any commit: an X11 window whose surface committed before Yuna read its serial
    /// opens when the serial pairs them
    /// (`xwayland/windows.rs`). Nothing else would then send its callbacks, and Xwayland, which
    /// waits for them, would never draw it again.
    pub(crate) fn hidden_window_may_wait(&mut self, root: &WlSurface) {
        if self.is_minimised(root) {
            self.hidden_window_stops_waiting(root);
            return;
        }
        // One waiting already has its deadline armed: its trees need no walk again.
        let waiting = self
            .toplevels
            .get(&root.id())
            .is_none_or(|toplevel| toplevel.hidden_wait.is_some());
        if !waiting && self.window_waits_for_frame(root) {
            self.hidden_window_waits(root);
        }
    }

    /// The toplevel of `root`, which no output shows, waits for frame callbacks: it counts among
    /// the hidden windows waiting ([`HiddenFrames`]), due a [`HIDDEN_FRAME_INTERVAL`] after its
    /// last ones, unless it counts already; the hidden windows' deadline is armed for it, unless
    /// armed sooner already. One window's commit costs no walk of every window, which thousands
    /// of refused windows committing would make quadratic.
    fn hidden_window_waits(&mut self, root: &WlSurface) {
        let now = self.clock.now();
        let Some(toplevel) = self.toplevels.get_mut(&root.id()) else {
            return;
        };
        if toplevel.hidden_wait.is_some() {
            return;
        }
        let due = hidden_frame_due(toplevel.last_frame_sent, now);
        toplevel.hidden_wait = Some(self.hidden_frames.add(due, root.clone()));
        self.clock.arm(Deadline::HiddenFrames, due);
    }

    /// The toplevel of `root` no longer counts among the hidden windows waiting for frame
    /// callbacks: an output shows it, it is neither mapped nor refused any more, or it is gone.
    pub(crate) fn hidden_window_stops_waiting(&mut self, root: &WlSurface) {
        let wait = self
            .toplevels
            .get_mut(&root.id())
            .and_then(|toplevel| toplevel.hidden_wait.take());
        if let Some(wait) = wait {
            self.hidden_frames.remove(wait);
        }
    }

    /// Arms the hidden windows' deadline for an X11 menu no output shows, whose surface was last
    /// called back at `last_frame_sent`: at its due time, unless armed sooner already.
    pub(crate) fn arm_hidden_frame(&mut self, last_frame_sent: Option<Duration>) {
        let due = hidden_frame_due(last_frame_sent, self.clock.now());
        self.clock.arm(Deadline::HiddenFrames, due);
    }

    /// What the rest auditor names a wake of the clock's timer for `deadline`: an output's
    /// refresh and presentation by the output's seat.
    pub(crate) fn wake_for(&self, deadline: Deadline) -> Wake {
        let of_output = |source: Source, output: OutputId| match self.output_index(output) {
            Some(index) => Wake::of_seat(source, self.outputs[index].seat),
            None => Wake::of(source),
        };
        match deadline {
            Deadline::Refresh(output) => of_output(Source::ClockRefresh, output),
            Deadline::ShowAgain(output) => of_output(Source::ClockRefresh, output),
            Deadline::Presentation(output) => of_output(Source::ClockPresentation, output),
            Deadline::HiddenFrames => Wake::of(Source::ClockHiddenFrames),
            Deadline::Again => Wake::of(Source::ClockRefresh),
            Deadline::X11Answers => Wake::of(Source::ClockX11Answers),
            Deadline::Drags => Wake::of(Source::ClockDrags),
            Deadline::Cursors => Wake::of(Source::ClockCursors),
            Deadline::Refusals => Wake::of_seat(Source::ClockRefusals, self.seat_id()),
            Deadline::X11Manager(seat) => Wake::of_seat(Source::ClockX11Manager, seat),
        }
    }

    /// Runs a deadline that came due.
    pub(crate) fn fire(&mut self, deadline: Deadline) {
        match deadline {
            Deadline::Refresh(output) => self.refresh(output),
            Deadline::ShowAgain(output) => self.show_again(output),
            Deadline::Presentation(output) => self.hear_screen(output),
            Deadline::HiddenFrames => self.send_hidden_frames(),
            Deadline::X11Answers => self.x11_answers_due(),
            Deadline::Drags => self.drags_due(),
            Deadline::Cursors => self.cursors_due(),
            Deadline::Refusals => self.tell_refusals(),
            // Yuna's state holds no manager: the compositor gives it its turn (`Compositor::fire`).
            Deadline::X11Manager(_) => {}
            Deadline::Again => self.try_again(),
        }
        self.recover_from_a_loss();
    }

    /// An output's refresh. See the module's documentation.
    fn refresh(&mut self, output: OutputId) {
        if let Some(index) = self.output_index(output) {
            if self.must_wait_to_draw(index) {
                // Armed by the arrangement of the refresh before, whose frame was not given yet.
                let now = self.clock.now();
                let output = &mut self.outputs[index];
                output.want_refresh(now, output.armed_late);
                return;
            }
            // This is the refresh wanted.
            self.outputs[index].refresh_wanted = None;
        }
        // Read first: an arrangement that changes the layout arms every output, this one too, its
        // deadline taken already, and would overwrite what this refresh was armed with.
        let running = self
            .output_index(output)
            .map(|index| Running::take(&mut self.outputs[index]));
        if self.layout_dirty {
            self.arrange();
            self.place_captures();
        }
        let (Some(running), Some(index)) = (running, self.output_index(output)) else {
            return;
        };
        // Taken out while the refresh reads the state.
        let mut lists = std::mem::take(&mut self.drawing.frame_lists);
        self.motion
            .frame_into(output, running.sample_at, &mut lists.drawn);
        self.draw_and_present(index, &mut lists, running);
        self.drawing.frame_lists = lists;
        let Some(index) = self.output_index(output) else {
            return;
        };
        // The last frame drawn: a failed drawing counts for none.
        let held = self.outputs[index].sampled_at;
        if self.motion.end(output, held).is_some() {
            // The next boundary has a frame of its own, whether this one drew, found nothing
            // changed or failed: a motion never stops short of its end. Once its time is over, one
            // that failed is drawn again later, as any other: a GPU that keeps failing would else be
            // asked at each boundary for ever.
            self.outputs[index].in_motion = true;
            let runs = self.motion.end(output, self.clock.now()).is_some();
            if runs || !self.is_failing(index) {
                self.schedule_refresh_for_content(output, DrawCause::Motion);
            }
        } else if std::mem::take(&mut self.outputs[index].in_motion) {
            self.tell_motion_ended(output, held);
        }
    }

    /// Draws output `index`'s frame, the one of `lists` as the motion gives it, if anything on it is
    /// damaged; calls back the surfaces it shows or tells they are visible; and takes their
    /// presentation feedback. The refresh ends with its frame (`flights.rs`).
    fn draw_and_present(&mut self, index: usize, lists: &mut FrameLists, running: Running) {
        let output_id = self.outputs[index].id;
        // What waited is drawn now, or found unchanged.
        self.outputs[index].content_pending = false;
        let output_rect = self.outputs[index].rect;
        lists.show(&output_rect, &self.outputs[index].told);
        if self.is_locked() {
            lists.show_none();
        }
        let of_the_lock = self.lock_surface_on(output_id);
        let shown = lists.shown.as_slice();
        let covered = !self.layer_shell.is_empty() && self.outputs[index].stack(shown).covered;
        let covered_before = std::mem::replace(&mut self.outputs[index].covered, covered);
        let menus = self.x11_shown_menus(&self.outputs[index]);
        // What this frame shows; a cause noted from here on is the next frame's.
        let causes = self.outputs[index].draw_causes.take();
        let (inputs, commits) = self.take_recorded(index);
        // From here, so that a frame's time includes the copy or import of its clients' buffers.
        let began = self.clock.real_now();
        let drawing = self.draw_output(index, (shown, &menus));
        let drew = matches!(drawing, Ok(Some(_)));
        if drew && let Some(hook) = &mut self.drawing.draw_hook {
            hook(&mut self.clock);
        }
        let on_the_loop = self.clock.real_now().saturating_sub(began);
        // Readers follow the last frame given to the renderer. After a failed drawing, the
        // image holds none until the next.
        if drawing.is_ok() {
            std::mem::swap(&mut self.outputs[index].drawn, &mut lists.drawn.windows);
            self.outputs[index].drawn_on = output_rect;
            self.outputs[index].sampled_at = running.sample_at;
        }
        let now = self.clock.now();
        for &window in &lists.called_back {
            if let Some(root) = self.root_of(window) {
                self.send_frames(&root, now);
            }
        }
        for lone in &menus.lone {
            let sent = send_frame_callbacks(&lone.surface, now);
            if sent > 0 {
                self.counters.frame_callbacks += sent;
                self.x11_menu_called_back(&lone.surface, now);
            }
        }
        for layer_surface in self.shown_layer_surfaces_on(index) {
            self.send_layer_surface_frames(&layer_surface, now);
        }
        if let Some(surface) = &of_the_lock {
            self.counters.frame_callbacks += send_frame_callbacks(surface, now);
        }
        if covered && !covered_before {
            // Those it hides may wait for a callback, or for news of an image, asked while they
            // showed.
            for (surface, _) in self.covered_layer_surfaces() {
                self.discard_feedback_of_tree(&surface);
            }
            self.arm_hidden_frames();
        }
        let misses = &mut self.outputs[index].content_misses;
        *misses = match (drew, running.for_content) {
            (true, _) => 0,
            (false, true) => misses.saturating_add(1),
            (false, false) => *misses,
        };
        if drawing.is_ok() {
            // Those it will hold the pixels of: a capture asked from here on is another's, unless
            // nothing changes meanwhile.
            self.have_captures_wait_for_cursor(index);
            self.claim_captures(output_id, drew, running.frame);
            self.draw_for_captures(index, running.frame);
        }
        let refreshed = Refreshed {
            running,
            causes,
            inputs,
            commits,
            elements: shown.len(),
            began,
            on_the_loop,
            feedback: self.take_feedback(index, shown, &menus, of_the_lock.as_ref()),
            lock: self.session_lock.number(),
        };
        match drawing {
            Ok(Some(given)) => self.frame_given(index, refreshed, given),
            Ok(None) => {
                let output = &self.outputs[index];
                // While a motion runs, a VRR panel is shown the same frame again, so that it
                // refreshes where this refresh is counted and keeps the motion's pace: shown
                // nothing, it would show the next frame sooner than a shortest refresh after this
                // one, and after a few such refreshes insert its own below its range. So is any screen
                // whose refresh a client asked about: it alone knows when the frame before showed.
                let paces = output.in_motion && output.screen.timing().is_variable();
                if paces || refreshed.feedback.is_some() {
                    self.show_unchanged(index, refreshed);
                } else {
                    self.need_not_draw_again(index);
                    let aimed = refreshed.running.aimed;
                    self.end_refresh(index, refreshed, None, aimed);
                }
            }
            Err(error) => {
                let crowded = self.too_many_frames_out();
                let output = &mut self.outputs[index];
                // The next one drawn has the causes of both.
                output.draw_causes.put_back(refreshed.causes.clone());
                if crowded {
                    output.want_refresh(now, false);
                }
                let waits_for_a_frame = output.flight.is_some() || crowded;
                self.log_failed_drawing(index, &error);
                self.fail_refresh(index, refreshed, None, NOT_DRAWN);
                if !waits_for_a_frame {
                    self.draw_again_later(index);
                }
            }
        }
    }

    /// The inputs and commits output `index`'s seat recorded since its frame before, which the next
    /// one shows (`frame_record.rs`).
    fn take_recorded(&mut self, index: usize) -> (Range<u64>, Range<u64>) {
        let output = &mut self.outputs[index];
        let (inputs_end, commits_end) = self
            .serving
            .seat
            .as_ref()
            .map_or((output.inputs_from, output.commits_from), |seat| {
                (seat.record.next_input(), seat.record.next_commit())
            });
        (
            std::mem::replace(&mut output.inputs_from, inputs_end)..inputs_end,
            std::mem::replace(&mut output.commits_from, commits_end)..commits_end,
        )
    }

    /// Takes the presentation feedback of what output `index` shows, `shown`, the X11 menus `menus` and
    /// the lock surface `of_the_lock`; none when nobody asked any.
    fn take_feedback(
        &mut self,
        index: usize,
        shown: &[Drawn],
        menus: &ShownMenus,
        of_the_lock: Option<&WlSurface>,
    ) -> Option<TakenFeedback> {
        if self.presentation.is_idle() {
            return None;
        }
        // Lent out, while the rest of the state says what is shown.
        let mut presentation = std::mem::take(&mut self.presentation);
        let mut taken = Vec::new();
        let mut take = |tree: &WlSurface| {
            with_surfaces_surface_tree(tree, |surface, _| {
                let surface = yuna_wayland::ObjectId::from_raw(surface.id());
                let asked = presentation.take(&surface);
                if !asked.is_empty() {
                    taken.push((surface, asked));
                }
            });
        };
        for root in shown.iter().filter_map(|drawn| self.root_of(drawn.window)) {
            self.for_each_window_tree(&root, &mut take);
        }
        for lone in &menus.lone {
            take(&lone.surface);
        }
        for layer_surface in self.shown_layer_surfaces_on(index) {
            self.for_each_window_tree(&layer_surface, &mut take);
        }
        if let Some(surface) = of_the_lock {
            take(surface);
        }
        self.presentation = presentation;
        let display = || Display::from_wayland(self.display_handle.clone());
        (!taken.is_empty()).then(|| TakenFeedback::new(display(), taken))
    }

    /// Tells the clients of the surfaces of `tree` that their content updates were not shown.
    pub(crate) fn discard_feedback_of_tree(&mut self, tree: &WlSurface) {
        if self.presentation.is_idle() {
            return;
        }
        let mut never_shown = Vec::new();
        with_surfaces_surface_tree(tree, |surface, _| {
            let surface = yuna_wayland::ObjectId::from_raw(surface.id());
            never_shown.extend(self.presentation.take(&surface));
        });
        self.discard_feedback(never_shown);
    }

    /// As [`State::discard_feedback_of_tree`], for every tree of the window of `root`.
    pub(crate) fn discard_feedback_of_window(&mut self, root: &WlSurface) {
        if self.presentation.is_idle() {
            return;
        }
        for tree in self.window_trees(root) {
            self.discard_feedback_of_tree(&tree);
        }
    }

    /// Logs that output `index`'s frame could not be drawn, or shown, for `error`, at most a line a
    /// [`FAILED_DRAWINGS_LOG_PERIOD`].
    pub(crate) fn log_failed_drawing(&mut self, index: usize, error: &dyn fmt::Display) {
        let now = self.clock.now();
        let output = &mut self.outputs[index];
        if let Some(not_logged) = output.failed_drawings.failed(now) {
            tracing::warn!(
                %error,
                output = output.id.0,
                failed_since_last_line = not_logged,
                "a frame could not be drawn"
            );
        }
    }

    fn root_of(&self, window: WindowId) -> Option<WlSurface> {
        self.windows
            .get(&window)
            .and_then(|id| self.toplevels.get(id))
            .map(|toplevel| toplevel.wl_surface().clone())
    }

    /// Sends the frame callbacks the layer surface `root` and its popups wait for, stamped `now`.
    fn send_layer_surface_frames(&mut self, root: &WlSurface, now: Duration) {
        let mut sent = 0;
        self.for_each_window_tree(root, |tree| sent += send_frame_callbacks(tree, now));
        if sent > 0 {
            self.counters.frame_callbacks += sent;
            self.layer_shell_called_back(root, now);
        }
    }

    /// Sends the frame callbacks the surfaces of the toplevel of `root` wait for, stamped `now`.
    pub(crate) fn send_frames(&mut self, root: &WlSurface, now: Duration) {
        let mut sent = 0;
        self.for_each_window_tree(root, |tree| sent += send_frame_callbacks(tree, now));
        if sent > 0 {
            self.counters.frame_callbacks += sent;
            if let Some(toplevel) = self.toplevels.get_mut(&root.id()) {
                toplevel.last_frame_sent = Some(now);
            }
        }
    }

    /// Arranges every output, turns what moved into motion, tells each window its size and
    /// states, and moves each between shown and hidden. While the session is locked, all are hidden
    /// and none moves. First, the X11 windows' limits follow their seat's outputs, if those changed: the
    /// windows are then sized once, by the limits they keep.
    pub(crate) fn arrange(&mut self) {
        self.x11_limits_follow_outputs();
        self.layout_dirty = false;
        let mut change = std::mem::take(&mut self.layout_change);
        let is_locked = self.is_locked();
        if is_locked {
            change = Change::Instant;
        }
        let now = self.clock.now();
        self.motion.update(&self.layout, now, change);
        for output in &mut self.outputs {
            let placed = self.layout.arrange(output.id).unwrap_or_else(|error| {
                tracing::warn!(error = %refusal(error), output = output.id.0, "the layout has no such output");
                Vec::new()
            });
            let before = std::mem::replace(&mut output.placed, placed);
            self.events.arranged(output.id, &before, &output.placed);
            output.told = if is_locked {
                Vec::new()
            } else {
                self.motion.told_visible(output.id, now)
            };
            output.in_motion = self.motion.end(output.id, now).is_some();
            self.layer_shell
                .set_covered(output.id, output.is_to_be_covered());
        }
        self.dismiss_popups_under_fullscreen();
        self.tell_windows();
        self.focus_keyboard();
        self.clear_urgency_of_focused();
        self.arm_hidden_frames();
        // Windows may have moved to another output, with other colours.
        self.update_preferred_descriptions();
    }

    /// Arranges at once a seat left without any output, which no refresh would: its windows are told that
    /// they are hidden, neither the pointer nor the keyboard stays on one, and the captures that waited
    /// for the arrangement fail.
    pub(crate) fn arrange_without_outputs(&mut self) {
        if self.layout_dirty && self.outputs.is_empty() && self.serving.seat.is_some() {
            self.arrange();
            self.fail_captures_without_output();
        }
    }

    /// The refresh where `output`'s motion ended, its last frame sampled at `at`: the windows it
    /// told while it moved are told what their places say now, once, and its seat's pointer, if
    /// on it, is put on what is under it now that windows stopped, as hit tests read the output
    /// from then on, at rest
    /// ([ADR-0054](../../../../docs/adr/0054-motion-sampled-at-presentation-drawn-apart-from-told.md)).
    fn tell_motion_ended(&mut self, output: OutputId, at: Duration) {
        let Some(index) = self.output_index(output) else {
            return;
        };
        self.outputs[index].told = self.motion.told_visible(output, at);
        self.tell_windows();
        self.arm_hidden_frames();
        self.update_preferred_descriptions();
        if self.pointer_output() == Some(output) {
            self.refresh_pointer_focus();
        }
    }

    /// Tells each window its size and states, and moves each between shown and hidden, as each
    /// output's `told` says: a window told it is visible there enters it and is told its place's
    /// size and states; any other is hidden: told `suspended`, it leaves its output and its
    /// content updates are discarded.
    fn tell_windows(&mut self) {
        // Each window's states, read in one walk of the layout: asking the layout window by
        // window costs a search of each one's workspace, the square of a busy workspace's windows.
        let states: FxHashMap<WindowId, LayoutStates> = self
            .layout
            .window_states()
            .into_iter()
            .map(|(window, info)| {
                let states = LayoutStates {
                    fullscreen: info.fullscreen || info.fake_fullscreen,
                    full_width: info.full_width,
                    minimised: info.minimised,
                };
                (window, states)
            })
            .collect();
        let mut told: FxHashMap<WindowId, (OutputId, Option<Placed>)> = FxHashMap::default();
        let mut placed_anywhere: FxHashMap<WindowId, Placed> = FxHashMap::default();
        for output in &self.outputs {
            let places: FxHashMap<WindowId, Placed> = output
                .placed
                .iter()
                .map(|placed| (placed.window, *placed))
                .collect();
            for &window in &output.told {
                told.insert(window, (output.id, places.get(&window).copied()));
            }
            placed_anywhere.extend(places);
        }
        let mut windows: Vec<(WindowId, WlSurface)> = self
            .windows
            .keys()
            .filter_map(|&window| self.root_of(window).map(|root| (window, root)))
            .collect();
        // In the order they opened, so that a test reads configures in a stable order.
        windows.sort_by_key(|(window, _)| *window);
        self.counters.windows_looked_at_for_hidden_frames += windows.len() as u64;
        for (window, root) in windows {
            let opening = self
                .toplevels
                .get_mut(&root.id())
                .and_then(|toplevel| toplevel.opening.take());
            let layout_states = states.get(&window).copied().unwrap_or_default();
            match told.get(&window) {
                Some(&(output, placed)) => {
                    // Its first buffer is a cause of this output's frame alone, not of every
                    // output's, as the change of the layout would be.
                    if let Some(opening) = opening {
                        self.note_draw_cause(output, opening);
                    }
                    // The output calls it back from now on.
                    self.hidden_window_stops_waiting(&root);
                    // The output, and with it its scale, before the configure: the client then
                    // draws the buffer that acknowledges it at the right scale.
                    self.move_to_output(&root, Some(output));
                    let told = match placed {
                        Some(placed) => Told {
                            size: Some(placed.configure),
                            corner: Some((placed.rect.x, placed.rect.y)),
                            fullscreen: placed.fullscreen,
                            full_width: layout_states.full_width,
                            activated: placed.activated,
                            hidden: false,
                            minimised: false,
                        },
                        // Still drawn while it slides out of view, no longer arranged: visible
                        // until the motion ends, at the size and place it has.
                        None => Told {
                            size: None,
                            corner: None,
                            fullscreen: layout_states.fullscreen,
                            full_width: layout_states.full_width,
                            activated: false,
                            hidden: false,
                            minimised: false,
                        },
                    };
                    self.tell(&root, told);
                }
                None => {
                    // Hidden where it is: an X11 window keeps its place in X11, and a hidden
                    // fullscreen game its emulated mode's (ADR-0069). A window placed somewhere,
                    // scrolled out of view, has its state in its place.
                    let placed = placed_anywhere.get(&window);
                    let told = Told {
                        size: placed.map(|placed| placed.configure),
                        corner: None,
                        fullscreen: placed
                            .map_or(layout_states.fullscreen, |placed| placed.fullscreen),
                        full_width: layout_states.full_width,
                        activated: false,
                        hidden: true,
                        minimised: layout_states.minimised,
                    };
                    self.tell(&root, told);
                    self.move_to_output(&root, None);
                    self.discard_feedback_of_window(&root);
                    self.hidden_window_may_wait(&root);
                }
            }
        }
        // Xwayland finds the window under the pointer through X11's stacking.
        self.restack_x11_windows();
        self.popups_follow();
    }

    /// Records the output a toplevel is shown on, and sends its surfaces `wl_surface.enter` and
    /// `leave` when it changes, and the new output's scale (`scale.rs`).
    fn move_to_output(&mut self, root: &WlSurface, output: Option<OutputId>) {
        let Some(toplevel) = self.toplevels.get_mut(&root.id()) else {
            return;
        };
        let before = std::mem::replace(&mut toplevel.shown_on, output);
        if before == output {
            return;
        }
        // At an arrangement, or where a motion ends.
        if let Some(window) = toplevel.window {
            self.events.window_moved(window);
        }
        if let Some(before) = before {
            self.leave_output(root, before);
        }
        if let Some(output) = output
            && self.output_index(output).is_some()
        {
            for tree in self.window_trees(root) {
                self.tree_enters(output, &tree);
                self.tell_preferred_scale(&tree, output);
            }
        }
    }

    /// Sends `wl_surface.leave` for `output` to every surface of the toplevel of `root` and of
    /// its popups.
    pub(crate) fn leave_output(&mut self, root: &WlSurface, output: OutputId) {
        for tree in self.window_trees(root) {
            self.tree_leaves(output, &tree);
        }
    }

    /// Every surface of `tree` shows on `output`.
    pub(crate) fn tree_enters(&mut self, output: OutputId, tree: &WlSurface) {
        with_surfaces_surface_tree(tree, |surface, _| {
            self.surface_enters(output, &yuna_wayland::ObjectId::from_raw(surface.id()));
        });
    }

    /// No surface of `tree` shows on `output` any more.
    pub(crate) fn tree_leaves(&mut self, output: OutputId, tree: &WlSurface) {
        with_surfaces_surface_tree(tree, |surface, _| {
            self.surface_leaves(output, &yuna_wayland::ObjectId::from_raw(surface.id()));
        });
    }

    /// The trees of [`State::for_each_window_tree`], to change the state as they are gone through.
    fn window_trees(&self, root: &WlSurface) -> Vec<WlSurface> {
        let mut trees = Vec::new();
        self.for_each_window_tree(root, |tree| trees.push(tree.clone()));
        trees
    }

    /// Gives the seat's keyboard to the layer surface that takes it, else to the window the seat
    /// focuses, or to the topmost popup of a grab on it; and puts the seat's pointer on what is under it now
    /// that windows moved, unless they move on its output: then its focus waits for the next
    /// pointer event or the motion's end (ADR-0054). It runs at each arrangement, at a refresh
    /// boundary, and at once when a layer surface takes the keyboard or lets it go. Only here does
    /// a keyboard change window: the seat's rules move it between it and its popups, and a click moves
    /// the seat's focus, which the next arrangement follows.
    pub(crate) fn focus_keyboard(&mut self) {
        let seat = self.seat_id();
        let focused = self.layout.focused(seat);
        let window = focused.and_then(|window| self.root_of(window));
        self.give_keyboard_back_to(window);
        if !self.pointer_in_motion() {
            self.refresh_pointer_focus();
        }
    }

    /// Gives the seat's keyboard to the toplevel surface `window`, as [`State::give_keyboard_to`]
    /// does, unless a layer surface takes it, or the session is locked: a lock surface has it then,
    /// or nothing.
    pub(crate) fn give_keyboard_back_to(&mut self, window: Option<WlSurface>) {
        let focus = if self.is_locked() {
            self.lock_keyboard_focus()
        } else {
            self.layer_shell_keyboard_focus().or(window)
        };
        self.give_keyboard_to(focus);
    }

    /// Asks that the seat's keyboard be on the toplevel surface `window`, or on the topmost popup of a
    /// grab on it. A window whose surface is gone is never given it, whoever asks. Every change of
    /// the window that has the keyboard goes through here.
    pub(crate) fn give_keyboard_to(&mut self, window: Option<WlSurface>) {
        let window = window.filter(Resource::is_alive);
        self.set_keyboard(window.as_ref());
    }

    /// Arms the hidden windows' deadline at the earliest time a hidden window waiting
    /// ([`HiddenFrames`]), or an X11 menu no output shows, may next get its frame callbacks;
    /// disarms it when none waits. A window the layout refused counts as hidden, so that its
    /// client does not wait for ever. No window is looked at: an arrangement counts the windows it
    /// hides that wait as it tells them (`tell_windows`), so that thousands of refused windows
    /// cost it nothing.
    pub(crate) fn arm_hidden_frames(&mut self) {
        let now = self.clock.now();
        let menus = self
            .x11_unseen_menus()
            .into_iter()
            .filter(|(surface, _)| waits_for_frame(surface))
            .map(|(_, last)| hidden_frame_due(last, now));
        let layers = self.covered_layer_surfaces().into_iter();
        let layers = layers
            .filter(|(surface, _)| self.window_waits_for_frame(surface))
            .map(|(_, last)| hidden_frame_due(last, now));
        let due = menus
            .chain(layers)
            .chain(self.hidden_frames.earliest())
            .chain(self.drawing.unshown_frames.earliest())
            .min();
        self.clock.disarm(Deadline::HiddenFrames);
        if let Some(at) = due {
            self.clock.arm(Deadline::HiddenFrames, at);
        }
    }

    /// The hidden windows' deadline: each hidden window waiting whose last callbacks are a second
    /// old gets the frame callbacks it waits for, taken from [`HiddenFrames`] alone, never by a
    /// walk of every window. Its second starts again even if it had none to get, so that this
    /// deadline is never armed twice at one time.
    fn send_hidden_frames(&mut self) {
        let now = self.clock.now();
        for root in self.hidden_frames.take_due(now) {
            if let Some(toplevel) = self.toplevels.get_mut(&root.id()) {
                toplevel.hidden_wait = None;
            }
            self.send_frames(&root, now);
            if let Some(toplevel) = self.toplevels.get_mut(&root.id()) {
                toplevel.last_frame_sent = Some(now);
            }
        }
        let menus: Vec<WlSurface> = self
            .x11_unseen_menus()
            .into_iter()
            .filter(|(_, last)| hidden_frame_due(*last, now) <= now)
            .map(|(surface, _)| surface)
            .collect();
        for menu in menus {
            let sent = send_frame_callbacks(&menu, now);
            self.counters.frame_callbacks += sent;
            self.x11_menu_called_back(&menu, now);
        }
        for (surface, last) in self.covered_layer_surfaces() {
            if hidden_frame_due(last, now) <= now {
                self.send_layer_surface_frames(&surface, now);
            }
        }
        for surface in self.drawing.unshown_frames.take_due(now) {
            self.counters.frame_callbacks += send_frame_callbacks(&surface, now);
        }
        self.arm_hidden_frames();
    }

    /// `surface`, which is no window's and which no output shows, may wait for frame callbacks: they
    /// come [`HIDDEN_FRAME_INTERVAL`] later. So a locker that waits for them before it hears that its
    /// output went, or that its lock is over, never waits for ever; nor does the program of an X11
    /// window that Yuna never shows, past a cap, which Xwayland paces by them.
    pub(crate) fn unshown_surface_waits(&mut self, surface: &WlSurface) {
        let id = surface.id();
        if self.drawing.unshown_frames.waits.contains_key(&id) || !waits_for_frame(surface) {
            return;
        }
        let due = self.clock.now().saturating_add(HIDDEN_FRAME_INTERVAL);
        let UnshownFrames { frames, waits } = &mut self.drawing.unshown_frames;
        waits.insert(id, frames.add(due, surface.clone()));
        self.clock.arm(Deadline::HiddenFrames, due);
    }

    /// `surface` is gone, or an output may show it from now on.
    pub(crate) fn unshown_surface_stops_waiting(&mut self, surface: &WlSurface) {
        let UnshownFrames { frames, waits } = &mut self.drawing.unshown_frames;
        if let Some(wait) = waits.remove(&surface.id()) {
            frames.remove(wait);
        }
    }
}

/// The surfaces that are no window's, that no output shows and that wait for frame callbacks: the lock's, once
/// their output went, and those of X11 windows that Yuna never shows. Each counts once, until they are sent or it goes: a client makes as many as it likes, and none costs a walk
/// of the others.
#[derive(Debug, Default)]
pub(crate) struct UnshownFrames {
    frames: HiddenFrames,
    waits: HashMap<ObjectId, HiddenWait>,
}

impl UnshownFrames {
    fn earliest(&self) -> Option<Duration> {
        self.frames.earliest()
    }

    fn take_due(&mut self, now: Duration) -> Vec<WlSurface> {
        let due = self.frames.take_due(now);
        for surface in &due {
            self.waits.remove(&surface.id());
        }
        due
    }
}

/// The hidden windows waiting for frame callbacks, ordered by when their callbacks are due: a
/// window no output shows, hidden by an arrangement or refused, counts here from the commit that
/// asks one, or the arrangement that hides it waiting, until its callbacks are sent, an output
/// shows it, it is minimised, it is neither mapped nor refused any more, or it goes
/// ([`Toplevel::hidden_wait`](crate::shell::Toplevel)). The hidden windows' deadline takes the
/// windows due from here rather than walking every window: the caps on windows bound those in the
/// layout, not those refused, which are as many as their clients make. A window is its toplevel's
/// surface; the unit tests give a number.
#[derive(Debug)]
pub(crate) struct HiddenFrames<Window = WlSurface> {
    /// Each window waiting, by where it waits.
    waiting: BTreeMap<HiddenWait, Window>,
    /// The order the next window to wait takes.
    next_order: u64,
}

/// Where a window waits among [`HiddenFrames`]: when its callbacks are due, then the order it
/// came in, which tells apart windows due at the same time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct HiddenWait {
    due: Duration,
    order: u64,
}

impl<Window> Default for HiddenFrames<Window> {
    fn default() -> Self {
        HiddenFrames {
            waiting: BTreeMap::new(),
            next_order: 0,
        }
    }
}

impl<Window> HiddenFrames<Window> {
    /// `window` waits for callbacks due at `due`: where it waits.
    fn add(&mut self, due: Duration, window: Window) -> HiddenWait {
        let wait = HiddenWait {
            due,
            order: self.next_order,
        };
        self.next_order += 1;
        self.waiting.insert(wait, window);
        wait
    }

    /// The window that waits at `wait` waits no longer.
    fn remove(&mut self, wait: HiddenWait) {
        self.waiting.remove(&wait);
    }

    /// When the first window's callbacks are due; none when none waits.
    fn earliest(&self) -> Option<Duration> {
        self.waiting.keys().next().map(|wait| wait.due)
    }

    /// Takes the windows whose callbacks are due at `now`, the earliest first.
    fn take_due(&mut self, now: Duration) -> Vec<Window> {
        let after_now = HiddenWait {
            due: now.saturating_add(Duration::from_nanos(1)),
            order: 0,
        };
        let later = self.waiting.split_off(&after_now);
        std::mem::replace(&mut self.waiting, later)
            .into_values()
            .collect()
    }

    /// Whether it holds exactly the windows that wait at `waits`, for tests
    /// (`State::check_windows`).
    pub(crate) fn holds(&self, waits: impl Iterator<Item = HiddenWait>) -> bool {
        let mut held: Vec<HiddenWait> = waits.collect();
        held.sort_unstable();
        held.iter().eq(self.waiting.keys())
    }
}

/// The lists a refresh fills, kept from one to the next so that a frame allocates none.
#[derive(Debug, Default)]
pub(crate) struct FrameLists {
    /// What the output draws, as the motion gives it.
    drawn: Frame,
    /// The windows of `drawn` that show on the output, bottom to top.
    shown: Vec<Drawn>,
    /// The windows the output calls back at its refresh, at full rate: those its frame shows,
    /// bottom to top, then those it tells they are visible that the frame does not show yet
    /// ([ADR-0054](../../../../docs/adr/0054-motion-sampled-at-presentation-drawn-apart-from-told.md)).
    called_back: Vec<WindowId>,
    /// The windows of `shown`, in increasing order.
    on_frame: Vec<WindowId>,
}

impl FrameLists {
    /// Nothing of the layout shows, nor is called back: the session is locked.
    fn show_none(&mut self) {
        self.drawn.windows.clear();
        self.shown.clear();
        self.on_frame.clear();
        self.called_back.clear();
    }

    /// Fills the other lists from `drawn`, for an output at `rect` that tells the windows `told`
    /// they are visible.
    fn show(&mut self, rect: &Rect, told: &[WindowId]) {
        let shown = self.drawn.windows.iter().filter(|w| w.rect.overlaps(rect));
        self.shown.clear();
        self.shown.extend(shown);
        self.on_frame.clear();
        self.on_frame
            .extend(self.shown.iter().map(|drawn| drawn.window));
        self.called_back.clone_from(&self.on_frame);
        self.on_frame.sort_unstable();
        let not_on_frame = |window: &&WindowId| self.on_frame.binary_search(window).is_err();
        self.called_back.extend(told.iter().filter(not_on_frame));
    }
}

/// What a refresh that runs was armed with, taken from its output when its deadline fires.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Running {
    pub frame: FrameId,
    /// When it was first armed.
    pub armed: Duration,
    /// Its deadline, as last aimed.
    pub ran: Duration,
    pub aimed: RefreshAt,
    /// The time its frame samples the output's motion at.
    pub sample_at: Duration,
    /// Whether it was armed at once, the output being idle.
    pub at_once: bool,
    /// Whether it was armed for something new, unpaced.
    for_content: bool,
    /// Whether it ran for captures alone ([`State::arm_late_refresh`]).
    pub late: bool,
}

impl Running {
    /// What `output`'s refresh was armed with, which no longer waits for something new.
    fn take(output: &mut OutputState) -> Running {
        Running {
            frame: output.frame,
            armed: output.frame_armed_at,
            ran: output.armed.at,
            aimed: output.armed.refresh,
            sample_at: output.armed.sample_at,
            at_once: output.armed.at_once,
            for_content: std::mem::take(&mut output.armed_for_content),
            late: std::mem::take(&mut output.armed_late),
        }
    }
}

/// How often an output whose frames keep failing to draw logs it again, on Yuna's clock.
pub const FAILED_DRAWINGS_LOG_PERIOD: Duration = Duration::from_secs(10);

/// What is logged of an output's frames that fail to draw: the first failure of a run, then at
/// most one line a [`FAILED_DRAWINGS_LOG_PERIOD`], which counts the failures not logged since,
/// and the run's end. A renderer that keeps failing so writes a line every 10 s, not one a frame.
#[derive(Debug, Default)]
pub(crate) struct FailedDrawings {
    /// When the run's last line was logged; `None` outside a run.
    logged_at: Option<Duration>,
    /// The failures since that line.
    not_logged: u64,
    /// The run's failures.
    run: u64,
}

impl FailedDrawings {
    /// A frame failed to draw at `now`: `Some` with the failures not logged since the last line
    /// if this one is logged, `None` if it is only counted.
    pub(crate) fn failed(&mut self, now: Duration) -> Option<u64> {
        self.run = self.run.saturating_add(1);
        let due = self
            .logged_at
            .is_none_or(|logged_at| now.saturating_sub(logged_at) >= FAILED_DRAWINGS_LOG_PERIOD);
        if !due {
            self.not_logged = self.not_logged.saturating_add(1);
            return None;
        }
        self.logged_at = Some(now);
        Some(std::mem::take(&mut self.not_logged))
    }

    /// A frame was drawn, or found unchanged: `Some` with the run's failures if a run of them
    /// ends.
    pub(crate) fn drew(&mut self) -> Option<u64> {
        self.logged_at?;
        let run = self.run;
        *self = FailedDrawings::default();
        Some(run)
    }
}

/// When a hidden window whose last frame callbacks went out at `last` may get its next ones.
fn hidden_frame_due(last: Option<Duration>, now: Duration) -> Duration {
    last.map_or(now, |last| {
        last.saturating_add(HIDDEN_FRAME_INTERVAL).max(now)
    })
}

impl State {
    /// Runs `visit` on each surface whose tree makes the window, or the layer surface, `root`:
    /// its own, its popups', and, for an X11 window, its menus' (`xwayland/menus.rs`). They are
    /// drawn, called back, told presented and enter outputs together.
    pub(crate) fn for_each_window_tree(&self, root: &WlSurface, mut visit: impl FnMut(&WlSurface)) {
        self.for_each_window_surface(root, &mut visit);
        self.x11_menus_with(root).for_each(visit);
    }

    /// Whether any drawn surface of the window of `root` waits for a frame callback.
    pub(crate) fn window_waits_for_frame(&self, root: &WlSurface) -> bool {
        let mut waits = false;
        self.for_each_window_tree(root, |tree| waits |= waits_for_frame(tree));
        waits
    }
}

/// Whether any drawn surface of `tree` waits for a frame callback.
pub(crate) fn waits_for_frame(tree: &WlSurface) -> bool {
    let mut waits = false;
    for_each_drawn_surface(tree, |attributes| {
        waits |= !attributes.frame_callbacks.is_empty()
    });
    waits
}

/// Sends every frame callback the drawn surfaces of `tree` wait for, with `time` in milliseconds
/// as `wl_callback.done` carries it, and returns how many were sent.
fn send_frame_callbacks(tree: &WlSurface, time: Duration) -> u64 {
    // wl_callback's time is milliseconds in 32 bits, which wrap, as Wayland intends.
    let millis = time.as_millis() as u32;
    let mut sent = 0;
    for_each_drawn_surface(tree, |attributes| {
        for callback in attributes.frame_callbacks.drain(..) {
            callback.done(millis);
            sent += 1;
        }
    });
    sent
}

/// Runs `f` on the current state of each surface that has a buffer, in the surface tree `tree`.
/// A surface without one is not drawn, nor are the surfaces under it: their frame callbacks wait,
/// as Smithay's own helpers have them wait.
fn for_each_drawn_surface(tree: &WlSurface, mut f: impl FnMut(&mut SurfaceAttributes)) {
    // The walk holds each surface's state while it visits it: the callbacks read the state
    // they are given, never through `with_states` again, which would wait for itself.
    with_surface_tree_downward(
        tree,
        (),
        |_, states, ()| {
            if is_drawn(states) {
                TraversalAction::DoChildren(())
            } else {
                TraversalAction::SkipChildren
            }
        },
        |_, states, ()| {
            if is_drawn(states) {
                f(states.cached_state.get::<SurfaceAttributes>().current());
            }
        },
        |_, _, ()| true,
    );
}

/// Whether a surface has something to draw: a buffer, its size known.
fn is_drawn(states: &SurfaceData) -> bool {
    states
        .data_map
        .get::<RendererSurfaceStateUserData>()
        .and_then(|state| state.lock().ok().map(|state| state.view().is_some()))
        .unwrap_or(false)
}

/// What the arrangement tells a window of the layout's states, read once for all windows.
#[derive(Debug, Default, Clone, Copy)]
struct LayoutStates {
    /// It is fullscreen, or fake fullscreen.
    fullscreen: bool,
    /// Its column is full width, or it is maximised.
    full_width: bool,
    /// It is minimised (ADR-0168).
    minimised: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);
    const PERIOD_240_HZ: Duration = Duration::from_nanos(4_166_666);

    /// A renderer that fails at each of 4,803 refreshes of 240 Hz, just over 20 s, logs three
    /// lines, the first failure and one each 10 s, then one when it draws again; the next
    /// failure begins a new run, logged at once.
    #[test]
    fn a_run_of_failed_drawings_logs_a_line_a_period_and_its_end() {
        let mut failures = FailedDrawings::default();
        let mut logged = Vec::new();
        for refresh in 0..4803 {
            let now = PERIOD_240_HZ * refresh;
            if let Some(not_logged) = failures.failed(now) {
                logged.push((refresh, not_logged));
            }
        }
        assert_eq!(logged, vec![(0, 0), (2401, 2400), (4802, 2400)]);
        assert_eq!(failures.drew(), Some(4803));
        assert_eq!(failures.drew(), None);
        assert_eq!(failures.failed(30 * 1000 * MS), Some(0));
    }

    #[test]
    fn hidden_windows_are_taken_once_due_the_earliest_first() {
        let mut hidden = HiddenFrames::default();
        let t = Duration::from_secs(100);
        let late = hidden.add(t + 2 * MS, "late");
        hidden.add(t, "first");
        hidden.add(t, "second, due at the same time");
        hidden.add(t + MS, "next");
        assert_eq!(hidden.earliest(), Some(t));
        assert_eq!(hidden.take_due(t - MS), Vec::<&str>::new());
        assert_eq!(
            hidden.take_due(t + MS),
            vec!["first", "second, due at the same time", "next"]
        );
        assert_eq!(hidden.earliest(), Some(t + 2 * MS));
        hidden.remove(late);
        assert_eq!(hidden.earliest(), None);
        assert_eq!(
            hidden.take_due(t + Duration::from_secs(10)),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn the_hidden_windows_held_are_those_that_hold_a_wait() {
        let mut hidden = HiddenFrames::default();
        let t = Duration::from_secs(100);
        let a = hidden.add(t, 1);
        let b = hidden.add(t, 2);
        assert!(hidden.holds([b, a].into_iter()));
        assert!(!hidden.holds([a].into_iter()));
        hidden.remove(a);
        assert!(hidden.holds([b].into_iter()));
    }
}
