//! The outputs as the compositor holds them: the mode each is given, its place, its Wayland global,
//! what it is drawn into, and the screen that shows its frames
//! ([the rules](../../../docs/rules/outputs.md)). What a screen promises, and when it refreshes, is
//! `yuna_output`'s; which screens they are is chosen once, as the compositor starts (`compositor.rs`).

use std::collections::BTreeSet;
use std::fmt;
use std::ops::{Deref, DerefMut};
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use wayland_server::backend::GlobalId;
use wayland_server::protocol::wl_surface::WlSurface;
use yuna_ipc::Refusal;
use yuna_layout::{OutputConfig, Placed};
use yuna_motion::{Change, Drawn};
use yuna_output::{
    Aim, Backend, Drawings, Identity, InvalidMode, Mode, RefreshAt, Refused, Screen,
};
use yuna_types::{EPSILON, FrameId, OutputId, Point, Rect, SeatId, WindowId};

use crate::Error;
use crate::clock::Deadline;
use crate::colour::Record;
use crate::command::refusal;
use crate::compositor::OutputDescription;
use crate::drawing::at_pointer::DrawnAtPointer;
use crate::drawing::capture::Failure;
use crate::drawing::flights::Flight;
use crate::drawing::frames::FailedDrawings;
use crate::drawing::render::Target;
use crate::monitors::MonitorSettings;
use crate::output_objects::{OutputName, OutputPlace};
use crate::session_lock::LockNumber;
use crate::shell::id_of;
use crate::showing::{HeldFeedback, ToShow};
use crate::state::State;
use yuna_colour::description::{Monitor, PG32UCDM, sdr_description};

/// An output's size, refresh rate and scale, checked by [`OutputMode::new`]; the least
/// rate of its VRR range, if it runs under VRR ([`OutputMode::with_vrr`]); and the monitor
/// whose HDR colours it announces, if any ([`OutputMode::with_hdr`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutputMode {
    screen: Mode,
    scale: yuna_types::Scale,
    hdr: Option<Monitor>,
}

/// Why an output's mode was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidOutput(pub String);

impl fmt::Display for InvalidOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for InvalidOutput {}

impl From<InvalidMode> for InvalidOutput {
    fn from(InvalidMode(why): InvalidMode) -> InvalidOutput {
        InvalidOutput(why)
    }
}

impl OutputMode {
    /// A mode of `width` × `height` physical pixels, refreshed `rate` times a second, at
    /// `scale` physical pixels per logical unit, taken at its nearest 120th
    /// ([`yuna_types::Scale::nearest`]): 1.33 is taken as 160/120, and the mode reports the scale
    /// taken. Refused unless both sides are positive, the rate between 1 and 1,000 Hz and the
    /// scale between 0.25 and 8. The renderer's own limit on sizes is checked when the output is
    /// created.
    pub fn new(
        width: u32,
        height: u32,
        rate: f64,
        scale: f64,
    ) -> Result<OutputMode, InvalidOutput> {
        let screen = Mode::new(width, height, rate)?;
        let Some(taken) = yuna_types::Scale::nearest(scale) else {
            return Err(InvalidOutput(format!(
                "a scale of {scale} is outside 0.25–8"
            )));
        };
        Ok(OutputMode {
            screen,
            scale: taken,
            hdr: None,
        })
    }

    /// The same mode under VRR, over `min_rate` to its rate, in Hz
    /// ([ADR-0046](../../../docs/adr/0046-emulated-vrr-amdgpus-rule-checked-on-the-monitor.md)).
    /// Refused unless its rate is at least twice `min_rate`: a narrower range takes a path of
    /// amdgpu's that Yuna does not emulate.
    pub fn with_vrr(self, min_rate: f64) -> Result<OutputMode, InvalidOutput> {
        Ok(OutputMode {
            screen: self.screen.with_vrr(min_rate)?,
            ..self
        })
    }

    /// A monitor's, driven at `screen`.
    pub(crate) fn of_monitor(screen: Mode, scale: yuna_types::Scale) -> OutputMode {
        OutputMode {
            screen,
            scale,
            hdr: None,
        }
    }

    /// The same, its screen driven at `screen`.
    pub(crate) fn at(self, screen: Mode) -> OutputMode {
        OutputMode { screen, ..self }
    }

    /// What its screen is driven at.
    pub(crate) fn screen(&self) -> Mode {
        self.screen
    }

    /// The least rate of its VRR range, in millihertz; none at a fixed rate.
    pub fn vrr_min_millihertz(&self) -> Option<u32> {
        self.screen.vrr_min_millihertz()
    }

    /// The same mode, announcing `monitor`'s HDR colours
    /// ([ADR-0048](../../../docs/adr/0048-hdr-virtual-outputs-pq-announced-drawn-at-stage-5.md)).
    pub fn with_hdr(self, monitor: Monitor) -> OutputMode {
        OutputMode {
            hdr: Some(monitor),
            ..self
        }
    }

    /// The monitor whose HDR colours it announces; none for an SDR output.
    pub fn hdr(&self) -> Option<Monitor> {
        self.hdr
    }

    /// Its width in physical pixels.
    pub fn width(&self) -> u32 {
        self.screen.width()
    }

    /// Its height in physical pixels.
    pub fn height(&self) -> u32 {
        self.screen.height()
    }

    /// Its refresh rate in millihertz, as Wayland gives it.
    pub fn refresh_millihertz(&self) -> u32 {
        self.screen.refresh_millihertz()
    }

    /// Its refresh rate in Hz.
    pub fn rate(&self) -> f64 {
        self.screen.rate()
    }

    /// The least rate of its VRR range, in Hz; none at a fixed rate.
    pub fn vrr_min(&self) -> Option<f64> {
        self.screen.vrr_min()
    }

    /// Its scale: physical pixels per logical unit, in 120ths.
    pub fn scale(&self) -> yuna_types::Scale {
        self.scale
    }

