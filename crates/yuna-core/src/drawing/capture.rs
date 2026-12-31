//! Captures: what an output, a region of it or a window shows, copied when the frame that shows
//! it is drawn ([ADR-0034](../../../../docs/adr/0034-captures.md),
//! [ADR-0038](../../../../docs/adr/0038-captures-coordinates-windows-and-wayland.md)).
//!
//! A capture asks an output's *newest* frame: the one its armed refresh draws, if a refresh is
//! armed, since a commit or a change of the layout is on its way to the screen; else the frame
//! its buffer holds, copied at once for an agent, at the next refresh for a Wayland client. A
//! client's later frames of one session ask a *new* frame instead: they wait for a refresh that
//! draws something (`screencopy.rs`). Nothing is drawn for a capture, but what shows at the pointer
//! for one that asks it (`at_pointer.rs`): a capture waiting for something new on an output at rest
//! waits until something changes.
//!
//! An agent's capture is an image whose pixels map to the output's logical units by its
//! [`CaptureMapping`]: at the logical size a pixel is a unit, at the physical size a pixel is
//! 1 / scale of one. The image is made from its frame's pixels by [`CapturedFrame::image`], which an
//! encoder runs on a thread of its own, so that no frame waits for it.
//!
//! This module queues captures and says which frame each is of; `captures_out.rs` copies that frame,
//! as it ends, off the loop. A capture that needs memory for its pixels is queued once that memory is
//! made, off the loop too, and keeps it while it waits: 33 MB at 4K.

use std::num::NonZeroU32;
use std::time::Duration;

use smithay::utils::{Physical, Rectangle};
use yuna_output::RefreshAt;
use yuna_render::{Readback, RenderError};
use yuna_types::{FrameId, OutputId, PixelRect, Rect, WindowId};
use yuna_wayland::{ClientId, ObjectId};

use crate::Error;
use crate::clock::Deadline;
use crate::drawing::at_pointer::Shown;
use crate::drawing::capture_task::Job;
use crate::drawing::captures_out::{ClientEnd, bytes_of};
use crate::drawing::changes::Watch;
use crate::drawing::fences::FenceId;
use crate::drawing::recovery::CAPTURE_AGAIN;
use crate::locking::LOCKED;
use crate::output::OutputMode;
use crate::screencopy::{ClientFrame, ShmBuffer};
use crate::state::State;
use crate::wlr_screencopy::{WlrBuffer, WlrFrame};

/// What an agent captures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureTarget {
    /// One of its seat's outputs, its first by default: all of it, or a region of it.
    Output {
        /// The output; the seat's first when none.
        output: Option<OutputId>,
        /// The region of it; all of it when none.
        region: Option<LogicalRegion>,
    },
    /// What its output shows where a window is, cut to the output
    /// ([ADR-0038](../../../../docs/adr/0038-captures-coordinates-windows-and-wayland.md)).
    Window(WindowId),
}

/// The size of a capture's image.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CaptureSize {
    /// A pixel for each logical unit: a pixel is where the agent clicks.
    #[default]
    Logical,
    /// A pixel for each of the output's physical pixels.
    Physical,
}

/// A rectangle of an output in whole logical units from its top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogicalRegion {
    /// Its left edge.
    pub x: u32,
    /// Its top edge.
    pub y: u32,
    /// Its width, at least 1.
    pub width: u32,
    /// Its height, at least 1.
    pub height: u32,
}

/// An agent's capture, until its pixels are copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CaptureTicket(pub u64);

/// How a capture's image maps to its output's logical coordinates: the image's point
/// (`px`, `py`), in pixels from its top-left corner, is the logical point
/// (`x + px × units_per_pixel`, `y + py × units_per_pixel`) of `output`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CaptureMapping {
    /// The output captured.
    pub output: OutputId,
    /// The logical point of the image's top-left corner, from the output's: across.
    pub x: f64,
    /// Down.
    pub y: f64,
    /// The logical units a pixel covers: 1 at the logical size, 1 / scale at the physical size,
    /// more when the image was scaled down.
    pub units_per_pixel: f64,
    /// The image's width in pixels.
    pub width: u32,
    /// Its height in pixels.
    pub height: u32,
    /// The logical point past the last that the image shows, from the output's top-left corner:
    /// its last column may cover less than a pixel's worth of units, when it was scaled down or
    /// its output ends within a unit.
    pub end_x: f64,
    /// Down: its last row.
    pub end_y: f64,
}

impl CaptureMapping {
    /// The logical point of the image's point (`px`, `py`), the nearest one shown where its last
    /// column or row goes past what it shows; none for a point off the image, which spans
    /// [0, width) × [0, height), as an output does.
    pub fn to_logical(&self, px: f64, py: f64) -> Option<(f64, f64)> {
        let on = |p: f64, side: u32| p.is_finite() && (0.0..f64::from(side)).contains(&p);
        (on(px, self.width) && on(py, self.height)).then_some((
            (self.x + px * self.units_per_pixel).min(self.end_x.next_down()),
            (self.y + py * self.units_per_pixel).min(self.end_y.next_down()),
        ))
    }
}

/// The pixels of an agent's capture, copied at the frame they show.
#[derive(Debug)]
pub struct CapturedFrame {
    /// How its image maps to the output's logical coordinates.
    pub mapping: CaptureMapping,
    /// The window captured, for a window's capture.
    pub window: Option<WindowId>,
    /// The refresh the frame is presented at: its boundary at a fixed rate, its number counting
    /// every refresh under VRR.
    pub boundary: u64,
    /// That boundary's time on the clock.
    pub presented_at: Duration,
    area: Area,
    /// The output's physical pixels per logical unit.
    scale: f64,
    /// `area.read`'s pixels, copied.
    pixels: Readback,
}

impl CapturedFrame {
    /// The capture of `area`, on an output of `scale`, whose frame is presented at refresh
    /// `presented`; `pixels` holds the copy of `area.read`, done.
    pub(crate) fn new(
        (area, scale): (Area, f64),
        window: Option<WindowId>,
        presented: RefreshAt,
        pixels: Readback,
    ) -> CapturedFrame {
        CapturedFrame {
            mapping: area.mapping,
            window,
            boundary: presented.seq,
            presented_at: presented.at,
            area,
            scale,
            pixels,
        }
    }

    /// The image, `mapping.width` × `mapping.height` pixels of R, G, B, row by row from the
    /// top. At the logical size, or scaled down, each pixel is the average of the physical pixels
    /// it covers, weighted by how much of each it covers.
    pub fn image(&self) -> Vec<u8> {
        // Done before the frame was given: never refused, the device lost since included.
        self.pixels.pixels().map_or_else(
            |_| Vec::new(),
            |pixels| image_of(pixels, &self.area, self.scale),
        )
    }

    /// The memory its pixels are in, to give back.
    pub(crate) fn into_memory(self) -> Readback {
        self.pixels
    }
}

/// The image of `pixels`, the B, G, R, A pixels `area.read` covers on an output of `scale`.
fn image_of(pixels: &[u8], area: &Area, scale: f64) -> Vec<u8> {
    if !area.one_for_one {
        return averaged_image(pixels, area, scale);
    }
    let pixels = pixels.as_chunks::<4>().0.iter();
    pixels
        .flat_map(|&[blue, green, red, _]| [red, green, blue])
        .collect()
}