    /// The time between two refresh boundaries, to the nanosecond below.
    pub fn period(&self) -> Duration {
        self.screen.period()
    }
}

impl FromStr for OutputMode {
    type Err = InvalidOutput;

    /// Reads `WIDTHxHEIGHT@RATE,SCALE[,vrr=MIN][,hdr]` (ADR-0049): the two optional items in
    /// either order, each once. `hdr` announces the owner's monitor, a PG32UCDM. The mode is
    /// checked by [`OutputMode::new`] and [`OutputMode::with_vrr`]; the error says what is
    /// wrong, and leaves the text and the option's name to its caller.
    fn from_str(text: &str) -> Result<OutputMode, InvalidOutput> {
        let malformed = || {
            InvalidOutput(
                "expected WIDTHxHEIGHT@RATE,SCALE[,vrr=MIN][,hdr], such as 1920x1080@60,1"
                    .to_owned(),
            )
        };
        let (size, rest) = text.split_once('@').ok_or_else(malformed)?;
        let (width, height) = size.split_once('x').ok_or_else(malformed)?;
        let mut items = rest.split(',');
        let (Some(rate), Some(scale)) = (items.next(), items.next()) else {
            return Err(malformed());
        };
        let width: u32 = width.parse().map_err(|_| malformed())?;
        let height: u32 = height.parse().map_err(|_| malformed())?;
        let rate: f64 = rate.parse().map_err(|_| malformed())?;
        let scale: f64 = scale.parse().map_err(|_| malformed())?;
        let mut mode = OutputMode::new(width, height, rate, scale)?;
        let mut vrr_min = None;
        let mut hdr = false;
        for item in items {
            if item == "hdr" {
                if hdr {
                    return Err(InvalidOutput("hdr is given twice".to_owned()));
                }
                hdr = true;
            } else if let Some(min) = item.strip_prefix("vrr=") {
                if vrr_min.is_some() {
                    return Err(InvalidOutput("vrr is given twice".to_owned()));
                }
                let min: f64 = min
                    .parse()
                    .map_err(|_| InvalidOutput(format!("vrr={min} is not a rate in Hz")))?;
                vrr_min = Some(min);
            } else {
                return Err(InvalidOutput(format!(
                    "unknown item {item:?}: expected vrr=MIN or hdr"
                )));
            }
        }
        if let Some(min) = vrr_min {
            mode = mode.with_vrr(min)?;
        }
        if hdr {
            mode = mode.with_hdr(PG32UCDM);
        }
        Ok(mode)
    }
}

impl Default for OutputMode {
    /// 3840 × 2160 at 240 Hz and scale 1.5: an agent's output (ADR-0015, ADR-0022).
    fn default() -> OutputMode {
        OutputMode {
            screen: Mode::new(3840, 2160, 240.0).expect("240 Hz is within the bounds"),
            scale: yuna_types::Scale::from_120ths(180).expect("1.5 is within the bounds"),
            hdr: None,
        }
    }
}

/// The outputs, in the order they were created, read as a slice; what opens their screens; and what
/// numbers them and their frames.
#[derive(Debug)]
pub(crate) struct Outputs {
    list: Vec<OutputState>,
    pub backend: Box<dyn Backend>,
    /// What the user asks of the monitors, in the user's order, each connector once.
    pub monitors: Vec<MonitorSettings>,
    /// Who the monitors were at the last look.
    plugged: Vec<Identity>,
    /// How many times in a row the monitors were looked at again, none being lit (`monitors.rs`).
    pub looks: u32,
    next_id: u64,
    next_frame: u64,
    /// The mode `Command::AddOutput` takes each value it leaves out from: `OutputMode::default()`,
    /// or `yuna mcp --output`'s, which MCP's `seat create` takes too (`command.rs`).
    pub default_mode: OutputMode,
}

impl Outputs {
    /// None yet, numbered from `first_id`, their screens opened by `backend`.
    pub(crate) fn new(backend: Box<dyn Backend>, first_id: u64) -> Outputs {
        Outputs {
            list: Vec::new(),
            backend,
            monitors: Vec::new(),
            plugged: Vec::new(),
            looks: 0,
            next_id: first_id,
            next_frame: 1,
            default_mode: OutputMode::default(),
        }
    }

    /// Gives the backend what wakes the loop for its screens' news.
    pub(crate) fn wake_by(&mut self, wake: Box<dyn Fn() + Send>) {
        self.backend.start(wake);
    }

    /// The monitors plugged in, the first of each name.
    pub(crate) fn monitors_plugged(&mut self) -> Vec<yuna_output::Monitor> {
        let mut plugged: Vec<yuna_output::Monitor> = Vec::new();
        for monitor in self.backend.monitors() {
            let name = &monitor.identity.name;
            if !plugged.iter().any(|known| known.identity.name == *name) {
                plugged.push(monitor);
            }
        }
        plugged
    }

    /// Whether a monitor left since it was last asked; `plugged` are those there now.
    pub(crate) fn has_one_left(&mut self, plugged: Vec<yuna_output::Monitor>) -> bool {
        let plugged = plugged.into_iter().map(|monitor| monitor.identity);
        let before = std::mem::replace(&mut self.plugged, plugged.collect());
        before.iter().any(|who| !self.plugged.contains(who))
    }

    /// What the user asks of the monitor of connector `name`: nothing, by default.
    pub(crate) fn settings_of(&self, name: &str) -> MonitorSettings {
        let found = self.monitors.get(self.place_in_settings(name));
        found.cloned().unwrap_or_default()
    }

    /// Where the user names connector `name`, those that are not named after the others.
    pub(crate) fn place_in_settings(&self, name: &str) -> usize {
        let mut named = self.monitors.iter();
        let place = named.position(|settings| settings.name == name);
        place.unwrap_or(self.monitors.len())
    }

    /// The id the next output added gets: ids increase and are never reused. An output takes it
    /// ([`Outputs::take_id`]) once the layout holds it, so that one refused spends none.
    fn next_id(&self) -> OutputId {
        OutputId(self.next_id)
    }

    fn take_id(&mut self) {
        self.next_id += 1;
    }

    /// The id of a frame armed anew (`frame_record.rs`): ids increase and are never reused.
    pub(crate) fn take_frame_id(&mut self) -> FrameId {
        let id = FrameId(self.next_frame);
        self.next_frame += 1;
        id
    }
}

impl Deref for Outputs {
    type Target = [OutputState];

    fn deref(&self) -> &[OutputState] {
        &self.list
    }
}

impl DerefMut for Outputs {
    fn deref_mut(&mut self) -> &mut [OutputState] {
        &mut self.list
    }
}

impl<'a> IntoIterator for &'a Outputs {
    type Item = &'a OutputState;
    type IntoIter = std::slice::Iter<'a, OutputState>;

    fn into_iter(self) -> Self::IntoIter {
        self.list.iter()
    }
}

impl<'a> IntoIterator for &'a mut Outputs {
    type Item = &'a mut OutputState;
    type IntoIter = std::slice::IterMut<'a, OutputState>;

    fn into_iter(self) -> Self::IntoIter {
        self.list.iter_mut()
    }
}

/// An output as the compositor holds it.
#[derive(Debug)]
pub(crate) struct OutputState {
    pub id: OutputId,
    /// The seat it belongs to, whose workspaces it shows.
    pub seat: SeatId,
    /// Its name, which clients and agents are told.
    pub name: String,
    /// Its `wl_output` global.
    pub global: GlobalId,
    pub mode: OutputMode,
    /// Its place in the layout's logical coordinates.
    pub rect: Rect,
    /// What it is drawn into, at its physical size, by the session's renderer.
    pub target: Target,
    /// How many frames were drawn on it: a capture session's later frame waits for new content
    /// only while this is what it was at the session's last frame.
    pub drawn_frames: u64,
    /// The colours it announces (`colour/`), new when its HDR is turned on or off.
    pub colour: Arc<Record>,
    /// What shows its frames, and says when it refreshes.
    pub screen: Box<dyn Screen>,
    /// The mode it had or was to have, when the display took less (`monitors.rs`).
    pub slowed_from: Option<Mode>,
    /// When the frame of its armed refresh is drawn, the refresh it is drawn for, and the time its
    /// motion is sampled at: while its motion runs, later than `sampled_at`
    /// ([ADR-0054](../../../docs/adr/0054-motion-sampled-at-presentation-drawn-apart-from-told.md)).
    pub armed: Aim,
    /// The time its last frame sampled its motion at, the frame its buffer holds: that of its
    /// last refresh whose drawing did not fail; zero before its first.
    pub sampled_at: Duration,
    /// Whether something new waits to be drawn: a commit with a buffer or damage, or a change of
    /// the layout. Under VRR, a refresh with nothing new is paced; one with something is not.
    pub content_pending: bool,
    /// Whether the armed refresh was armed for something new, unpaced.
    pub armed_for_content: bool,
    /// Whether the armed refresh is for captures alone ([`State::arm_late_refresh`]).
    pub armed_late: bool,
    /// How many refreshes in a row were armed for something new and drew nothing, its buffers
    /// all outside the output: from two, refreshes are paced again, so that a client that
    /// keeps doing so never loops.
    pub content_misses: u32,
    /// Its frames that failed to draw, so that a renderer that keeps failing logs a few lines.
    pub failed_drawings: FailedDrawings,
    /// The same of its captures' copies, whose run never ends: one part may fail while another is
    /// copied, and clients choose the parts.
    pub failed_copies: FailedDrawings,
    /// How it is drawn again after a frame that failed (`recovery.rs`).
    pub tries: crate::drawing::recovery::Tries,
    /// The latest refresh a refresh of it aimed at or was presented at; refresh 0, its
    /// creation, at first.
    pub last_refresh: RefreshAt,
    /// The latest refresh that captures alone had of it, at which it showed nothing new: another
    /// frame may show as soon as if there had been none.
    pub last_late: RefreshAt,
    /// The presentation feedback of frames drawn, held until their refresh.
    pub held_feedback: Vec<HeldFeedback>,
    /// The last lock of the session that it showed a frame of (`locking.rs`); none for a new output,
    /// which a locker waits for too.
    pub showed_lock: Option<LockNumber>,
    /// Its recent drawings, from which its lead is predicted.
    pub drawings: Drawings,
    /// The windows it shows, bottom to top, as the layout last arranged them: their places.
    pub placed: Vec<Placed>,
    /// Whether a fullscreen window covered it on its last frame ([`Stack::covered`]), told only
    /// while there are layer surfaces: those under it get their frame callbacks at the hidden
    /// windows' rate, and their commits arm no refresh.
    pub covered: bool,
    /// What its last frame drew, bottom to top, as the motion gave it: what a capture of that
    /// frame cuts.
    pub drawn: Vec<Drawn>,
    /// Its place when that frame was drawn, which `drawn` is told against.
    pub drawn_on: Rect,
    /// The windows it tells they are visible, in increasing order: as the motion said at the
    /// last arrangement, or at the refresh where its motion ended.
    pub told: Vec<WindowId>,
    /// Whether its motion ran at its last arrangement or refresh: the refresh that finds it
    /// ended tells its windows once.
    pub in_motion: bool,
    /// Why its next refresh draws, noted since its last: what the rest auditor counts a frame
    /// drawn by (`rest.rs`).
    pub draw_causes: crate::rest::PendingCauses,
    /// Its frame the GPU draws, if any (`flights.rs`).
    pub flight: Option<Flight>,
    /// What was drawn at the pointer for the captures that ask it (`at_pointer.rs`).
    pub at_pointer: Option<DrawnAtPointer>,
    /// Its frame drawn that its screen, busy, has not taken yet (`showing.rs`).
    pub to_show: Option<ToShow>,
    /// The refresh asked that waits for a frame to end, or to be taken by the screen: armed once it
    /// has.
    pub refresh_wanted: Option<Wanted>,
    /// The frame of its armed refresh, or of its last refresh while none is armed: the id taken
    /// when that refresh was first armed (`frames.rs`).
    pub frame: FrameId,
    /// When that refresh was first armed.
    pub frame_armed_at: Duration,
    /// How many of its frames its seat recorded: its newest's number (`frame_record.rs`).
    pub frames_recorded: u64,
    /// The number of its seat's first input its next frame covers: the seat's next at its last
    /// frame, or at its creation.
    pub inputs_from: u64,
    /// The number of its seat's first commit its next frame covers.
    pub commits_from: u64,
}