/// An agent's capture copied, with the look kept on what it shows from its frame on.
pub struct WatchedFrame {
    /// The capture.
    pub frame: CapturedFrame,
    /// What is drawn again of it since.
    pub changes: Watch,
}

/// `rect`, which lies on an output, as its pixels are named.
pub(crate) fn pixel_rect(rect: Rectangle<i32, Physical>) -> PixelRect {
    let side = |value: i32| u32::try_from(value).unwrap_or(0);
    PixelRect {
        x: side(rect.loc.x),
        y: side(rect.loc.y),
        width: side(rect.size.w),
        height: side(rect.size.h),
    }
}

/// What a capture reads, and how its image maps to logical coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Area {
    /// The output's physical pixels to read.
    read: Rectangle<i32, Physical>,
    mapping: CaptureMapping,
    /// Whether each pixel of the image is one read; else each averages those it covers.
    one_for_one: bool,
}

impl Area {
    /// The part of the output to read.
    pub(crate) fn part(&self) -> PixelRect {
        pixel_rect(self.read)
    }

    /// This area with an image of `most` pixels a side at most: scaled down, its shape kept, when
    /// it is larger.
    pub(crate) fn within(mut self, most: Option<NonZeroU32>) -> Area {
        let mapping = &mut self.mapping;
        let longest = mapping.width.max(mapping.height);
        let Some(most) = most.map(NonZeroU32::get).filter(|&most| most < longest) else {
            return self;
        };
        let shrunk = f64::from(longest) / f64::from(most);
        let side = |pixels: u32| {
            let pixels = (f64::from(pixels) / shrunk - ON_THE_GRID).ceil();
            (pixels as u32).clamp(1, most)
        };
        mapping.width = side(mapping.width);
        mapping.height = side(mapping.height);
        mapping.units_per_pixel *= shrunk;
        self.one_for_one = false;
        self
    }
}

/// A logical point within this of a whole unit counts as on it: a window's edges, on the
/// physical grid, are whole units only up to rounding.
const ON_THE_GRID: f64 = 1e-6;

/// The area of an output of `mode` that shows `rect`, logical units from the output's top-left
/// corner, cut to the output (`widened_area`). Refused when it holds no whole pixel: at an odd
/// scale, an output's last logical unit may hold none.
fn area(
    output: OutputId,
    mode: &OutputMode,
    rect: Rect,
    size: CaptureSize,
) -> Result<Area, String> {
    let area = widened_area(output, mode, rect, size)?;
    if area.read.size.w <= 0 || area.read.size.h <= 0 {
        return Err("it holds no whole pixel of its output".to_owned());
    }
    Ok(area)
}

/// The physical pixels of an output of `mode` that show `rect`, logical units from its top-left
/// corner, cut to the output and widened to whole pixels: what a `wlr-screencopy` region reads.
/// Refused as [`area`] is.
pub(crate) fn physical_area(
    output: OutputId,
    mode: &OutputMode,
    rect: Rect,
) -> Result<PixelRect, String> {
    area(output, mode, rect, CaptureSize::Physical).map(|area| area.part())
}

/// The area of an output of `mode` that shows `rect`, logical units from the output's top-left
/// corner, cut to the output. At the logical size, `rect` widens to whole units; at the
/// physical size, to whole pixels. Refused when nothing of `rect` is on the output.
fn widened_area(
    output: OutputId,
    mode: &OutputMode,
    rect: Rect,
    size: CaptureSize,
) -> Result<Area, String> {
    let scale = mode.scale().get();
    let (physical_width, physical_height) = (f64::from(mode.width()), f64::from(mode.height()));
    let cut = |start: f64, length: f64, side: f64| (start.max(0.0), (start + length).min(side));
    let (x0, x1) = cut(rect.x, rect.w, physical_width / scale);
    let (y0, y1) = cut(rect.y, rect.h, physical_height / scale);
    if x1 - x0 <= ON_THE_GRID || y1 - y0 <= ON_THE_GRID {
        return Err("nothing of it is on its output".to_owned());
    }
    let pixel = |v: f64| v.clamp(0.0, f64::from(i32::MAX)) as i32;
    match size {
        CaptureSize::Logical => {
            let (lx0, ly0) = ((x0 + ON_THE_GRID).floor(), (y0 + ON_THE_GRID).floor());
            let (lx1, ly1) = ((x1 - ON_THE_GRID).ceil(), (y1 - ON_THE_GRID).ceil());
            let read = Rectangle::from_extremities(
                (
                    pixel((lx0 * scale + ON_THE_GRID).floor()),
                    pixel((ly0 * scale + ON_THE_GRID).floor()),
                ),
                (
                    pixel((lx1 * scale - ON_THE_GRID).ceil().min(physical_width)),
                    pixel((ly1 * scale - ON_THE_GRID).ceil().min(physical_height)),
                ),
            );
            Ok(Area {
                read,
                mapping: CaptureMapping {
                    output,
                    x: lx0,
                    y: ly0,
                    units_per_pixel: 1.0,
                    width: (lx1 - lx0) as u32,
                    height: (ly1 - ly0) as u32,
                    end_x: lx1.min(physical_width / scale),
                    end_y: ly1.min(physical_height / scale),
                },
                one_for_one: false,
            })
        }
        CaptureSize::Physical => {
            let (px0, py0) = (
                (x0 * scale + ON_THE_GRID).floor(),
                (y0 * scale + ON_THE_GRID).floor(),
            );
            let (px1, py1) = (
                (x1 * scale - ON_THE_GRID).ceil().min(physical_width),
                (y1 * scale - ON_THE_GRID).ceil().min(physical_height),
            );
            Ok(Area {
                read: Rectangle::from_extremities(
                    (pixel(px0), pixel(py0)),
                    (pixel(px1), pixel(py1)),
                ),
                mapping: CaptureMapping {
                    output,
                    x: px0 / scale,
                    y: py0 / scale,
                    units_per_pixel: 1.0 / scale,
                    width: (px1 - px0) as u32,
                    height: (py1 - py0) as u32,
                    end_x: px1 / scale,
                    end_y: py1 / scale,
                },
                one_for_one: true,
            })
        }
    }
}

/// An output's logical size in whole units, its last unit counted when the physical size does
/// not divide by the scale.
fn logical_units(mode: &OutputMode) -> (u32, u32) {
    let units = |pixels: u32| (f64::from(pixels) / mode.scale().get() - ON_THE_GRID).ceil() as u32;
    (units(mode.width()), units(mode.height()))
}