/// A frame's windows among its output's layer surfaces.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stack<'a> {
    /// The windows under the `top` layer, back to front.
    pub under_top: &'a [Drawn],
    /// Those over it: the first fullscreen one, a game or a film, and those in front of it.
    pub over_top: &'a [Drawn],
    /// Whether a fullscreen window covers the output: no layer surface under it shows, not even
    /// around a window smaller than the output, or through one that is not opaque, as `xdg-shell`
    /// asks. Those of the `overlay` layer still do.
    pub covered: bool,
}

/// A refresh asked of an output that waits for a frame of its own.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Wanted {
    /// When it was first asked.
    pub since: Duration,
    /// Whether it is for captures alone ([`State::arm_late_refresh`]).
    pub late: bool,
}

impl OutputState {
    /// Notes a refresh asked at `now` that waits for a frame to end, for captures alone if `late`.
    pub(crate) fn want_refresh(&mut self, now: Duration, late: bool) {
        let wanted = self
            .refresh_wanted
            .get_or_insert(Wanted { since: now, late });
        wanted.late &= late;
    }

    /// How `shown`, the windows of a frame of it, back to front, go among its layer surfaces. A
    /// fullscreen window scrolled off it counts for nothing.
    pub(crate) fn stack<'a>(&self, shown: &'a [Drawn]) -> Stack<'a> {
        let is_fullscreen =
            |drawn: &Drawn| drawn.placed.fills_output && drawn.rect.overlaps(&self.rect);
        let first = shown.iter().position(is_fullscreen);
        let (under_top, over_top) = shown.split_at(first.unwrap_or(shown.len()));
        let covered = over_top.iter().any(|drawn| {
            drawn.placed.fills_output && drawn.alpha >= 1.0 && self.is_centred_on(&drawn.rect)
        });
        Stack {
            under_top,
            over_top,
            covered,
        }
    }

    /// Whether a fullscreen window covers it where the layout puts its windows, which a motion may
    /// not have reached yet.
    pub(crate) fn is_to_be_covered(&self) -> bool {
        let mut placed = self.placed.iter();
        placed.any(|placed| placed.fills_output && self.is_centred_on(&placed.rect))
    }

    /// Whether `rect`, a fullscreen window's, is centred on it, and so its tile lies on the whole
    /// output: to half a pixel, as the window's corner is put on a whole one.
    fn is_centred_on(&self, rect: &Rect) -> bool {
        let half_a_pixel = 0.5 / self.mode.scale().get() + EPSILON;
        let (window, output) = (rect.center(), self.rect.center());
        (window.x - output.x).abs() <= half_a_pixel && (window.y - output.y).abs() <= half_a_pixel
    }

    /// The time hit tests, the pointer's focus and MCP's `windows` read its motion at, at `now`:
    /// `now`, or the time its last frame sampled if that is later, so that none reads a motion
    /// that frame drew past. Once it drew a motion's end, they read the output at rest, as it
    /// shows it, though the clock has not reached that end
    /// ([ADR-0054](../../../docs/adr/0054-motion-sampled-at-presentation-drawn-apart-from-told.md)).
    pub fn motion_read_at(&self, now: Duration) -> Duration {
        now.max(self.sampled_at)
    }

    /// It, as [`Compositor::output_descriptions`](crate::Compositor::output_descriptions) and
    /// the events describe it.
    pub fn description(&self) -> OutputDescription {
        OutputDescription {
            id: self.id,
            seat: self.seat,
            name: self.name.clone(),
            mode: self.mode,
            rect: self.rect,
        }
    }
}

impl State {
    /// Creates a virtual output of the seat, as [`State::add_screen`] does. Refused on a display, whose outputs are
    /// its monitors.
    pub(crate) fn add_output(&mut self, mode: OutputMode) -> Result<OutputId, Refusal> {
        if self.outputs.backend.has_monitors() {
            return Err(Refusal::OutputsAreMonitors);
        }
        let id = self.add_screen(mode, |backend, id, now| {
            backend.open(id, mode.screen(), now)
        })?;
        tracing::info!(
            output = id.0,
            width = mode.width(),
            height = mode.height(),
            millihertz = mode.refresh_millihertz(),
            scale = mode.scale().get(),
            "virtual output created"
        );
        Ok(id)
    }