/// Which physical pixels each pixel of a logical image takes, along one axis, and with which
/// weights: pixel `i` covers the logical units [`origin` + i, `origin` + i + 1), that is the
/// physical span [(`origin` + i) × `scale`, …) from the output's edge, `read_start` of which
/// were not read. Weights are each pixel's share of the span, cut to the `read_length` pixels
/// read, and add up to 1. Public for tests, which take it as the reference of the area filter's
/// averages (`render/x11_surface.rs`).
#[doc(hidden)]
pub fn axis_taps(
    origin: f64,
    count: u32,
    scale: f64,
    read_start: i32,
    read_length: usize,
) -> Vec<(usize, Vec<f32>)> {
    (0..count)
        .map(|i| {
            let start = ((origin + f64::from(i)) * scale - f64::from(read_start)).max(0.0);
            let end = ((origin + f64::from(i) + 1.0) * scale - f64::from(read_start))
                .min(read_length as f64);
            let first = (start.floor() as usize).min(read_length.saturating_sub(1));
            let mut weights = Vec::new();
            let mut j = first;
            while (j as f64) < end && j < read_length {
                let covered = end.min(j as f64 + 1.0) - start.max(j as f64);
                weights.push(covered.max(0.0) as f32);
                j += 1;
            }
            let total: f32 = weights.iter().sum();
            if total > 0.0 {
                weights.iter_mut().for_each(|w| *w /= total);
            } else {
                // A span narrower than rounding: the pixel it starts in.
                weights = vec![1.0];
            }
            (first, weights)
        })
        .collect()
}

/// The image of `pixels`, the B, G, R, A pixels `area.read` covers: each image pixel the weighted
/// average of the physical pixels under it, across then down.
fn averaged_image(pixels: &[u8], area: &Area, scale: f64) -> Vec<u8> {
    let (read_width, read_height) = (
        area.read.size.w.max(0) as usize,
        area.read.size.h.max(0) as usize,
    );
    let mapping = &area.mapping;
    // In the image's own pixels, each `unit` logical units wide.
    let unit = mapping.units_per_pixel;
    let columns = axis_taps(
        mapping.x / unit,
        mapping.width,
        scale * unit,
        area.read.loc.x,
        read_width,
    );
    let rows = axis_taps(
        mapping.y / unit,
        mapping.height,
        scale * unit,
        area.read.loc.y,
        read_height,
    );
    let width = mapping.width as usize;
    // Physical rows made narrow, across, are kept while the next logical rows may take them
    // again: a logical row takes as many as its taps, and shares its first with the row before.
    let keep = rows
        .iter()
        .map(|(_, weights)| weights.len())
        .max()
        .unwrap_or(1)
        + 1;
    let mut narrow_rows: Vec<(usize, Vec<f32>)> = Vec::with_capacity(keep);
    let mut image = Vec::with_capacity(width * mapping.height as usize * 3);
    let mut sum = vec![0.0f32; width * 3];
    for (first, weights) in &rows {
        for row in *first..first + weights.len() {
            if narrow_rows.iter().any(|(kept, _)| *kept == row) {
                continue;
            }
            let mut out = if narrow_rows.len() >= keep {
                narrow_rows.remove(0).1
            } else {
                vec![0.0f32; width * 3]
            };
            narrow_row(
                &pixels[row * read_width * 4..(row + 1) * read_width * 4],
                &columns,
                &mut out,
            );
            narrow_rows.push((row, out));
        }
        sum.fill(0.0);
        for (k, weight) in weights.iter().enumerate() {
            if let Some((_, values)) = narrow_rows.iter().find(|(kept, _)| *kept == first + k) {
                for (total, value) in sum.iter_mut().zip(values) {
                    *total += weight * value;
                }
            }
        }
        image.extend(sum.iter().map(|v| v.round().clamp(0.0, 255.0) as u8));
    }
    image
}

/// Writes into `out` the R, G, B of one physical row of B, G, R, A, `source`, made narrow by
/// `columns`' taps.
fn narrow_row(source: &[u8], columns: &[(usize, Vec<f32>)], out: &mut [f32]) {
    out.fill(0.0);
    for ((first, weights), pixel) in columns.iter().zip(out.as_chunks_mut::<3>().0) {
        for (k, weight) in weights.iter().enumerate() {
            let at = (first + k) * 4;
            for (total, value) in pixel.iter_mut().zip(source[at..at + 3].iter().rev()) {
                *total += weight * f32::from(*value);
            }
        }
    }
}

/// Where a capture's pixels go once copied.
#[derive(Debug)]
pub(crate) enum Destination {
    /// An agent's capture, through MCP.
    Agent {
        ticket: CaptureTicket,
        target: CaptureTarget,
        size: CaptureSize,
        most: Option<NonZeroU32>,
        /// Whether it asks what shows at the pointer.
        with_pointer: bool,
    },
    /// A Wayland client's frame of `ext-image-copy-capture-v1` (`screencopy.rs`), and where it goes.
    Client(ClientFrame, ShmBuffer),
    /// A Wayland client's frame of `wlr-screencopy-unstable-v1` (`wlr_screencopy.rs`), and where it
    /// goes.
    Wlr(WlrFrame, WlrBuffer),
    /// Nowhere: whoever asked it stopped waiting while its memory was being made. It counts among
    /// theirs until that is over.
    Nobody(Asker),
}

/// Who asked a capture.
#[derive(Debug)]
pub(crate) enum Asker {
    Agent,
    Client(ClientId),
}

impl Destination {
    /// Whether it asks what shows at the pointer too (`at_pointer.rs`).
    pub(crate) fn with_pointer(&self) -> bool {
        match self {
            Destination::Agent { with_pointer, .. } => *with_pointer,
            Destination::Client(frame, _) => frame.with_pointer(),
            Destination::Wlr(frame, _) => frame.with_pointer(),
            Destination::Nobody(_) => false,
        }
    }

    /// Has it go nowhere: what it was.
    fn withdraw(&mut self) -> Destination {
        let asker = match self {
            Destination::Agent { .. } | Destination::Nobody(Asker::Agent) => Asker::Agent,
            Destination::Client(frame, _) => Asker::Client(frame.client().clone()),
            Destination::Wlr(frame, _) => Asker::Client(frame.client().clone()),
            Destination::Nobody(Asker::Client(client)) => Asker::Client(client.clone()),
        };
        std::mem::replace(self, Destination::Nobody(asker))
    }
}

/// The memory a capture's pixels are copied to.
#[derive(Debug)]
pub(crate) enum Memory {
    /// It needs none: the GPU copies them into its client's dmabuf.
    NotNeeded,
    /// Nor this one, but its client gave the dmabuf while a GPU still used it, until these fences are
    /// done: a copy given now would wait for that, and every frame behind it. The capture is queued
    /// then.
    InUse(Vec<FenceId>),
    /// It is being made (`capture_task.rs`): the capture is queued then.
    Asked,
    Held(Readback),
}

impl Memory {
    pub(crate) fn held(self) -> Option<Readback> {
        match self {
            Memory::Held(memory) => Some(memory),
            Memory::NotNeeded | Memory::InUse(_) | Memory::Asked => None,
        }
    }
}