    /// Creates an output of the seat on the screen that `open` opens, to the right of every output, and arms its first
    /// frame. Refused, with nothing created and no id spent, once the seat closed, for a
    /// side beyond the longest the renderer draws, past [`MAX_OUTPUTS`], for a buffer
    /// the renderer cannot make, and for a mode its screen or the layout refuses.
    pub(crate) fn add_screen(
        &mut self,
        mode: OutputMode,
        open: impl FnOnce(&mut dyn Backend, OutputId, Duration) -> Result<Box<dyn Screen>, Refused>,
    ) -> Result<OutputId, Refusal> {
        let seat = self.seat_id();
        if self.seat().is_none() {
            return Err(Refusal::UnknownSeat(seat));
        }
        if self.outputs.len() >= MAX_OUTPUTS {
            return Err(Refusal::TooManyOutputs(MAX_OUTPUTS));
        }
        self.check_renderer_limit(mode)?;
        let target = self.drawing.target(mode).map_err(renderer_failed)?;
        let id = self.outputs.next_id();
        let created_at = self.clock.now();
        let screen = open(&mut *self.outputs.backend, id, created_at).map_err(refused_by_screen)?;
        let right_edge = self
            .outputs
            .iter()
            .map(|o| o.rect.right())
            .fold(0.0, f64::max);
        let config = OutputConfig {
            position: Point {
                x: right_edge,
                y: 0.0,
            },
            physical_width: mode.width(),
            physical_height: mode.height(),
            scale: mode.scale(),
        };
        self.layout
            .add_output(seat, id, config)
            .map_err(|e| Refusal::OutputRefusedByLayout(Box::new(refusal(e))))?;
        // Taken once the layout holds it: an output refused before spends no id.
        self.outputs.take_id();
        self.events.output_added_or_removed(id);
        let rect = self.layout.output_rect(id).map_err(refusal)?;
        let identity = screen.identity();
        let name = OutputName {
            name: identity.name.clone(),
            make: identity.make.clone(),
            model: identity.model.clone(),
        };
        self.output_objects
            .output_added(id, name.clone(), output_place(rect, &mode));
        let global = yuna_wayland::create_output_global::<State>(&self.display_handle, id.0);
        let colour = self.colour.record(
            mode.hdr()
                .map_or_else(sdr_description, |monitor| monitor.hdr_description()),
        );
        // Its first frame covers what its seat recorded from its creation on.
        let (inputs_from, commits_from) = self.seat().map_or((1, 1), |data| {
            (data.record.next_input(), data.record.next_commit())
        });
        let creation = RefreshAt {
            seq: 0,
            at: created_at,
        };
        self.outputs.list.push(OutputState {
            id,
            seat,
            name: name.name,
            global,
            mode,
            rect,
            target,
            drawn_frames: 0,
            flight: None,
            at_pointer: None,
            to_show: None,
            refresh_wanted: None,
            colour,
            screen,
            slowed_from: None,
            armed: Aim {
                at: Duration::ZERO,
                at_once: false,
                refresh: creation,
                sample_at: Duration::ZERO,
            },
            sampled_at: Duration::ZERO,
            content_pending: false,
            armed_for_content: false,
            armed_late: false,
            content_misses: 0,
            failed_drawings: FailedDrawings::default(),
            failed_copies: FailedDrawings::default(),
            tries: crate::drawing::recovery::Tries::default(),
            last_refresh: creation,
            last_late: creation,
            held_feedback: Vec::new(),
            showed_lock: None,
            drawings: Drawings::default(),
            placed: Vec::new(),
            covered: false,
            drawn: Vec::new(),
            drawn_on: Rect::new(0.0, 0.0, 0.0, 0.0),
            told: Vec::new(),
            in_motion: false,
            draw_causes: crate::rest::PendingCauses::default(),
            // Taken when its first refresh is armed, below.
            frame: FrameId(0),
            frame_armed_at: created_at,
            frames_recorded: 0,
            inputs_from,
            commits_from,
        });
        // A new output starts at rest (ADR-0052): nothing else need show at once, and every
        // other output's motion goes on (ADR-0015).
        self.mark_layout_changed(Change::Animated);
        self.note_draw_cause(id, crate::rest::DrawCause::FirstFrame);
        Ok(id)
    }
}

impl State {
    /// Refuses a mode wider or taller than the longest the renderer draws.
    fn check_renderer_limit(&self, mode: OutputMode) -> Result<(), Refusal> {
        let limit = self.drawing.longest_side();
        if mode.width() > limit || mode.height() > limit {
            return Err(Refusal::OutputPastRendererLimit {
                width: mode.width(),
                height: mode.height(),
                limit,
            });
        }
        Ok(())
    }