/// A capture waiting for its memory, then for its output's refresh.
#[derive(Debug)]
pub(crate) struct PendingCapture {
    /// Its number, by which its memory comes.
    pub capture: u64,
    /// Its output; none for a window's capture asked while an arrangement was pending, which
    /// takes the output the arrangement shows the window on.
    pub output: Option<OutputId>,
    /// What its client's last copy had of its output, for one that wants something new since.
    pub last_copied: Option<Shown>,
    /// Whether it waits for a refresh that draws something, rather than the next refresh.
    pub new_content: bool,
    /// The frame it is a copy of, once that one is known, until it is drawn.
    pub frame: Option<FrameId>,
    pub memory: Memory,
    /// Whether it waits for a cursor being read (`named_cursors.rs`).
    pub waits_for_cursor: bool,
    /// When it stops waiting for one, since it first did; none once it waits for something new.
    pub cursor_wait_ends: Option<Duration>,
    pub destination: Destination,
}

impl PendingCapture {
    /// The frame whose captures it takes what shows at the pointer from, if it asks it.
    pub(crate) fn pointer_of(&self) -> Option<FrameId> {
        self.frame.filter(|_| self.destination.with_pointer())
    }

    /// Whether it is queued for a frame: it has the memory and the cursor it needs, and someone waits
    /// for it.
    pub(crate) fn is_queued(&self) -> bool {
        !matches!(self.memory, Memory::Asked | Memory::InUse(_))
            && !self.waits_for_cursor
            && !matches!(self.destination, Destination::Nobody(_))
    }
}

/// Why a capture fails without being copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failure {
    /// Its output was removed: a client's session is over.
    OutputGone,
    /// Its frame could not be drawn or copied: a client may ask again.
    ForNow,
    /// Its client's buffer could not take it.
    Unwritten,
}

impl State {
    /// Why window `window`, on no output, cannot be captured, with what shows it.
    fn why_hidden(&self, window: WindowId) -> String {
        if self.is_locked() {
            return LOCKED.to_owned();
        }
        format!(
            "window {} is hidden: show its workspace with `workspaces focus`, or scroll it into view",
            window.0
        )
    }

    /// Asks a capture of `target` on the seat's output, at `size`, scaled down to `most`
    /// pixels a side at most. Refused, with what
    /// to do, for an output or a window it has not, a hidden window, and a region off its
    /// output. Its pixels come in [`State::take_captures`], at its output's newest frame. A
    /// window's capture asked while an arrangement is pending waits for it: it shows the window
    /// where that arrangement puts it, or fails if it hides it.
    pub(crate) fn capture(
        &mut self,
        target: CaptureTarget,
        size: CaptureSize,
        most: Option<NonZeroU32>,
        with_pointer: bool,
    ) -> Result<CaptureTicket, Error> {
        let seat = self.seat_id();
        let output = match target {
            CaptureTarget::Output { output, region } => {
                let output = match output {
                    Some(output) => output,
                    None => self
                        .outputs
                        .iter()
                        .find(|o| o.seat == seat)
                        .map(|o| o.id)
                        .ok_or_else(|| Error::Refused(format!("seat {} has no output", seat.0)))?,
                };
                let index = self.output_index(output).ok_or_else(|| {
                    Error::Refused(format!("no output {} on seat {}", output.0, seat.0))
                })?;
                if let Some(region) = region {
                    let (width, height) = logical_units(&self.outputs[index].mode);
                    let fits = |start: u32, length: u32, side: u32| {
                        length > 0 && u64::from(start) + u64::from(length) <= u64::from(side)
                    };
                    if !fits(region.x, region.width, width)
                        || !fits(region.y, region.height, height)
                    {
                        return Err(Error::Refused(format!(
                            "the region is not wholly on output {}, {width} × {height} logical units",
                            output.0
                        )));
                    }
                }
                Some(output)
            }
            CaptureTarget::Window(window) => {
                let toplevel = self
                    .windows
                    .get(&window)
                    .and_then(|id| self.toplevels.get(id))
                    .ok_or_else(|| {
                        Error::Refused(format!("no window {} on seat {}", window.0, seat.0))
                    })?;
                match toplevel.shown_on {
                    _ if self.is_locked() => return Err(Error::Refused(LOCKED.to_owned())),
                    // Every output's refresh is armed while the layout waits to be arranged.
                    _ if self.layout_dirty => None,
                    Some(output) => Some(output),
                    None => return Err(Error::Refused(self.why_hidden(window))),
                }
            }
        };
        if !self.may_copy_for_an_agent() {
            return Err(Error::Refused(
                "too many captures are still in progress: ask again".to_owned(),
            ));
        }
        let ticket = CaptureTicket(self.captures.next_ticket);
        self.captures.next_ticket += 1;
        let destination = Destination::Agent {
            ticket,
            target,
            size,
            most,
            with_pointer,
        };
        self.queue_capture(output, None, destination);
        Ok(ticket)
    }

    /// The agents' captures copied since the last call, or failed, with why.
    pub(crate) fn take_captures(&mut self) -> Vec<(CaptureTicket, Result<WatchedFrame, String>)> {
        std::mem::take(&mut self.captures.done)
    }

    /// Where on its output `target`, of the agent's seat, is shown now, in its physical pixels:
    /// what a capture of it would read. None where one would be refused or fail, saying why, and
    /// while the layout waits to be arranged.
    pub(crate) fn shown_at(&self, target: CaptureTarget) -> Option<(OutputId, PixelRect)> {
        let area = self.area_shown(target, CaptureSize::Physical)?;
        Some((area.mapping.output, area.part()))
    }

    /// The width and height of the image a capture would have now; none as for [`State::shown_at`].
    pub(crate) fn image_size(
        &self,
        target: CaptureTarget,
        size: CaptureSize,
        most: Option<NonZeroU32>,
    ) -> Option<(u32, u32)> {
        let mapping = self.area_shown(target, size)?.within(most).mapping;
        Some((mapping.width, mapping.height))
    }

    fn area_shown(&self, target: CaptureTarget, size: CaptureSize) -> Option<Area> {
        let seat = self.seat_id();
        let index = match target {
            CaptureTarget::Output { output, .. } => self.outputs.iter().position(|kept| {
                kept.seat == seat && output.is_none_or(|output| output == kept.id)
            })?,
            CaptureTarget::Window(_) if self.layout_dirty => return None,
            CaptureTarget::Window(window) => {
                let surface = self.windows.get(&window)?;
                self.output_index(self.toplevels.get(surface)?.shown_on?)?
            }
        };
        self.agent_area(index, target, size)
            .ok()
            .map(|(area, _)| area)
    }

    /// Drops an agent's capture that waits for its frame; one copied already is not taken back.
    pub(crate) fn cancel_capture(&mut self, ticket: CaptureTicket) {
        self.withdraw_captures(|pending| {
            matches!(pending.destination, Destination::Agent { ticket: t, .. } if t == ticket)
        });
    }

    /// A frame may outlive its buffer, even while waiting for damage on an idle output.
    /// Abandon a submitted write under the same lock as each band of pixels.
    pub(crate) fn capture_buffer_destroyed(&mut self, buffer: &ObjectId) {
        let ended =
            self.take_client_captures(|frame| frame.goes_to(buffer), |frame| frame.goes_to(buffer));
        if !ended.is_empty() {
            for end in ended {
                end.fail(Failure::Unwritten);
            }
            self.reconsider_waiting_captures();
        }
    }