    /// Gives output `id` another mode, as a monitor set to one, applied whole or not at all
    /// ([ADR-0082](../../../docs/adr/0082-the-requirements-of-stage-2s-core-its-bets-made-rules-or-deferred.md),
    /// item 7). Refused, with nothing changed, for an unknown output, a side beyond the
    /// renderer's limit, a buffer the renderer cannot make, and a mode its screen or the layout refuses
    /// ([`Layout::configure_output`](yuna_layout::Layout::configure_output)); a mode equal to
    /// its own changes nothing. Then, at once:
    ///
    /// - the layout places its windows again, and moves its seat's outputs on its right with
    ///   its right edge;
    /// - a new size gets a new image to be drawn into; after a new size or scale, its next frame is
    ///   drawn whole, and captures wait for it;
    /// - a new rate or VRR range starts its refresh boundaries, or its VRR panel, again, at the
    ///   change or at the refresh already promised a frame if that is later; the first refresh
    ///   after takes the number the old timing's next would have had;
    /// - HDR turned on or off gives it its new colours, and `color-management-v1` tells them;
    /// - `wl_output` and `xdg_output` tell its clients its mode, scale and place, and those of
    ///   the outputs that moved;
    /// - each surface shown on it is told its new scale, before the configure that gives its
    ///   window its size there;
    /// - a new size or scale fails the captures waiting on it, asked of the old one, and tells
    ///   capture sessions its new size.
    ///
    /// Its windows show their new places from its next refresh, which the change arms. An X11
    /// window keeps XWayland's scale, fixed for its life
    /// ([ADR-0068](../../../docs/adr/0068-x11-windows-drawn-by-yuna-through-an-area-filter.md)):
    /// it is placed again in X11 pixels and drawn at the output's new scale over that one.
    pub(crate) fn configure_output(
        &mut self,
        id: OutputId,
        mode: OutputMode,
    ) -> Result<(), Refusal> {
        let index = self.output_index(id).ok_or(Refusal::UnknownOutput(id))?;
        let old = self.outputs[index].mode;
        if mode == old {
            self.outputs[index].slowed_from = None;
            return Ok(());
        }
        if mode.hdr().is_some() && self.outputs.backend.has_monitors() {
            let why = "its monitor is not driven in HDR yet";
            return Err(refused_by_screen(Refused(why.to_owned())));
        }
        self.check_renderer_limit(mode)?;
        let resized = (mode.width(), mode.height()) != (old.width(), old.height());
        let rescaled = mode.scale() != old.scale();
        let retimed = !mode.screen().has_timing_of(&old.screen());
        // Made before anything changes: a renderer that cannot make it refuses the change.
        let target = if resized {
            Some(self.drawing.target(mode).map_err(renderer_failed)?)
        } else {
            None
        };
        self.outputs[index]
            .screen
            .test(mode.screen())
            .map_err(refused_by_screen)?;
        self.layout
            .configure_output(id, mode.width(), mode.height(), mode.scale())
            .map_err(|e| Refusal::OutputRefusedByLayout(Box::new(refusal(e))))?;
        // Nothing is refused from here.
        self.events.output_changed(id);
        let now = self.clock.now();
        let colour = (mode.hdr() != old.hdr()).then(|| {
            self.colour.record(
                mode.hdr()
                    .map_or_else(sdr_description, |monitor| monitor.hdr_description()),
            )
        });
        let output = &mut self.outputs[index];
        output.mode = mode;
        if mode.screen() != old.screen() {
            output.slowed_from = None;
        }
        if let Some(target) = target {
            let old = std::mem::replace(&mut output.target, target);
            self.flight_resized(index, old);
        } else if rescaled {
            output.target.draw_whole();
            self.supersede_flight(index);
        }
        if retimed {
            // The refresh a frame was promised is still presented as promised.
            self.flight_retimed(index);
            // Its refresh armed aimed at a refresh of the old timing; the causes noted for it go
            // with it, the change arming the next.
            self.clock.disarm(Deadline::Refresh(id));
            self.outputs[index].draw_causes.clear();
        }
        if mode.screen() != old.screen() {
            let output = &mut self.outputs[index];
            output
                .screen
                .set_mode(mode.screen(), now, output.last_refresh);
            // Of the old timing.
            output.last_late = output.last_refresh;
        }
        if let Some(colour) = colour {
            self.outputs[index].colour = colour;
            self.tell_output_colours_changed(id);
        }
        let place = output_place(self.outputs[index].rect, &mode);
        // `done` ends what changed, colours included, and is sent even when only they did.
        self.tell_output_changed(id, place);
        self.move_outputs_to_their_places();
        if rescaled {
            self.tell_scale_of(id);
        }
        // After the scale, so that a bar draws once, at the new one.
        if resized || rescaled {
            self.layer_shell_output_configured(id);
            self.lock_output_configured(id);
        }
        if resized || rescaled {
            self.fail_captures(
                id,
                "its output's mode changed: capture it again",
                Failure::ForNow,
            );
        }
        if resized {
            self.update_capture_constraints(id);
        }
        tracing::info!(
            output = id.0,
            width = mode.width(),
            height = mode.height(),
            millihertz = mode.refresh_millihertz(),
            scale = mode.scale().get(),
            "output configured"
        );
        // Its windows, and those of the outputs that moved, start at rest in their new places
        // (ADR-0052); every other output's motion goes on.
        self.mark_layout_changed(Change::Animated);
        self.note_draw_cause(id, crate::rest::DrawCause::OutputChange);
        Ok(())
    }

    /// Gives each output the rectangle the layout has for it, and tells the clients of those
    /// that moved their new place.
    pub(crate) fn move_outputs_to_their_places(&mut self) {
        for index in 0..self.outputs.len() {
            let output = &mut self.outputs[index];
            let (id, mode) = (output.id, output.mode);
            let Ok(rect) = self.layout.output_rect(id) else {
                continue;
            };
            let before = std::mem::replace(&mut output.rect, rect);
            if rect != before {
                self.events.output_changed(id);
            }
            let place = output_place(rect, &mode);
            if place != output_place(before, &mode) {
                self.tell_output_changed(id, place);
            }
        }
    }

    /// Tells every surface of the windows and the layer surfaces shown on output `id`, their popups'
    /// included, and of its lock surface, shown yet or not, the output's scale.
    fn tell_scale_of(&mut self, id: OutputId) {
        let shown: Vec<WlSurface> = self
            .windows
            .all()
            .filter(|toplevel| toplevel.shown_on == Some(id))
            .map(|toplevel| toplevel.wl_surface().clone())
            .collect();
        for root in shown.iter().chain(&self.mapped_layer_surfaces_on(id)) {
            self.for_each_window_tree(root, |tree| self.tell_preferred_scale(tree, id));
        }
        if let Some(surface) = self.lock_surface_made_for(id) {
            self.tell_preferred_scale(&surface, id);
        }
    }

    /// Removes output `id`. Its windows go to another output of its seat, as the layout moves its
    /// workspaces ([`Layout::remove_output`](yuna_layout::Layout::remove_output)). Refused for an
    /// unknown output, and for its seat's last one: a seat keeps one while it lives, so that its
    /// windows have somewhere to show. Refused on a display too, whose outputs are its monitors. See
    /// [`State::drop_output`].
    pub(crate) fn remove_output(&mut self, id: OutputId) -> Result<(), Refusal> {
        let index = self.output_index(id).ok_or(Refusal::UnknownOutput(id))?;
        if self.outputs.backend.has_monitors() {
            return Err(Refusal::OutputsAreMonitors);
        }
        let seat = self.outputs[index].seat;
        if self.layout.outputs(seat).map_or(0, |outputs| outputs.len()) <= 1 {
            return Err(Refusal::LastOutputOfSeat(id));
        }
        self.drop_output(index);
        Ok(())
    }

    /// Removes the output at `index`, its seat's last one included. Its windows' surfaces leave
    /// it now, as do the popups that show there from beside, and enter their new output at the
    /// arrangement. The feedback it holds is discarded, its deadlines disarmed, the captures
    /// waiting on it failed and its capture sessions stopped. Its global is disabled at once and
    /// destroyed [`RETIRED_GLOBAL_LIFETIME`] later.
    pub(crate) fn drop_output(&mut self, index: usize) {
        let id = self.outputs[index].id;
        if let Err(error) = self.layout.remove_output(id) {
            tracing::error!(error = %refusal(error), output = id.0, "the layout has no such output");
        }
        self.events.output_added_or_removed(id);
        let leaving: Vec<WlSurface> = self
            .windows
            .all()
            .filter(|toplevel| toplevel.shown_on == Some(id))
            .map(|toplevel| toplevel.wl_surface().clone())
            .collect();
        for root in leaving {
            self.leave_output(&root, id);
            if let Some(toplevel) = self.windows.get_mut(&id_of(&root)) {
                toplevel.shown_on = None;
                if let Some(window) = toplevel.window {
                    self.events.window_moved(window);
                }
            }
            // Hidden until the arrangement places it again, which never comes once no output is
            // left: it is called back meanwhile as a hidden window.
            self.hidden_window_may_wait(&root);
        }
        self.layer_shell_output_removed(id);
        self.lock_output_removed(id);
        self.clock.disarm(Deadline::Refresh(id));
        self.clock.disarm(Deadline::Presentation(id));
        self.clock.disarm(Deadline::ShowAgain(id));
        self.try_no_more(index);
        self.fail_captures(id, "its output was removed", Failure::OutputGone);
        self.stop_capture_sessions(id);
        self.drawing.output_removed(id);
        let removed = self.outputs.list.remove(index);
        let seat = removed.seat;
        // No frame of it shows any more: the feedback they took is discarded with them.
        drop((removed.held_feedback, removed.to_show));
        match removed.flight {
            Some(flight) => self.keep_flight_aside(flight, removed.target),
            None => self.let_go_of_image(removed.target),
        }
        if let Some(drawn) = removed.at_pointer {
            self.let_go_of_drawn_at_pointer(drawn);
        }
        self.display_handle
            .disable_global::<State>(removed.global.clone());
        // Once no popup can come to it any more, and while it is known which surfaces are on it.
        self.popups_leave_removed(id);
        self.output_objects.output_removed(id);
        self.retired_globals
            .push((self.clock.now(), id, removed.global));
        tracing::info!(output = id.0, "output removed");
        // The outputs left, which take its workspaces, show the change at once (ADR-0052).
        self.mark_layout_changed(Change::InstantFor(BTreeSet::from([seat])));
        self.lock_waits_for_one_output_less();
    }

    /// Every output, in the order they were created.
    pub(crate) fn describe_outputs(&self) -> Vec<OutputDescription> {
        self.outputs.iter().map(OutputState::description).collect()
    }

    /// Destroys the globals of outputs removed at least [`RETIRED_GLOBAL_LIFETIME`]
    /// ago on Yuna's clock, so that on the manual clock they follow the time a test steps. Run
    /// at the end of each round: at rest, a disabled global waits for the next round, which
    /// costs a little memory and no wake-up.
    pub(crate) fn destroy_retired_globals(&mut self) {
        let now = self.clock.now();
        let display_handle = &self.display_handle;
        let output_objects = &mut self.output_objects;
        self.retired_globals.retain(|(retired_at, output, global)| {
            let keep = now.saturating_sub(*retired_at) < RETIRED_GLOBAL_LIFETIME;
            if !keep {
                display_handle.remove_global::<State>(global.clone());
                output_objects.global_destroyed(*output);
            }
            keep
        });
    }
}

/// The most outputs a compositor keeps. Each costs its buffer, 4 bytes a pixel: about 33 MB at
/// 3840 × 2160, but 1 GiB at 16,384 × 16,384, llvmpipe's limit on a side, so that the count
/// alone bounds nothing. The commands of an agent's seat, through MCP or any other way, bound
/// their size as well: a side of [`MAX_OUTPUT_SIDE`](crate::MAX_OUTPUT_SIDE), and the pixels
/// of 16 outputs at 3840 × 2160 for all of them together
/// ([`MAX_OUTPUT_PIXELS`](crate::MAX_OUTPUT_PIXELS)), about 530 MB of buffers. The outputs
/// of `--output`, of the owner's seat's commands and of Yuna's library's methods are bounded by
/// this count and the renderer's limit alone.
pub const MAX_OUTPUTS: usize = 16;

/// The error the library's methods on outputs give for `refusal` (`Compositor::add_output`,
/// `configure_output`, `remove_output`, and `Compositor::new` for `--output`'s), as they gave it
/// before the commands had their refusals: its text the refusal's, an invalid output for a mode
/// refused where the output is made, and the renderer's error for a buffer it cannot make.
pub(crate) fn output_error(refusal: Refusal) -> Error {
    match refusal {
        Refusal::OutputPastRendererLimit { .. }
        | Refusal::OutputRefusedByLayout(_)
        | Refusal::OutputRefusedByScreen(_) => {
            // The refusal's sentence starts with the words the error's text adds before an
            // invalid output's reason (`Error`'s `Display`): the reason is what follows them,
            // and the tests check both texts agree.
            let sentence = refusal.to_string();
            let reason = sentence
                .strip_prefix("invalid output: ")
                .unwrap_or(&sentence);
            Error::InvalidOutput(InvalidOutput(reason.to_owned()))
        }
        Refusal::RendererFailed(reason) => Error::Renderer(reason),
        refusal => Error::Refused(refusal.to_string()),
    }
}

/// The refusal for a buffer the renderer could not make: its reason, `Error::Renderer`'s.
fn renderer_failed(error: Error) -> Refusal {
    match error {
        Error::Renderer(reason) => Refusal::RendererFailed(reason),
        other => Refusal::RendererFailed(other.to_string()),
    }
}

/// The refusal for a mode its screen does not take.
fn refused_by_screen(why: Refused) -> Refusal {
    Refusal::OutputRefusedByScreen(why.0)
}

/// How long the global of a removed output stays, disabled, before it is destroyed: a client
/// that asked to bind it before it was told of its removal must not be ended for it, as it
/// would be for binding a global that no longer exists.
pub const RETIRED_GLOBAL_LIFETIME: Duration = Duration::from_secs(10);