    /// Takes out the clients' frames, waiting or copied now, that `is_ext` and `is_wlr` name among each
    /// protocol's: nothing more is written into their buffers. They are told nothing yet.
    pub(crate) fn take_client_captures(
        &mut self,
        is_ext: impl Fn(&ClientFrame) -> bool,
        is_wlr: impl Fn(&WlrFrame) -> bool,
    ) -> Vec<ClientEnd> {
        let are_they = |pending: &PendingCapture| match &pending.destination {
            Destination::Client(frame, _) => is_ext(frame),
            Destination::Wlr(frame, _) => is_wlr(frame),
            Destination::Agent { .. } | Destination::Nobody(_) => false,
        };
        let mut taken = Vec::new();
        if self.captures.pending.iter().any(are_they) {
            let withdrawn = self.withdraw_captures(are_they).into_iter();
            taken.extend(withdrawn.filter_map(|destination| match destination {
                Destination::Client(frame, _) => Some(ClientEnd::Ext(frame)),
                Destination::Wlr(frame, _) => Some(ClientEnd::Wlr(frame)),
                Destination::Agent { .. } | Destination::Nobody(_) => None,
            }));
        }
        taken.extend(self.captures.abandon(|end| match end {
            ClientEnd::Ext(frame) => is_ext(frame),
            ClientEnd::Wlr(frame) => is_wlr(frame),
        }));
        taken
    }

    /// Takes out the captures `are_they` names, which wait for their frame, and gives where each was
    /// to go. One whose memory is being made leaves its place to it ([`Destination::Nobody`]).
    fn withdraw_captures(
        &mut self,
        are_they: impl Fn(&PendingCapture) -> bool,
    ) -> Vec<Destination> {
        let mut withdrawn = Vec::new();
        let mut memories = Vec::new();
        for mut pending in std::mem::take(&mut self.captures.pending) {
            if !are_they(&pending) {
                self.captures.pending.push(pending);
            } else if matches!(pending.memory, Memory::Asked) {
                withdrawn.push(pending.destination.withdraw());
                pending.output = None;
                self.captures.pending.push(pending);
            } else {
                withdrawn.push(pending.destination);
                memories.push(pending.memory);
            }
        }
        for memory in memories {
            self.let_go_memory(memory);
        }
        withdrawn
    }

    /// Gives back what a capture that waited held.
    fn let_go_memory(&mut self, memory: Memory) {
        match memory {
            Memory::Held(memory) => self.take_back_memory(Some(memory)),
            Memory::InUse(fences) => self.waits.forget(&fences),
            Memory::NotNeeded | Memory::Asked => {}
        }
    }

    /// Queues a capture of `output`, or of the one its window will be on: of its newest frame, or, for
    /// a client whose last copy had `last_copied` of it, of one that has something new. It is queued
    /// once the memory it needs is made ([`State::capture_ready`]).
    pub(crate) fn queue_capture(
        &mut self,
        output: Option<OutputId>,
        last_copied: Option<Shown>,
        destination: Destination,
    ) {
        let memory = match &destination {
            Destination::Wlr(_, WlrBuffer::Dmabuf(dmabuf)) => {
                match self.waits.wait_for_the_use_of(dmabuf) {
                    fences if fences.is_empty() => Memory::NotNeeded,
                    fences => Memory::InUse(fences),
                }
            }
            _ => Memory::Asked,
        };
        let is_asked = matches!(memory, Memory::Asked);
        let is_ready = matches!(memory, Memory::NotNeeded);
        let pending = PendingCapture {
            capture: self.number_capture(),
            output,
            last_copied,
            new_content: false,
            frame: None,
            memory,
            waits_for_cursor: false,
            cursor_wait_ends: None,
            destination,
        };
        let (capture, bytes) = (pending.capture, self.bytes_to_copy(&pending));
        self.captures.pending.push(pending);
        if is_ready {
            self.capture_ready(capture);
        } else if is_asked {
            self.ask_capture_task(Job::MakeMemory { capture, bytes });
        }
    }

    /// `fence` is done: the capture whose client's dmabuf it kept in use is queued, if it was the last.
    pub(crate) fn capture_fence_done(&mut self, fence: FenceId) {
        let unused = self.captures.pending.iter_mut().find_map(|pending| {
            let Memory::InUse(fences) = &mut pending.memory else {
                return None;
            };
            fences.retain(|waited| *waited != fence);
            fences.is_empty().then_some(pending)
        });
        if let Some(pending) = unused {
            pending.memory = Memory::NotNeeded;
            let capture = pending.capture;
            self.capture_ready(capture);
        }
    }

    /// The bytes that `pending` will copy, as its output is now: for a window, a whole output's.
    pub(crate) fn bytes_to_copy(&self, pending: &PendingCapture) -> usize {
        let index = pending.output.and_then(|output| self.output_index(output));
        let whole = |index: usize| {
            let mode = &self.outputs[index].mode;
            mode.width() as usize * mode.height() as usize * 4
        };
        let part = match (&pending.destination, index) {
            // A window may grow until its frame: at most to its whole output.
            (
                Destination::Agent {
                    target: target @ CaptureTarget::Output { .. },
                    size,
                    ..
                },
                Some(index),
            ) => {
                let area = self.agent_area(index, *target, *size);
                area.ok().map(|(area, _)| area.part())
            }
            (Destination::Wlr(frame, _), _) => Some(frame.part()),
            _ => None,
        };
        match (part, index) {
            (Some(part), _) => bytes_of(part),
            (None, Some(index)) => whole(index),
            (None, None) => (0..self.outputs.len()).map(whole).max().unwrap_or(0),
        }
    }

    /// The memory of capture `capture` was made, or could not be: the capture is queued, or fails.
    pub(crate) fn capture_has_memory(&mut self, capture: u64, made: Result<Readback, RenderError>) {
        let mut waiting = self.captures.pending.iter_mut();
        let Some(pending) = waiting.find(|pending| pending.capture == capture) else {
            return self.take_back_memory(made.ok());
        };
        match made {
            Ok(memory) => {
                pending.memory = Memory::Held(memory);
                self.capture_ready(capture);
            }
            Err(error) => {
                pending.memory = Memory::NotNeeded;
                let why = match error {
                    RenderError::DeviceLost => CAPTURE_AGAIN.to_owned(),
                    error => format!("no memory for its pixels: {error}"),
                };
                self.fail_capture(capture, &why, Failure::ForNow);
            }
        }
    }

    /// Takes the waiting capture `capture` out.
    fn take_capture(&mut self, capture: u64) -> Option<PendingCapture> {
        let mut waiting = self.captures.pending.iter();
        let at = waiting.position(|pending| pending.capture == capture)?;
        Some(self.captures.pending.remove(at))
    }

    /// Fails the waiting capture `capture`, for `why`.
    fn fail_capture(&mut self, capture: u64, why: &str, failure: Failure) {
        if let Some(pending) = self.take_capture(capture) {
            self.fail_pending(pending, why, failure);
        }
    }

    /// Fails `pending`, taken out, for `why`.
    pub(crate) fn fail_pending(&mut self, pending: PendingCapture, why: &str, failure: Failure) {
        self.let_go_memory(pending.memory);
        fail(&mut self.captures.done, pending.destination, why, failure);
    }

    /// Queues the waiting capture `capture`, which has the memory it needs, for its output's next
    /// refresh, or the next that draws something for a client that copied what the output shows
    /// already; or for its frame in flight, if nothing newer waits to be drawn. A capture of the
    /// newest frame arms a refresh for captures alone when none is armed ([`State::arm_late_refresh`]):
    /// a client asking frames again and again costs one copy a refresh at most, and puts off no
    /// program's frame. An agent's, one at a time, is copied at once instead. If the output lost its
    /// frame to a drawing that failed, a refresh draws it again for either. One that asks what shows
    /// at the pointer always waits for a refresh, which draws that for it; and first for the cursor's
    /// picture, if that is still to read.
    pub(crate) fn capture_ready(&mut self, capture: u64) {
        let mut waiting = self.captures.pending.iter();
        let Some(at) = waiting.position(|pending| pending.capture == capture) else {
            return;
        };
        let pending = &self.captures.pending[at];
        let output = match (pending.output, &pending.destination) {
            (Some(output), _) => output,
            // Nobody waits for it any more.
            (None, Destination::Nobody(_)) => {
                let memory = self.captures.pending.remove(at).memory;
                return self.take_back_memory(memory.held());
            }
            // The arrangement it waits for comes with a refresh ([`State::place_captures`]), or at the
            // round's end once no output is left.
            (None, _) if self.layout_dirty => return,
            (None, _) => match self.output_of_window(pending) {
                Ok(output) => output,
                Err(why) => return self.fail_capture(capture, &why, Failure::ForNow),
            },
        };
        let Some(index) = self.output_index(output) else {
            let why = "its output was removed";
            return self.fail_capture(capture, why, Failure::OutputGone);
        };
        let with_pointer = pending.destination.with_pointer();
        if with_pointer && self.capture_waits_for_cursor(at, index) {
            self.captures.pending[at].output = Some(output);
            return self.arm_cursors();
        }
        let pending = &self.captures.pending[at];
        let has_it = self.last_shown(pending) == Some(self.shown_on(index, with_pointer));
        let shown = &self.outputs[index];
        let (is_armed, for_captures_alone) = match shown.refresh_wanted {
            _ if self.clock.is_armed(Deadline::Refresh(output)) => (true, shown.armed_late),
            Some(wanted) => (true, wanted.late),
            None => (false, false),
        };
        // One for captures alone brings nothing newer than the output has.
        let news_comes = is_armed && !for_captures_alone;
        let pending = &mut self.captures.pending[at];
        pending.output = Some(output);
        pending.new_content = has_it;
        if with_pointer {
            // The frame in flight is new too, and was drawn without what shows at the pointer.
            pending.new_content &= shown.frame_to_show().is_none();
            if pending.new_content {
                // It has nothing to give yet: the next cursor to read is waited for anew.
                pending.cursor_wait_ends = None;
            }
            if !pending.new_content && !is_armed {
                self.note_draw_cause(output, crate::rest::DrawCause::Capture);
                self.arm_late_refresh(output);
            }
            return;
        }
        // New to whoever asks: it was not drawn when the last capture was copied.
        if let Some(frame) = shown.frame_to_show()
            && (pending.new_content || !news_comes)
        {
            pending.frame = Some(frame);
            return;
        }
        if pending.new_content || news_comes {
            return;
        }
        if !shown.target.holds_a_frame() {
            self.schedule_refresh(output, crate::rest::DrawCause::Capture);
        } else if matches!(pending.destination, Destination::Agent { .. }) {
            let last = shown.last_refresh;
            let capture = self.captures.pending.remove(at);
            self.copy(index, &mut vec![capture], last);
        } else if !is_armed {
            self.note_draw_cause(output, crate::rest::DrawCause::Capture);
            self.arm_late_refresh(output);
        }
    }

    /// What `pending`'s client has of its output already, for one that waits for news.
    fn last_shown(&self, pending: &PendingCapture) -> Option<Shown> {
        match &pending.destination {
            Destination::Wlr(frame, _) if frame.with_damage() => frame.last_picture(self),
            _ => pending.last_copied.clone(),
        }
    }

    /// The output that shows the window `pending` captures, now that the windows are arranged; or why
    /// it cannot be captured.
    fn output_of_window(&self, pending: &PendingCapture) -> Result<OutputId, String> {
        let Destination::Agent {
            target: CaptureTarget::Window(window),
            ..
        } = pending.destination
        else {
            return Err("it has no output".to_owned());
        };
        let surface = self.windows.get(&window);
        let toplevel = surface.and_then(|surface| self.toplevels.get(surface));
        toplevel
            .and_then(|toplevel| toplevel.shown_on)
            .ok_or_else(|| self.why_hidden(window))
    }

    /// Once a refresh arranged the windows, before it draws: each capture that waited for it takes its
    /// window's output, or fails if the window is hidden. Were it left to the drawing, one that fails
    /// would leave it without an answer.
    pub(crate) fn place_captures(&mut self) {
        let mut at = 0;
        while at < self.captures.pending.len() {
            let pending = &self.captures.pending[at];
            if !pending.is_queued() || pending.output.is_some() {
                at += 1;
                continue;
            }
            match self.output_of_window(pending) {
                Ok(output) => {
                    self.captures.pending[at].output = Some(output);
                    at += 1;
                }
                Err(why) => {
                    let pending = self.captures.pending.remove(at);
                    self.fail_pending(pending, &why, Failure::ForNow);
                }
            }
        }
    }

    /// At output `id`'s refresh: the captures that waited for it are of its frame `frame`, those that
    /// wait for new content only if it `drew`.
    pub(crate) fn claim_captures(&mut self, id: OutputId, drew: bool, frame: FrameId) {
        for pending in &mut self.captures.pending {
            let waits = pending.is_queued() && pending.output == Some(id);
            if waits && (drew || !pending.new_content) {
                pending.frame = Some(frame);
            }
        }
    }

    /// Copies the captures of output `id`'s frame `frame`, which its image holds, presented at
    /// refresh `presented`.
    pub(crate) fn copy_captures(&mut self, id: OutputId, frame: FrameId, presented: RefreshAt) {
        if self.captures.pending.is_empty() {
            return;
        }
        let is_due = |pending: &mut PendingCapture| pending.frame == Some(frame);
        let mut due = std::mem::take(&mut self.captures.out.due);
        due.extend(self.captures.pending.extract_if(.., is_due));
        if let Some(index) = self.output_index(id) {
            self.copy(index, &mut due, presented);
        }
        due.clear();
        self.captures.out.due = due;
    }