/// What clients are told of an output of `mode` whose place is `rect`.
fn output_place(rect: Rect, mode: &OutputMode) -> OutputPlace {
    OutputPlace {
        position: (rect.x.round() as i32, rect.y.round() as i32),
        size: (to_i32(mode.width()), to_i32(mode.height())),
        refresh: to_i32(mode.refresh_millihertz()),
        scale: mode.scale().get(),
    }
}

/// A side or a rate as Wayland tells it, as an `i32`: sides are checked against the renderer's
/// limit, and rates against 1,000 Hz, far below `i32::MAX`, before they get here.
pub(crate) fn to_i32(value: u32) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The library's methods on outputs give the text a command's refusal gives, for every
    /// refusal those methods make: MCP's `seat create`, which calls them, says what `outputs`
    /// says. A mode refused where the output is made stays an invalid output, a buffer not made
    /// the renderer's error.
    #[test]
    fn an_outputs_error_says_what_its_refusal_says() {
        let refusals = [
            Refusal::UnknownSeat(SeatId(3)),
            Refusal::UnknownOutput(OutputId(2)),
            Refusal::TooManyOutputs(MAX_OUTPUTS),
            Refusal::LastOutputOfSeat(OutputId(2)),
            Refusal::OutputsAreMonitors,
            Refusal::OutputPastRendererLimit {
                width: 20_000,
                height: 1,
                limit: 16_384,
            },
            Refusal::OutputRefusedByLayout(Box::new(Refusal::InvalidValue)),
            Refusal::OutputRefusedByScreen("the monitor has no such mode".to_owned()),
            Refusal::RendererFailed("cannot allocate an output's buffer: none left".to_owned()),
        ];
        for refused in refusals {
            let error = output_error(refused.clone());
            assert_eq!(error.to_string(), refused.to_string(), "{refused:?}");
            let invalid = matches!(
                refused,
                Refusal::OutputPastRendererLimit { .. }
                    | Refusal::OutputRefusedByLayout(_)
                    | Refusal::OutputRefusedByScreen(_)
            );
            assert_eq!(
                matches!(error, Error::InvalidOutput(_)),
                invalid,
                "{refused:?}"
            );
            assert_eq!(
                matches!(error, Error::Renderer(_)),
                matches!(refused, Refusal::RendererFailed(_)),
                "{refused:?}"
            );
        }
    }

    #[test]
    fn modes_out_of_range_are_refused() {
        assert!(OutputMode::new(0, 1080, 60.0, 1.0).is_err());
        assert!(OutputMode::new(1920, 0, 60.0, 1.0).is_err());
        assert!(OutputMode::new(1920, 1080, 0.5, 1.0).is_err());
        assert!(OutputMode::new(1920, 1080, 1_000.5, 1.0).is_err());
        assert!(OutputMode::new(1920, 1080, f64::NAN, 1.0).is_err());
        assert!(OutputMode::new(1920, 1080, 60.0, 0.2).is_err());
        assert!(OutputMode::new(1920, 1080, 60.0, 8.5).is_err());
        assert!(OutputMode::new(1920, 1080, 60.0, f64::INFINITY).is_err());
        assert!(OutputMode::new(1, 1, 1.0, 0.25).is_ok());
        assert!(OutputMode::new(1920, 1080, 1_000.0, 8.0).is_ok());
    }

    #[test]
    fn a_mode_is_read_from_its_text() {
        let fixed = OutputMode::new(1920, 1080, 240.0, 1.5).expect("a valid mode");
        let vrr = fixed.with_vrr(48.0).expect("a range twice as wide");
        let vrr_hdr = vrr.with_hdr(PG32UCDM);
        for (text, expected) in [
            ("1920x1080@240,1.5", fixed),
            ("1920x1080@240,1.5,vrr=48", vrr),
            ("1920x1080@240,1.5,hdr", fixed.with_hdr(PG32UCDM)),
            ("1920x1080@240,1.5,vrr=48,hdr", vrr_hdr),
            ("1920x1080@240,1.5,hdr,vrr=48", vrr_hdr),
        ] {
            assert_eq!(text.parse::<OutputMode>(), Ok(expected), "{text}");
        }
    }

    #[test]
    fn a_mode_read_from_text_refuses_what_is_wrong_and_says_what() {
        let expected_form = "expected WIDTHxHEIGHT@RATE,SCALE";
        for (text, reason) in [
            ("1920x1080@240,1,vrr=48,vrr=60", "vrr is given twice"),
            ("1920x1080@240,1,hdr,hdr", "hdr is given twice"),
            ("1920x1080@240,1,vrr=fast", "vrr=fast is not a rate in Hz"),
            ("1920x1080@240,1,vrr=200", "a VRR range"),
            ("1920x1080@240,1,2", "unknown item"),
            ("1920x1080@240", expected_form),
            ("1920x1080@240,", expected_form),
            ("1920x1080@fast,1", expected_form),
            ("wide x1080@240,1", expected_form),
            ("", expected_form),
            // Checked by `OutputMode::new`.
            ("0x1080@240,1", "no area"),
            ("1920x1080@2000,1", "a refresh rate of 2000 Hz"),
            // `OutputMode::new` sets no upper size: the renderer's limit comes when the output
            // is created. A width past `u32` does not read as a number.
            ("99999999999x1080@240,1", expected_form),
        ] {
            let error = text.parse::<OutputMode>().expect_err(text);
            assert!(error.0.contains(reason), "{text:?}: {error}");
            assert!(!error.0.contains("--output"), "{text:?}: {error}");
        }
    }

    #[test]
    fn a_rate_is_kept_in_millihertz() {
        let mode = OutputMode::new(1920, 1080, 59.94, 1.0).expect("a valid mode");
        assert_eq!(mode.refresh_millihertz(), 59_940);
        assert_eq!(OutputMode::default().refresh_millihertz(), 240_000);
        assert_eq!(
            OutputMode::default().period(),
            Duration::from_nanos(4_166_666)
        );
    }
}