    /// Looks again at the captures that wait for something new, when what is new comes with no frame:
    /// what shows at the pointer changed, for those that ask it, or is still to read; or a manager waited behind a copy
    /// that failed or was abandoned, and can still use the current picture.
    pub(crate) fn reconsider_waiting_captures(&mut self) {
        self.end_needless_waits_for_cursor();
        let may_go = |pending: &&PendingCapture| {
            let index = pending.output.and_then(|id| self.output_index(id));
            pending.new_content
                && pending.is_queued()
                && pending.frame.is_none()
                && index.is_some_and(|index| {
                    let with_pointer = pending.destination.with_pointer();
                    (with_pointer && self.cursor_to_read(index).is_some())
                        || self.last_shown(pending) != Some(self.shown_on(index, with_pointer))
                })
        };
        // Their numbers first: one made ready may end others.
        let waiting: Vec<u64> = self
            .captures
            .pending
            .iter()
            .filter(may_go)
            .map(|pending| pending.capture)
            .collect();
        for capture in waiting {
            self.capture_ready(capture);
        }
        self.arm_cursors();
    }

    /// The captures of a frame drawn already, whose output no longer shows it, take the next one.
    pub(crate) fn captures_take_the_next_frame(&mut self) {
        for pending in &mut self.captures.pending {
            pending.frame = None;
        }
    }

    /// Fails the captures of a window that wait: the session is locked.
    pub(crate) fn fail_captures_of_windows(&mut self) {
        let are_they = |pending: &PendingCapture| {
            let target = match pending.destination {
                Destination::Agent { target, .. } => target,
                _ => return false,
            };
            matches!(target, CaptureTarget::Window(_))
        };
        for destination in self.withdraw_captures(are_they) {
            fail(
                &mut self.captures.done,
                destination,
                LOCKED,
                Failure::ForNow,
            );
        }
    }

    /// Fails every capture that waits on output `id`, saying `why`.
    pub(crate) fn fail_captures(&mut self, id: OutputId, why: &str, failure: Failure) {
        for destination in self.withdraw_captures(|pending| pending.output == Some(id)) {
            fail(&mut self.captures.done, destination, why, failure);
        }
    }

    /// Fails the captures of frame `frame` that ask what shows at the pointer, saying `why`.
    pub(crate) fn fail_captures_with_pointer(&mut self, frame: FrameId, why: &str) {
        let are_they = |pending: &PendingCapture| {
            pending.frame == Some(frame) && pending.destination.with_pointer()
        };
        for destination in self.withdraw_captures(are_they) {
            fail(&mut self.captures.done, destination, why, Failure::ForNow);
        }
    }

    /// Fails the captures that waited for an arrangement to know their output, none being left.
    pub(crate) fn fail_captures_without_output(&mut self) {
        let has_none = |pending: &PendingCapture| pending.is_queued() && pending.output.is_none();
        for destination in self.withdraw_captures(has_none) {
            let why = "no output is left to show it";
            fail(&mut self.captures.done, destination, why, Failure::ForNow);
        }
    }

    /// Fails every capture that waits, saying `why`.
    pub(crate) fn fail_all_captures(&mut self, why: &str, failure: Failure) {
        for destination in self.withdraw_captures(|_| true) {
            fail(&mut self.captures.done, destination, why, failure);
        }
    }

    /// What an agent's capture of `target` reads on output `index`, as its last frame drew it,
    /// and the window it shows: a window where that frame drew it, moving or not
    /// ([ADR-0054](../../../../docs/adr/0054-motion-sampled-at-presentation-drawn-apart-from-told.md)).
    pub(crate) fn agent_area(
        &self,
        index: usize,
        target: CaptureTarget,
        size: CaptureSize,
    ) -> Result<(Area, Option<WindowId>), String> {
        let output = &self.outputs[index];
        match target {
            CaptureTarget::Output { region, .. } => {
                let rect = match region {
                    Some(r) => Rect::new(
                        f64::from(r.x),
                        f64::from(r.y),
                        f64::from(r.width),
                        f64::from(r.height),
                    ),
                    None => Rect::new(0.0, 0.0, output.rect.w, output.rect.h),
                };
                area(output.id, &output.mode, rect, size).map(|area| (area, None))
            }
            CaptureTarget::Window(window) => {
                let drawn = output
                    .drawn
                    .iter()
                    .find(|drawn| drawn.window == window && drawn.rect.overlaps(&output.drawn_on))
                    .ok_or_else(|| {
                        format!(
                            "window {} left output {} before its frame: capture it again",
                            window.0, output.id.0
                        )
                    })?;
                let rect = Rect::new(
                    drawn.rect.x - output.drawn_on.x,
                    drawn.rect.y - output.drawn_on.y,
                    drawn.rect.w,
                    drawn.rect.h,
                );
                area(output.id, &output.mode, rect, size)
                    .map(|area| (area, Some(window)))
                    .map_err(|why| format!("window {}: {why}", window.0))
            }
        }
    }
}

/// Fails a capture that will not be copied: an agent's with `why`, a client's as `failure`
/// says.
fn fail(
    captured: &mut Vec<(CaptureTicket, Result<WatchedFrame, String>)>,
    destination: Destination,
    why: &str,
    failure: Failure,
) {
    match destination {
        Destination::Agent { ticket, .. } => captured.push((ticket, Err(why.to_owned()))),
        Destination::Client(frame, _) => frame.fail(failure),
        Destination::Wlr(frame, _) => frame.fail(),
        Destination::Nobody(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: OutputId = OutputId(1);

    fn default_mode() -> OutputMode {
        OutputMode::default()
    }

    #[test]
    fn a_whole_output_at_the_logical_size_maps_a_pixel_to_a_unit() {
        let mode = default_mode();
        let area = area(
            OUTPUT,
            &mode,
            Rect::new(0.0, 0.0, 2560.0, 1440.0),
            CaptureSize::Logical,
        )
        .expect("an area");
        assert_eq!(area.read, Rectangle::from_size((3840, 2160).into()));
        assert_eq!(
            area.mapping,
            CaptureMapping {
                output: OUTPUT,
                x: 0.0,
                y: 0.0,
                units_per_pixel: 1.0,
                width: 2560,
                height: 1440,
                end_x: 2560.0,
                end_y: 1440.0,
            }
        );
        assert_eq!(area.mapping.to_logical(100.0, 50.5), Some((100.0, 50.5)));
        assert_eq!(area.mapping.to_logical(2561.0, 0.0), None);
        assert_eq!(area.mapping.to_logical(f64::NAN, 0.0), None);
    }

    /// An image scaled down whose last row or column covers less than a pixel's worth: a point in
    /// it aims at what it shows, never past it.
    #[test]
    fn the_last_pixel_of_a_small_image_aims_at_what_it_shows() {
        let mode = OutputMode::default();
        for (rect, size) in [
            (Rect::new(0.0, 0.0, 2560.0, 1440.0), CaptureSize::Logical),
            (Rect::new(2000.0, 1437.0, 560.0, 3.0), CaptureSize::Logical),
            (Rect::new(2557.0, 0.0, 3.0, 1440.0), CaptureSize::Physical),
        ] {
            for most in [1, 7, 100, 1_000] {
                let shown = area(OUTPUT, &mode, rect, size).expect("an area");
                let mapping = shown.within(NonZeroU32::new(most)).mapping;
                let last = (
                    f64::from(mapping.width) - 0.01,
                    f64::from(mapping.height) - 0.01,
                );
                let (x, y) = mapping.to_logical(last.0, last.1).expect("on the image");
                let on = (rect.x..rect.x + rect.w).contains(&x)
                    && (rect.y..rect.y + rect.h).contains(&y);
                assert!(on, "{rect:?} at {most}: ({x}, {y})");
            }
        }
    }

    #[test]
    fn a_region_at_the_physical_size_maps_a_pixel_to_a_part_of_a_unit() {
        let mode = default_mode();
        let area = area(
            OUTPUT,
            &mode,
            Rect::new(10.0, 20.0, 100.0, 50.0),
            CaptureSize::Physical,
        )
        .expect("an area");
        assert_eq!(area.read, Rectangle::new((15, 30).into(), (150, 75).into()));
        assert_eq!((area.mapping.width, area.mapping.height), (150, 75));
        assert_eq!((area.mapping.x, area.mapping.y), (10.0, 20.0));
        let (x, y) = area.mapping.to_logical(30.0, 15.0).expect("on the image");
        assert!(
            (x - 30.0).abs() < 1e-9 && (y - 30.0).abs() < 1e-9,
            "{x} {y}"
        );
    }

    #[test]
    fn a_window_off_the_grid_widens_to_whole_units_and_is_cut_to_its_output() {
        let mode = default_mode();
        // 20 pixels from the left edge, 13.33 units; its right part off the output.
        let rect = Rect::new(20.0 / 1.5, 16.0, 3000.0, 100.0);
        let logical = area(OUTPUT, &mode, rect, CaptureSize::Logical).expect("an area");
        assert_eq!(
            (logical.mapping.x, logical.mapping.width),
            (13.0, 2560 - 13)
        );
        assert_eq!(logical.read.loc.x, 19);
        assert_eq!(logical.read.loc.x + logical.read.size.w, 3840);
        let physical = area(OUTPUT, &mode, rect, CaptureSize::Physical).expect("an area");
        assert_eq!(physical.read.loc.x, 20);
        assert_eq!(physical.mapping.width, 3820);
        assert!((physical.mapping.x - 20.0 / 1.5).abs() < 1e-9);
        assert!(
            area(
                OUTPUT,
                &mode,
                Rect::new(2600.0, 0.0, 10.0, 10.0),
                CaptureSize::Logical
            )
            .is_err()
        );
    }

    /// A scale is a whole number of 120ths (ADR-0187), so an output's last logical unit, when its
    /// pixels do not divide by its scale, still holds at least 1/120 of a pixel row: never a
    /// sliver of rounding, and a region on it is captured. `ON_THE_GRID` stays for the floating
    /// point's own error on sizes that divide exactly.
    #[test]
    fn an_outputs_last_unit_always_holds_part_of_a_pixel_row_and_is_captured() {
        let heights = (1..=512).chain([768, 1080, 1366, 1440, 2160, 3840, 4096]);
        for height in heights {
            for count in yuna_types::Scale::MIN_120THS..=yuna_types::Scale::MAX_120THS {
                let scale = f64::from(count) / 120.0;
                let mode = OutputMode::new(4, height, 60.0, scale).expect("a mode");
                let units = logical_units(&mode).1;
                let last_unit_pixels = f64::from(height) - f64::from(units - 1) * scale;
                assert!(
                    last_unit_pixels >= 1.0 / 120.0 - 1e-9,
                    "{height} pixels at {count}/120: the last unit holds {last_unit_pixels}"
                );
                let last = Rect::new(0.0, f64::from(units - 1), 1.0, 1.0);
                assert!(area(OUTPUT, &mode, last, CaptureSize::Logical).is_ok());
                assert!(area(OUTPUT, &mode, last, CaptureSize::Physical).is_ok());
            }
        }
    }

    #[test]
    fn an_output_whose_size_does_not_divide_by_its_scale_counts_its_last_unit() {
        let mode = OutputMode::new(1366, 768, 60.0, 1.5).expect("a mode");
        assert_eq!(logical_units(&mode), (911, 512));
        let area = area(
            OUTPUT,
            &mode,
            Rect::new(0.0, 0.0, 1366.0 / 1.5, 512.0),
            CaptureSize::Logical,
        )
        .expect("an area");
        assert_eq!((area.mapping.width, area.mapping.height), (911, 512));
        assert_eq!(area.read, Rectangle::from_size((1366, 768).into()));
        assert_eq!(logical_units(&default_mode()), (2560, 1440));
    }

    #[test]
    fn a_logical_pixel_averages_the_physical_pixels_it_covers() {
        // Scale 2: each logical pixel is a 2 × 2 block; here a white and a black column, then two
        // red ones, each pixel B, G, R, A.
        let mode = OutputMode::new(4, 2, 60.0, 2.0).expect("a mode");
        let area = area(
            OUTPUT,
            &mode,
            Rect::new(0.0, 0.0, 2.0, 1.0),
            CaptureSize::Logical,
        )
        .expect("an area");
        let row = [
            255u8, 255, 255, 255, 0, 0, 0, 255, 0, 0, 255, 255, 0, 0, 255, 255,
        ];
        let pixels = [row, row].concat();
        let image = image_of(&pixels, &area, 2.0);
        assert_eq!(image, vec![128, 128, 128, 255, 0, 0]);
    }

    #[test]
    fn at_scale_one_and_a_half_a_pixel_shared_by_two_units_counts_for_both() {
        // 3 physical pixels across, 2 logical units: the middle one is half in each.
        let mode = OutputMode::new(3, 3, 60.0, 1.5).expect("a mode");
        let area = area(
            OUTPUT,
            &mode,
            Rect::new(0.0, 0.0, 2.0, 2.0),
            CaptureSize::Logical,
        )
        .expect("an area");
        let row = [0u8, 0, 0, 255, 90, 60, 30, 255, 180, 120, 60, 255];
        let pixels = [row, row, row].concat();
        let image = image_of(&pixels, &area, 1.5);
        // The blue: (0 + 0.5 × 90) / 1.5 = 30; (0.5 × 90 + 180) / 1.5 = 150.
        assert_eq!(image, [[10u8, 20, 30, 50, 100, 150]; 2].concat());
    }

    #[test]
    fn a_physical_image_keeps_each_pixel_without_its_alpha() {
        let mode = OutputMode::new(2, 1, 60.0, 1.0).expect("a mode");
        let area = area(
            OUTPUT,
            &mode,
            Rect::new(0.0, 0.0, 2.0, 1.0),
            CaptureSize::Physical,
        )
        .expect("an area");
        let image = image_of(&[1, 2, 3, 255, 4, 5, 6, 255], &area, 1.0);
        assert_eq!(image, vec![3, 2, 1, 6, 5, 4]);
    }

    #[test]
    fn taps_add_up_to_one_and_stay_in_what_was_read() {
        for scale in [0.25, 1.0, 1.25, 1.5, 2.0, 3.0, 8.0] {
            let taps = axis_taps(
                3.0,
                17,
                scale,
                (3.0 * scale) as i32,
                (20.0 * scale).ceil() as usize,
            );
            for (first, weights) in &taps {
                let total: f32 = weights.iter().sum();
                assert!((total - 1.0).abs() < 1e-4, "{scale}: {total}");
                assert!(
                    first + weights.len() <= (20.0 * scale).ceil() as usize,
                    "{scale}"
                );
            }
        }
    }
}
