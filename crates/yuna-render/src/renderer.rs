//! The renderer: a render list drawn into a canvas, and its pixels read back.

#![expect(unsafe_code, reason = "every call of Vulkan's is unsafe")]

use std::fmt;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use ash::vk;
use drm_fourcc::DrmFormat;
use yuna_colour::description::TransferFunction;
use yuna_colour::steps::{AffineFilter, BlendFormat, BlendTarget, FinalSteps};
use yuna_colour::video::VideoCoding;
use yuna_scene::{Content, Owner, RenderList};
use yuna_types::{BufferId, DeviceId, FrameId, PixelRect};

use crate::canvas::{Blended, Canvas, Pictures, TIMES};
use crate::clock::Calibration;
use crate::copies::{DmabufTarget, Over, Piece, Pieces, Readback};
use crate::dmabuf::{Dmabuf, ImportedTo};
use crate::error::RenderError;
use crate::gpu::{
    Fault, FrameTimes, Gpu, HostBuffer, Image, LAST_WAIT, QueuePriority, Use, WHOLE_IMAGE,
};
use crate::pipelines::{
    Part, PipelineCompiler, Pipelines, STAGES, Set, picture_format, target_format,
};
use crate::plan::{
    Constants, Contents, Draw, Join, Offset, Picture, Plan, Source, Step, constants, to_clip,
};
use crate::region::intersection;
use crate::textures::{ClientBuffers, PIXEL, Textures};
use crate::vulkan::{DeviceInfo, Vulkan};

/// Draws render lists on one device, on the thread that holds it.
pub struct Renderer {
    gpu: Arc<Gpu>,
    /// What the GPU may still use; none once let go.
    held: Option<Held>,
    plan: Plan,
    barriers: Vec<vk::ImageMemoryBarrier2<'static>>,
    /// Those of one of a frame's copies into its image.
    regions: Vec<vk::ImageCopy>,
    /// The submissions made.
    submitted: u64,
    /// The device's clock against the system's, as last read; none before, or on a device that
    /// cannot tell.
    calibration: Option<Calibration>,
}

/// What the renderer's frames read, let go together once the last is done.
struct Held {
    pipelines: Arc<Pipelines>,
    textures: Textures,
}

/// A frame given to the GPU ([`Renderer::draw`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    /// The list's.
    pub id: FrameId,
    /// Which image of its canvas it is drawn into, from 0.
    pub image: usize,
    /// Whether its list was latched while the scene was locked ([`RenderList::locked`]): what shows
    /// or keeps the image keeps the mark with it.
    pub locked: bool,
    /// The draws that lacked their buffer, which could not be read or had no memory for its
    /// texture: black where they are opaque, nothing elsewhere. An entry's opaque pieces and the
    /// rest of it are two draws. The canvas's next frame is then drawn whole.
    pub missing: usize,
    /// Whether a group to draw apart was not, for want of memory for its image: its layers show
    /// through one another. The canvas's next frame is then drawn whole.
    pub layered: bool,
    /// The dmabufs imported for frames to show when it was given to the GPU, those it does not read
    /// included: a driver may have it wait for what clients draw in each ([`Renderer::forget`]).
    pub imported: usize,
    submission: u64,
}

impl Frame {
    /// What was given to the GPU for it, to wait for ([`GpuWaiter::wait`]).
    pub fn submission(&self) -> Submission {
        Submission(self.submission)
    }
}

/// Work given to the GPU by one renderer: a frame, or a copy of one. Those given later are greater,
/// and done later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Submission(pub(crate) u64);

/// What another thread than the one that draws does with a renderer's device
/// ([`Renderer::waiter`]): it waits for what was given to it, and makes memory to copy frames to. It
/// keeps the device open while it lives.
#[derive(Clone)]
pub struct GpuWaiter {
    gpu: Arc<Gpu>,
}

impl fmt::Debug for GpuWaiter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GpuWaiter").finish_non_exhaustive()
    }
}

impl GpuWaiter {
    /// Waits until the GPU is done with `submission`, one of its renderer's, `timeout` at most.
    pub fn wait(&self, submission: Submission, timeout: Duration) -> Result<(), RenderError> {
        self.gpu.wait(submission.0, timeout)
    }

    /// Makes memory for the pixels of a frame, `bytes` of it, to copy them to
    /// ([`Renderer::copy`]). The system may clear it first: milliseconds for a whole output.
    pub fn readback(&self, bytes: usize) -> Result<Readback, RenderError> {
        Readback::new(&self.gpu, bytes)
    }

    /// Whether `memory` was made on its device.
    pub fn made(&self, memory: &Readback) -> bool {
        memory.is_of(&self.gpu)
    }
}

/// How long the GPU took for a frame, and when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuTimes {
    /// When it began and ended, on the system's `CLOCK_MONOTONIC`, to some microseconds; none on a
    /// device whose clock is not told against it.
    pub span: Option<Range<Duration>>,
    /// The clients' pixels copied to their textures.
    pub copies: Duration,
    /// The entries, and the final steps.
    pub drawing: Duration,
}

/// The bytes of memory the renderer holds on its device, by what they are for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuMemory {
    /// The copies of the clients' buffers ([`Renderer::memory_of`] by client).
    pub textures: u64,
    /// The clients' dmabufs imported now: their clients' memory, read where it lies.
    pub imported: u64,
    /// The canvases' images.
    pub targets: u64,
    /// What goes to the GPU and back.
    pub transfers: u64,
}

impl GpuMemory {
    /// All the renderer took itself: what is imported is its clients'.
    pub fn total(&self) -> u64 {
        self.textures + self.targets + self.transfers
    }
}

impl fmt::Debug for Renderer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Renderer")
            .field("submitted", &self.submitted)
            .finish_non_exhaustive()
    }
}

impl Renderer {
    /// Opens `device`, to blend and to draw into images of `formats`: `Unorm8`, `Unorm10` or both.
    /// Its queue has `priority` if the driver grants it, else a normal one
    /// ([`Renderer::priority`]), and notes its frames' times if `times` says so. Its pipelines are not
    /// compiled yet ([`Renderer::compiler`]).
    pub fn open(
        vulkan: &Vulkan,
        device: &DeviceInfo,
        formats: &[BlendFormat],
        priority: QueuePriority,
        times: FrameTimes,
    ) -> Result<Renderer, RenderError> {
        if formats
            .iter()
            .any(|&format| target_format(format).is_none())
        {
            return Err(RenderError::Unsupported("16-bit floats"));
        }
        let gpu = Gpu::open(Arc::clone(&vulkan.shared), device, priority, times)?;
        let gpu = Arc::new(gpu);
        Ok(Renderer {
            held: Some(Held {
                pipelines: Arc::new(Pipelines::new(&gpu, formats)?),
                textures: Textures::new(&gpu),
            }),
            plan: Plan::new(gpu.copies),
            gpu,
            barriers: Vec::new(),
            regions: Vec::new(),
            submitted: 0,
            calibration: None,
        })
    }

    /// What compiles its pipelines but videos', for the caller to run on a thread of its own before the
    /// first frame: a frame drawn before then compiles them itself, or waits for that thread.
    pub fn compiler(&self) -> Option<PipelineCompiler> {
        self.compiler_of(Part::Images)
    }

    /// The same of those that draw videos, before the first frame that shows one.
    pub fn video_compiler(&self) -> Option<PipelineCompiler> {
        self.compiler_of(Part::Videos)
    }

    fn compiler_of(&self, part: Part) -> Option<PipelineCompiler> {
        self.held.as_ref().map(|held| PipelineCompiler {
            pipelines: Arc::clone(&held.pipelines),
            part,
        })
    }

    /// Whether its pipelines but videos' are compiled, so that a frame waits for none; or failed to,
    /// which every frame then says.
    pub fn is_ready(&self) -> bool {
        self.is_part_ready(Part::Images)
    }

    /// Whether those that draw videos are compiled. While they fail to be, videos are missing from the frames.
    pub fn is_ready_for_videos(&self) -> bool {
        self.is_part_ready(Part::Videos)
    }

    fn is_part_ready(&self, part: Part) -> bool {
        self.held
            .as_ref()
            .is_some_and(|held| held.pipelines.ready(part))
    }

    /// The device it draws on.
    pub fn device(&self) -> DeviceId {
        self.gpu.id
    }

    /// The priority of its queue, as the driver granted it.
    pub fn priority(&self) -> QueuePriority {
        self.gpu.priority
    }

    /// What waits for its frames and its copies on a thread of the caller's, while this one draws
    /// others.
    pub fn waiter(&self) -> GpuWaiter {
        GpuWaiter {
            gpu: Arc::clone(&self.gpu),
        }
    }

    /// The formats and modifiers of the dmabufs it imports; none on a device that cannot. All are
    /// as good: a pixel is read whole from each.
    pub fn dmabuf_formats(&self) -> Vec<DrmFormat> {
        self.formats(ImportedTo::Read)
    }

    /// The formats and modifiers of the dmabufs it copies frames of 8 bits into
    /// ([`Renderer::dmabuf_target`]); none on a device that cannot. The fourth byte of a pixel
    /// copied means nothing.
    pub fn dmabuf_copy_formats(&self) -> Vec<DrmFormat> {
        self.formats(ImportedTo::CopyInto)
    }

    fn formats(&self, to: ImportedTo) -> Vec<DrmFormat> {
        let importer = self.gpu.importer.as_ref();
        importer.map_or_else(Vec::new, |importer| importer.formats(to).collect())
    }

    /// Whether it can read `dmabuf`, found by importing it, and letting it go at once: its client
    /// can then be told before it shows it.
    ///
    /// Its caller answers for the file: the device, or a driver on the processor, reads it each
    /// time it draws with it, so it never shrinks and always maps.
    pub fn check_dmabuf(&self, dmabuf: &Dmabuf<'_>) -> Result<(), RenderError> {
        let held = self.held.as_ref().ok_or(RenderError::DeviceLost)?;
        held.textures.import(dmabuf).map(drop)
    }

    /// The longest side of an image it draws, in pixels.
    pub fn longest_side(&self) -> u32 {
        self.gpu.longest_side
    }

    /// Makes a canvas of `images` images, held between 1 and
    /// [`CANVAS_IMAGES`](crate::CANVAS_IMAGES), of `size` pixels, as width and height, in `format`.
    pub fn canvas(
        &self,
        size: (u32, u32),
        format: BlendFormat,
        images: usize,
    ) -> Result<Canvas, RenderError> {
        Canvas::new(&self.gpu, size, format, images)
    }

    /// Draws `list` into the image of `canvas` drawn the longest ago, and gives it to the GPU,
    /// without waiting for it. `buffers` gives the clients' pixels, copied before this returns.
    ///
    /// Only what changed since the image was last drawn is drawn again, by the lists' numbers: a
    /// list refused, or never given, is made up for by the next. A list of another view, or an
    /// older one than the image holds, draws it whole.
    ///
    /// [`RenderError::Busy`] when no image is free, or when the view blends in another format than
    /// the frames still being drawn: asked again once one is done, it is drawn.
    pub fn draw(
        &mut self,
        list: &RenderList,
        canvas: &mut Canvas,
        buffers: &mut dyn ClientBuffers,
    ) -> Result<Frame, RenderError> {
        if !Arc::ptr_eq(&self.gpu, &canvas.gpu) {
            return Err(RenderError::Foreign);
        }
        if list.size() != canvas.size {
            return Err(RenderError::WrongSize {
                list: list.size(),
                canvas: canvas.size,
            });
        }
        check_steps(list.steps())?;
        check_target(list.target())?;
        let view = Some((list.scene(), list.view()));
        if canvas.view != view {
            canvas.invalidate();
            canvas.view = view;
        }
        let done = self.gpu.done()?;
        let (at, _) = canvas
            .images
            .iter()
            .enumerate()
            .filter(|(_, image)| image.used <= done)
            .min_by_key(|(_, image)| image.used)
            .ok_or(RenderError::Busy)?;
        let drawn = self.draw_into(list, canvas, at, done, buffers);
        // What was being drawn into holds part of a frame, or lacks a client's pixels or an image.
        let whole = matches!(
            drawn,
            Ok(Frame {
                missing: 0,
                layered: false,
                ..
            })
        );
        if !whole {
            canvas.invalidate();
        }
        drawn
    }

    fn draw_into(
        &mut self,
        list: &RenderList,
        canvas: &mut Canvas,
        at: usize,
        done: u64,
        buffers: &mut dyn ClientBuffers,
    ) -> Result<Frame, RenderError> {
        let Renderer {
            gpu,
            held,
            plan,
            barriers,
            regions,
            submitted,
            calibration: _,
        } = self;
        let Held {
            pipelines,
            textures,
        } = held.as_mut().ok_or(RenderError::DeviceLost)?;
        let blend_format = list.target().format();
        let output_set = pipelines.set(target_format(canvas.format))?;
        let blend_set = pipelines.set(target_format(blend_format))?;
        let picture_set = pipelines.set(picture_format(blend_format))?;
        let stepped = *list.steps() != FinalSteps::NONE || blend_format != canvas.format;
        // 0, drawn whole, for an image of no known list, or of one that is not older.
        let age = |drawn: Option<u64>| {
            drawn
                .and_then(|drawn| list.number().checked_sub(drawn))
                .map_or(0, |age| usize::try_from(age).unwrap_or(usize::MAX))
        };
        let wanted = stepped.then_some(blend_format);
        let held = canvas.blended.as_ref().map(|blended| blended.format);
        if held.is_some() && held != wanted {
            // Only when a view's steps or target change. The frames that read it end first; without
            // steps it can wait for a later frame to let it go.
            if canvas.last_used() <= done {
                canvas.blended = None;
            } else if stepped {
                return Err(RenderError::Busy);
            }
        }
        if stepped && canvas.blended.is_none() {
            canvas.blended = Some(Blended::new(gpu, pipelines, canvas.size, blend_format)?);
        }
        let (size, canvas_format) = (canvas.size, canvas.format);
        let last_used = canvas.last_used();
        let Canvas {
            images,
            blended,
            pictures,
            ..
        } = canvas;
        let image = images.get_mut(at).ok_or(RenderError::Busy)?;
        let blended = blended.as_mut().filter(|_| stepped);

        // What to draw, and the clients' pixels it needs.
        let output_damage = list.damage(age(image.drawn));
        let blend_damage = match &blended {
            Some(blended) => list.damage(age(blended.drawn)),
            None => output_damage,
        };
        plan.make(list, blend_damage, true);
        let ready = pictures.ready(
            gpu,
            pipelines,
            &plan.pictures,
            (size, blend_format),
            (done, last_used),
        );
        let layered = match ready {
            Ok(()) => false,
            // Its layers seen through one another, rather than an output that stays as it was for as
            // long as the group shows.
            Err(RenderError::OutOfMemory) => {
                plan.make(list, blend_damage, false);
                true
            }
            Err(error) => return Err(error),
        };
        let last_rects = plan.push_region(list, output_damage);
        textures.begin(done);
        for entry in plan.entries() {
            if let Some(entry) = list.entries().get(entry) {
                textures.want(list, entry, pipelines, buffers);
            }
        }
        let submission = *submitted + 1;
        // Without memory for them all, the largest go first: their textures hold nothing, and their
        // entries are missing.
        let made = loop {
            let staging = image.staging.of_size(gpu, textures.lay_out());
            match staging.map(|staging| staging.is_some()) {
                Ok(made) => break made,
                Err(RenderError::OutOfMemory) if textures.drop_largest_copy() => {}
                Err(_) => break false,
            }
        };
        let staging = image.staging.held().filter(|_| made).map(|staging| {
            textures.fill(Some(staging.bytes_mut()), buffers);
            staging.handle
        });
        if staging.is_none() {
            textures.fill(None, buffers);
        }

        let mut record = || -> Result<usize, RenderError> {
            let bytes = plan.rects.len() * size_of_val(&[0u16; 4]);
            let rects = image.rects.of_size(gpu, bytes)?.map(|buffer| {
                write_rects(buffer, &plan.rects);
                buffer.handle
            });
            let recorder = Recorder {
                gpu,
                commands: image.commands.begin()?,
                times: image.commands.times,
                layout: pipelines.layout,
                rects: rects.unwrap_or_default(),
            };
            recorder.start();
            if let Some(staging) = staging {
                textures.record(recorder.commands, staging, submission, barriers);
            }
            textures.take_in_place(recorder.commands, submission, barriers);
            recorder.time(1);
            let (into, before) = match &blended {
                Some(blended) => (&blended.image, Before::Read(blended.drawn)),
                None => (&image.image, Before::Copied(image.drawn)),
            };
            let mut frame = Entries {
                recorder: &recorder,
                list,
                plan,
                pictures,
                pipelines,
                sets: (blend_set, picture_set),
                textures: &mut *textures,
                regions,
                submission,
                missing: 0,
                videos_failed: false,
            };
            let target = Target {
                image: into,
                size,
                before,
            };
            // The last pass reads the alpha of what is blended, which a copy leaves as it is.
            let mut written = frame.record(target, blended.is_none());
            let missing = frame.missing;
            if let Some(blended) = &blended {
                recorder.to_read(
                    blended.image.handle,
                    written,
                    vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                );
                recorder.begin(&Target {
                    image: &image.image,
                    size,
                    before: Before::Copied(image.drawn),
                });
                let steps = step_constants(list.steps(), canvas_format, size);
                recorder.draw(
                    output_set.last,
                    Some(blended.set),
                    &steps,
                    last_rects.clone(),
                );
                recorder.end();
                written = Written::Drawn;
            }
            textures.give_back(recorder.commands, barriers);
            recorder.to_read(
                image.image.handle,
                written,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            );
            recorder.time(2);
            image.commands.submit(submission)?;
            Ok(missing)
        };
        let missing = record().inspect_err(|_| textures.abandon())?;
        *submitted = submission;
        image.used = submission;
        image.drawn = Some(list.number());
        if let Some(blended) = blended {
            blended.drawn = Some(list.number());
        }
        Ok(Frame {
            id: list.frame(),
            image: at,
            locked: list.locked(),
            missing,
            layered,
            imported: textures.imported(),
            submission,
        })
    }

    /// Whether `memory` was made on its device, not on one lost before it.
    pub fn made(&self, memory: &Readback) -> bool {
        memory.is_of(&self.gpu)
    }

    /// Whether its device is known lost: some call said so ([`RenderError::DeviceLost`]). It draws
    /// nothing more, and all it was given has ended.
    pub fn is_lost(&self) -> bool {
        self.gpu.is_known_lost()
    }

    /// Whether the GPU is done with `frame`, one of this renderer's: its list may go back to its
    /// scene, its image shows it whole.
    pub fn is_done(&self, frame: &Frame) -> Result<bool, RenderError> {
        Ok(self.gpu.done()? >= frame.submission)
    }

    /// Waits until the GPU is done with `frame`, one of this renderer's, `timeout` at most.
    pub fn wait(&self, frame: &Frame, timeout: Duration) -> Result<(), RenderError> {
        self.gpu.wait(frame.submission, timeout)
    }

    /// How long the GPU took for `frame`, drawn into `canvas`, and when; none before it is done,
    /// once its image was used again, on a device that tells no time, or where none is noted
    /// ([`FrameTimes`]).
    pub fn gpu_times(
        &mut self,
        canvas: &Canvas,
        frame: &Frame,
    ) -> Result<Option<GpuTimes>, RenderError> {
        if !Arc::ptr_eq(&self.gpu, &canvas.gpu) {
            return Err(RenderError::Foreign);
        }
        let Some(clock) = &self.gpu.clock else {
            return Ok(None);
        };
        let image = match canvas.images.get(frame.image) {
            Some(image) if image.used == frame.submission && self.is_done(frame)? => image,
            _ => return Ok(None),
        };
        let mut ticks = [0u64; TIMES as usize];
        // SAFETY: the pool is this canvas's, on this device, of `TIMES` times, all written by the
        // frame, which is done; each is read as one 64-bit number.
        unsafe {
            self.gpu.device.get_query_pool_results(
                image.commands.times,
                0,
                &mut ticks,
                vk::QueryResultFlags::TYPE_64,
            )
        }
        .map_err(self.gpu.at("read a frame's times"))?;
        let [start, copied, drawn] = ticks;
        self.calibration = self.gpu.heard(clock.calibrated(self.calibration))?;
        let span = self
            .calibration
            .map(|read| clock.monotonic(&read, start)..clock.monotonic(&read, drawn));
        Ok(Some(GpuTimes {
            span,
            copies: clock.between(start, copied),
            drawing: clock.between(copied, drawn),
        }))
    }

    /// Copies the pixels `part` of `frame`, drawn into `canvas`, to `into`, `over` laid over them, if
    /// given, without waiting: they are there once the GPU is done with what this gives. The canvases
    /// may be drawn into meanwhile: the GPU copies first.
    ///
    /// [`RenderError::Redrawn`] when the image was drawn into since, [`RenderError::BadSize`] when
    /// `into` does not hold as much, [`RenderError::Busy`] while its last copy is not done.
    pub fn copy(
        &mut self,
        canvas: &mut Canvas,
        frame: &Frame,
        part: PixelRect,
        over: Option<Over<'_>>,
        into: &mut Readback,
    ) -> Result<Submission, RenderError> {
        self.copy_with((canvas, frame), part, over, |gpu, pieces, submission| {
            into.record(gpu, pieces, submission)
        })
    }

    /// Takes `dmabuf`, a client's, for frames to be copied into it
    /// ([`Renderer::copy_to_dmabuf`]); refused unless its format is one of
    /// [`Renderer::dmabuf_copy_formats`]. Its caller answers for the file as for one it draws
    /// ([`Renderer::check_dmabuf`]).
    pub fn dmabuf_target(&self, dmabuf: &Dmabuf<'_>) -> Result<DmabufTarget, RenderError> {
        DmabufTarget::new(&self.gpu, dmabuf)
    }

    /// Copies the pixels `part` of `frame`, `over` laid over them, to `into`, whose size is `part`'s,
    /// as [`Renderer::copy`] does. Once done, the buffer is its client's again.
    pub fn copy_to_dmabuf(
        &mut self,
        canvas: &mut Canvas,
        frame: &Frame,
        part: PixelRect,
        over: Option<Over<'_>>,
        into: &mut DmabufTarget,
    ) -> Result<Submission, RenderError> {
        self.copy_with((canvas, frame), part, over, |gpu, pieces, submission| {
            into.record(gpu, pieces, submission)
        })
    }

    /// Has `copy` give the GPU, as the submission it is told, a copy of `part` of the image of a
    /// frame, `over` laid over it.
    fn copy_with(
        &mut self,
        (canvas, frame): (&mut Canvas, &Frame),
        part: PixelRect,
        over: Option<Over<'_>>,
        copy: impl FnOnce(&Arc<Gpu>, Pieces<'_>, u64) -> Result<(), RenderError>,
    ) -> Result<Submission, RenderError> {
        let whole = |canvas: &Canvas| PixelRect {
            x: 0,
            y: 0,
            width: canvas.size.0,
            height: canvas.size.1,
        };
        if intersection(part, whole(canvas)) != Some(part) {
            let (width, height) = canvas.size;
            return Err(RenderError::BadSize {
                width: part.width,
                height: part.height,
                longest: width.max(height),
            });
        }
        let under = Piece {
            image: self.image_of(canvas, frame)?,
            part,
            to: (0, 0),
        };
        let over_it = match &over {
            Some(over) => {
                let image = self.image_of(over.canvas, over.frame)?;
                let placed = PixelRect {
                    x: over.at.0,
                    y: over.at.1,
                    ..whole(over.canvas)
                };
                intersection(placed, part).map(|shown| Piece {
                    image,
                    part: PixelRect {
                        x: shown.x - placed.x,
                        y: shown.y - placed.y,
                        ..shown
                    },
                    to: (shown.x - part.x, shown.y - part.y),
                })
            }
            None => None,
        };
        let submission = self.submitted + 1;
        let pieces = Pieces {
            under,
            over: over_it,
        };
        copy(&self.gpu, pieces, submission)?;
        self.submitted = submission;
        canvas.copied = submission;
        if let Some(over) = over {
            over.canvas.copied = submission;
        }
        Ok(Submission(submission))
    }

    /// The image of `canvas` that holds `frame`; refused once it was drawn into again.
    fn image_of<'a>(&self, canvas: &'a Canvas, frame: &Frame) -> Result<&'a Image, RenderError> {
        if !Arc::ptr_eq(&self.gpu, &canvas.gpu) {
            return Err(RenderError::Foreign);
        }
        let image = canvas.images.get(frame.image);
        let image = image.filter(|image| image.used == frame.submission);
        Ok(&image.ok_or(RenderError::Redrawn)?.image)
    }

    /// Reads back the pixels `part` of `frame`, drawn into `canvas`, as [`Readback::pixels`] gives
    /// them. Waits for the frame, then for the copy.
    pub fn read(
        &mut self,
        canvas: &mut Canvas,
        frame: &Frame,
        part: PixelRect,
    ) -> Result<Vec<u8>, RenderError> {
        let bytes = part.width as usize * part.height as usize * PIXEL;
        let mut readback = Readback::new(&self.gpu, bytes)?;
        let copy = self.copy(canvas, frame, part, None, &mut readback)?;
        self.gpu.wait(copy.0, LAST_WAIT)?;
        Ok(readback.pixels()?.to_vec())
    }

    /// Fails as `fault` says, from now on: for tests, which no sound device fails when asked.
    #[doc(hidden)]
    pub fn fail(&self, fault: Fault) {
        if fault == Fault::DeviceLost {
            // What a lost device used may be freed at once: nothing of this one's is left in use.
            let _ = self.gpu.wait(self.submitted, LAST_WAIT);
        }
        self.gpu.faults.ask(fault, self.submitted);
    }

    /// Lets the texture of `buffer` go: at once if the GPU is done with it, else at a later call of
    /// this or of [`draw`](Renderer::draw). Drawn again, it is made again.
    ///
    /// Its caller lets a copy go once nothing names it any more and the scene released its last
    /// use: a client that destroys a buffer does not change what a surface shows. It lets a dmabuf
    /// go as soon as nothing shows it, before the next frame: a driver may have a frame wait for
    /// what clients draw in every dmabuf imported, those it does not read included (ADR-0210).
    pub fn forget(&mut self, buffer: BufferId) {
        if let Some(held) = &mut self.held {
            held.textures.forget(buffer);
            held.textures.collect();
        }
    }

    /// Frees what it was told to forget while the GPU still read it, and that the GPU is done with
    /// now: a frame's end, which draws nothing.
    pub fn collect(&mut self) {
        if let Some(held) = &mut self.held {
            held.textures.collect();
        }
    }

    /// The memory it holds on its device.
    pub fn memory(&self) -> GpuMemory {
        GpuMemory {
            textures: self.gpu.counted(Use::Texture),
            imported: self.gpu.counted(Use::Imported),
            targets: self.gpu.counted(Use::Target),
            transfers: self.gpu.counted(Use::Transfer),
        }
    }

    /// The bytes of the copies of `owner`'s buffers.
    pub fn memory_of(&self, owner: Owner) -> u64 {
        self.held
            .as_ref()
            .map_or(0, |held| held.textures.bytes_of(owner))
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        if !self.gpu.finished_with(self.submitted) {
            // The GPU hangs with them: left allocated, never freed under it.
            std::mem::forget(self.held.take());
        }
    }
}

/// Refuses the final steps Stage 5 brings.
fn check_steps(steps: &FinalSteps) -> Result<(), RenderError> {
    if steps.display_profile.is_some() {
        return Err(RenderError::Unsupported("display profiles"));
    }
    // Yuna blends in gamma 2.2, which is then the output's encoding too.
    match steps.encoding {
        None | Some(TransferFunction::Gamma22) => Ok(()),
        Some(_) => Err(RenderError::Unsupported("an encoding but gamma 2.2")),
    }
}

/// Refuses to blend otherwise than an SDR view does, in gamma 2.2 with sRGB's primaries and white:
/// every colour is taken as it is encoded, and would show wrong in another target.
fn check_target(target: BlendTarget) -> Result<(), RenderError> {
    let sdr = BlendTarget::sdr(target.format());
    let same = (target.primaries(), target.curve(), target.white())
        == (sdr.primaries(), sdr.curve(), sdr.white());
    same.then_some(()).ok_or(RenderError::Unsupported(
        "blending in other colours than sRGB's in gamma 2.2",
    ))
}

/// The constants of `shaders/final.frag` for `steps`, into an output of `format` and `size`.
fn step_constants(steps: &FinalSteps, format: BlendFormat, size: (u32, u32)) -> Constants {
    let highest = match format {
        BlendFormat::Unorm8 => 255.0,
        BlendFormat::Unorm10 | BlendFormat::Float16 => 1_023.0,
    };
    let [red, green, blue] = steps.night_light.map_or([1.0; 3], |gains| gains.get());
    let dimming = steps.dimming.map_or(1.0, |gain| gain.get());
    let [x, y] = to_clip(size);
    // `filtered` is an integer, 0 or 1: a float of the same bits.
    let filtered = f32::from_bits(u32::from(steps.filter.is_some()));
    let mut values = vec![x, y, highest, filtered, red, green, blue, dimming];
    let filter = steps.filter.unwrap_or(AffineFilter::IDENTITY);
    values.extend(filter.rows().iter().flatten());
    constants(&values)
}

fn write_rects(buffer: &mut HostBuffer, rects: &[[u16; 4]]) {
    let into = buffer.bytes_mut().as_chunks_mut::<2>().0;
    for (two, side) in into.iter_mut().zip(rects.as_flattened()) {
        *two = side.to_ne_bytes();
    }
}

/// An image to draw into.
struct Target<'a> {
    image: &'a Image,
    /// What of it is drawn into, from its corner.
    size: (u32, u32),
    before: Before,
}

/// What an image was used for before it is drawn into again, and what is kept of its pixels.
#[derive(Clone, Copy)]
enum Before {
    /// Read by the last pass's shader, holding the list given, if known: its pixels are then kept.
    Read(Option<u64>),
    /// Copied from, by a capture, holding the list given, if known: its pixels are then kept.
    Copied(Option<u64>),
    /// Drawn into by this frame, in the area given alone, which goes on.
    Drawn(PixelRect),
    /// Copied into by this frame, which draws the rest.
    Filled,
    /// Read as a picture: what of it is drawn into, cleared first.
    Joined(PixelRect),
}

/// How a frame last wrote to an image.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Written {
    /// By a pass.
    Drawn,
    /// By copies alone.
    Copied,
}

impl Written {
    /// The stage that wrote, how it did, and how the image is then laid out.
    fn by(self) -> (vk::PipelineStageFlags2, vk::AccessFlags2, vk::ImageLayout) {
        match self {
            Written::Drawn => (
                vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
                vk::AccessFlags2::COLOR_ATTACHMENT_WRITE,
                vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
            ),
            Written::Copied => (
                vk::PipelineStageFlags2::COPY,
                vk::AccessFlags2::TRANSFER_WRITE,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            ),
        }
    }
}

/// Records one frame's commands.
struct Recorder<'a> {
    gpu: &'a Gpu,
    commands: vk::CommandBuffer,
    times: vk::QueryPool,
    layout: vk::PipelineLayout,
    rects: vk::Buffer,
}

/// What each of `Recorder`'s calls relies on: its commands are being recorded, on its device, and
/// everything they name lives until their submission is done, which its owner waits for before it
/// lets it go. What a call points at lives for the call.
impl Recorder<'_> {
    fn start(&self) {
        if self.gpu.clock.is_none() {
            return;
        }
        // SAFETY: as `Recorder` says; the pool holds `TIMES` times, read before the frame began.
        unsafe {
            self.gpu
                .device
                .cmd_reset_query_pool(self.commands, self.times, 0, TIMES);
        }
        self.time(0);
    }

    /// Notes when all that was recorded so far is done.
    fn time(&self, index: u32) {
        if self.gpu.clock.is_none() {
            return;
        }
        // SAFETY: as `Recorder` says; the queue tells the time, and `index` is one of `TIMES`,
        // written once a frame.
        unsafe {
            self.gpu.device.cmd_write_timestamp2(
                self.commands,
                vk::PipelineStageFlags2::ALL_COMMANDS,
                self.times,
                index,
            );
        }
    }

    fn barrier(&self, barrier: vk::ImageMemoryBarrier2<'_>) {
        let barriers = [barrier.subresource_range(WHOLE_IMAGE)];
        let info = vk::DependencyInfo::default().image_memory_barriers(&barriers);
        // SAFETY: as `Recorder` says.
        unsafe { self.gpu.device.cmd_pipeline_barrier2(self.commands, &info) };
    }

    /// Has copies into `image` wait for what read it last, over the list it holds, if known: it is
    /// then kept.
    fn begin_copies(&self, image: vk::Image, held: Option<u64>) {
        let (stage, access, layout) = Written::Copied.by();
        self.barrier(
            vk::ImageMemoryBarrier2::default()
                .src_stage_mask(
                    vk::PipelineStageFlags2::COPY
                        | vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
                )
                .src_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE)
                .dst_stage_mask(stage)
                .dst_access_mask(access)
                .old_layout(held.map_or(vk::ImageLayout::UNDEFINED, |_| {
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL
                }))
                .new_layout(layout)
                .image(image),
        );
    }

    /// Copies `regions` of a client's texture `from` into `into`, which [`Recorder::begin_copies`]
    /// readied.
    fn copy(&self, from: vk::Image, into: vk::Image, regions: &[vk::ImageCopy]) {
        if regions.is_empty() {
            return;
        }
        // SAFETY: as `Recorder` says; both images are laid out as said, of one format, each region
        // lies within both (`Plan::copied`), and none overlaps another where it is written.
        unsafe {
            self.gpu.device.cmd_copy_image(
                self.commands,
                from,
                self.gpu.texture_layout(),
                into,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                regions,
            );
        }
    }

    /// Starts drawing into `target`, over what it holds if that is known, and gives the area drawn
    /// into.
    fn begin(&self, target: &Target<'_>) -> PixelRect {
        let whole = PixelRect {
            x: 0,
            y: 0,
            width: target.size.0,
            height: target.size.1,
        };
        let read = (
            vk::PipelineStageFlags2::FRAGMENT_SHADER,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        );
        let copied = (
            vk::PipelineStageFlags2::COPY,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
        );
        let drawn = (
            vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
        );
        let filled = (
            vk::PipelineStageFlags2::COPY,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        );
        // Without a list, every pixel is drawn: nothing to keep.
        let kept = |list: Option<u64>| match list {
            Some(_) => vk::AttachmentLoadOp::LOAD,
            None => vk::AttachmentLoadOp::DONT_CARE,
        };
        let ((stage, layout), load, area) = match target.before {
            Before::Read(list) => (read, kept(list), whole),
            Before::Copied(list) => (copied, kept(list), whole),
            Before::Drawn(area) => (drawn, vk::AttachmentLoadOp::LOAD, area),
            Before::Filled => (filled, vk::AttachmentLoadOp::LOAD, whole),
            Before::Joined(area) => (read, vk::AttachmentLoadOp::CLEAR, area),
        };
        let wrote = match target.before {
            Before::Filled => vk::AccessFlags2::TRANSFER_WRITE,
            _ => vk::AccessFlags2::empty(),
        };
        let layout = if load == vk::AttachmentLoadOp::LOAD {
            layout
        } else {
            vk::ImageLayout::UNDEFINED
        };
        self.barrier(
            vk::ImageMemoryBarrier2::default()
                .src_stage_mask(stage | vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
                .src_access_mask(vk::AccessFlags2::COLOR_ATTACHMENT_WRITE | wrote)
                .dst_stage_mask(vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT)
                .dst_access_mask(
                    vk::AccessFlags2::COLOR_ATTACHMENT_READ
                        | vk::AccessFlags2::COLOR_ATTACHMENT_WRITE,
                )
                .old_layout(layout)
                .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                .image(target.image.handle),
        );
        // Cleared to 0, nothing drawn.
        let targets = [vk::RenderingAttachmentInfo::default()
            .image_view(target.image.view)
            .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(load)
            .store_op(vk::AttachmentStoreOp::STORE)];
        let (width, height) = target.size;
        // Within the image's sides, far below 31 bits.
        let within = vk::Rect2D::default()
            .offset(vk::Offset2D {
                x: area.x as i32,
                y: area.y as i32,
            })
            .extent(vk::Extent2D {
                width: area.width,
                height: area.height,
            });
        let info = vk::RenderingInfo::default()
            .render_area(within)
            .layer_count(1)
            .color_attachments(&targets);
        let viewport = [vk::Viewport::default()
            .width(width as f32)
            .height(height as f32)
            .max_depth(1.0)];
        let device = &self.gpu.device;
        // SAFETY: as `Recorder` says; the canvas is within the device's sides, the image just laid
        // out to be drawn into.
        unsafe {
            device.cmd_begin_rendering(self.commands, &info);
            device.cmd_set_viewport(self.commands, 0, &viewport);
            device.cmd_set_scissor(self.commands, 0, &[within]);
            // A frame of no rectangle draws nothing, and has no buffer of them.
            if self.rects != vk::Buffer::null() {
                device.cmd_bind_vertex_buffers(self.commands, 0, &[self.rects], &[0]);
            }
        }
        area
    }

    fn end(&self) {
        // SAFETY: as `Recorder` says; `begin` began the rendering this ends.
        unsafe { self.gpu.device.cmd_end_rendering(self.commands) };
    }

    /// Has what reads `image` next, laid out as `layout`, wait for what was `written` into it.
    fn to_read(&self, image: vk::Image, written: Written, layout: vk::ImageLayout) {
        let (from, wrote, held) = written.by();
        let (stage, access) = if layout == vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL {
            (
                vk::PipelineStageFlags2::FRAGMENT_SHADER,
                vk::AccessFlags2::SHADER_SAMPLED_READ,
            )
        } else {
            (
                vk::PipelineStageFlags2::COPY,
                vk::AccessFlags2::TRANSFER_READ,
            )
        };
        self.barrier(
            vk::ImageMemoryBarrier2::default()
                .src_stage_mask(from)
                .src_access_mask(wrote)
                .dst_stage_mask(stage)
                .dst_access_mask(access)
                .old_layout(held)
                .new_layout(layout)
                .image(image),
        );
    }

    /// Draws `rects` through `pipeline`.
    fn draw(
        &self,
        pipeline: vk::Pipeline,
        texture: Option<vk::DescriptorSet>,
        constants: &Constants,
        rects: Range<u32>,
    ) {
        if rects.is_empty() {
            return;
        }
        let device = &self.gpu.device;
        let graphics = vk::PipelineBindPoint::GRAPHICS;
        // SAFETY: as `Recorder` says; the pipeline is compiled for the target's format and for this
        // layout, whose set and constants are bound before it draws; the rectangles are in the
        // buffer bound.
        unsafe {
            device.cmd_bind_pipeline(self.commands, graphics, pipeline);
            if let Some(texture) = texture {
                device.cmd_bind_descriptor_sets(
                    self.commands,
                    graphics,
                    self.layout,
                    0,
                    &[texture],
                    &[],
                );
            }
            device.cmd_push_constants(self.commands, self.layout, STAGES, 0, constants);
            device.cmd_draw(self.commands, 4, rects.end - rects.start, 0, rects.start);
        }
    }
}

/// Records a plan's steps into its target, and the pictures they join into their images.
struct Entries<'a> {
    recorder: &'a Recorder<'a>,
    list: &'a RenderList,
    plan: &'a Plan,
    pictures: &'a Pictures,
    pipelines: &'a Pipelines,
    /// The pipelines of the target, and of the pictures, but for videos'.
    sets: (&'a Set, &'a Set),
    textures: &'a mut Textures,
    regions: &'a mut Vec<vk::ImageCopy>,
    submission: u64,
    /// The draws that lacked their buffer.
    missing: usize,
    /// Whether videos' pipelines failed to compile in this frame, which tries no more: a first video of
    /// two draws would use up the tries.
    videos_failed: bool,
}

impl Entries<'_> {
    /// Records the whole plan, back to front over black, into `target`: what can be copied is first,
    /// if `copying`, then the rest is drawn. Gives how the target was written to last.
    fn record(&mut self, mut target: Target<'_>, copying: bool) -> Written {
        let steps = self.plan.steps.len();
        if copying && self.plan.copies {
            let copied = self.copy(&target);
            if copied > 0 {
                if copied == steps && self.plan.black.is_empty() {
                    return Written::Copied;
                }
                target.before = Before::Filled;
            }
        }
        self.steps(0..steps, target, self.sets.0, self.plan.black.clone());
        Written::Drawn
    }

    /// Copies into `target` each draw that can be, and gives how many were.
    fn copy(&mut self, target: &Target<'_>) -> usize {
        let layers = vk::ImageSubresourceLayers::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .layer_count(1);
        let mut copied = 0;
        let plan = self.plan;
        for step in &plan.steps {
            let Step::Draw(draw) = step else { continue };
            let Some((from, [x, y])) = self.copied(draw, target.image.format) else {
                continue;
            };
            if copied == 0 {
                let (Before::Copied(held) | Before::Read(held)) = target.before else {
                    return 0;
                };
                self.recorder.begin_copies(target.image.handle, held);
            }
            copied += 1;
            let rects = draw.rects.start as usize..draw.rects.end as usize;
            self.regions.clear();
            for &[left, top, width, height] in plan.rects.get(rects).unwrap_or(&[]) {
                let (left, top) = (i32::from(left), i32::from(top));
                let at = |x: i32, y: i32| vk::Offset3D { x, y, z: 0 };
                self.regions.push(
                    vk::ImageCopy::default()
                        .src_subresource(layers)
                        .src_offset(at(left + x, top + y))
                        .dst_subresource(layers)
                        .dst_offset(at(left, top))
                        .extent(vk::Extent3D {
                            width: width.into(),
                            height: height.into(),
                            depth: 1,
                        }),
                );
            }
            self.recorder.copy(from, target.image.handle, self.regions);
        }
        copied
    }

    /// The image `draw` is copied from into one of `format`, and what takes its pixels to the texels
    /// there; none when it is drawn, or lacks its buffer.
    fn copied(&mut self, draw: &Draw, format: vk::Format) -> Option<(vk::Image, Offset)> {
        let offset = self.plan.copied(draw)?;
        let Source::Entry(entry) = draw.source else {
            return None;
        };
        let Content::Buffer { buffer, .. } = self.list.entries().get(entry)?.content else {
            return None;
        };
        let image = self.textures.use_image(buffer, format, self.submission)?;
        Some((image, offset))
    }

    /// Records `steps`, back to front over `black`, into `target`, of `set`'s format.
    ///
    /// A picture is drawn into its image before what joins it: before the target's own drawing
    /// begins for the first, and in the midst of it for each after, since they share the image.
    fn steps(&mut self, steps: Range<usize>, mut target: Target<'_>, set: &Set, black: Range<u32>) {
        let plan = self.plan;
        let pictures = |end: usize| {
            let steps = plan.steps.get(steps.start..end).unwrap_or(&[]);
            steps.iter().rev().find_map(|step| match step {
                Step::Picture(picture) => Some(picture),
                Step::Draw(_) => None,
            })
        };
        let first = pictures(steps.end);
        if let Some(picture) = first {
            self.picture(picture);
        }
        let filled = matches!(target.before, Before::Filled);
        target.before = Before::Drawn(self.recorder.begin(&target));
        let [x, y] = to_clip(target.size);
        let replace = set.entry(Contents::Fill, Join::Replace);
        let recorder = self.recorder;
        if let Some(replace) = replace {
            recorder.draw(
                replace,
                None,
                &constants(&[x, y, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]),
                black,
            );
        }
        let mut end = steps.end;
        // The content of the picture being joined, drawn already.
        let mut content = None;
        while end > steps.start {
            end -= 1;
            match plan.steps.get(end) {
                Some(Step::Picture(picture)) => {
                    if !first.is_some_and(|first| std::ptr::eq(first, picture)) {
                        recorder.end();
                        self.picture(picture);
                        recorder.begin(&target);
                    }
                    content = Some(picture.content.clone());
                }
                Some(Step::Draw(draw))
                    if filled && self.copied(draw, target.image.format).is_some() => {}
                Some(Step::Draw(draw)) => self.draw(draw, target.size, set),
                None => {}
            }
            if let Some(skipped) = content.take_if(|content| content.end >= end) {
                end = skipped.start;
            }
        }
        recorder.end();
    }

    /// Draws `picture` into its image, and leaves it to be read.
    fn picture(&mut self, picture: &Picture) {
        let Some(image) = self.pictures.image(picture.depth) else {
            return;
        };
        let target = Target {
            image: &image.image,
            size: image.size(),
            before: Before::Joined(picture.area),
        };
        self.steps(picture.content.clone(), target, self.sets.1, 0..0);
        self.recorder.to_read(
            image.image.handle,
            Written::Drawn,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        );
    }

    /// Draws `draw` into a target of `size` pixels and of `set`'s format.
    fn draw(&mut self, draw: &Draw, size: (u32, u32), set: &Set) {
        let entry = match draw.source {
            Source::Entry(entry) => self.list.entries().get(entry),
            Source::Picture { .. } => None,
        };
        let texture = match (draw.source, entry.map(|entry| &entry.content)) {
            (Source::Picture { depth, .. }, _) => {
                let image = self.pictures.image(depth);
                image.map(|image| (Some(image.set), None))
            }
            (Source::Entry(_), Some(Content::Fill(_))) => Some((None, None)),
            (Source::Entry(_), Some(Content::Buffer { buffer, .. })) => {
                let used = self.textures.use_set(*buffer, self.submission);
                let coding =
                    || entry.map_or_else(VideoCoding::default, |it| self.list.video_coding(it));
                used.map(|(set, video)| (Some(set), video.map(|format| format.numbers(coding()))))
            }
            (Source::Entry(_), None) => None,
        };
        let recorder = self.recorder;
        let shown = texture.and_then(|(texture, video)| {
            let (contents, constants) = draw.shown(entry, video, size)?;
            let pipeline = match video {
                Some(_) if self.videos_failed => None,
                Some(_) => {
                    let pipeline = self.pipelines.video(set.format, contents, draw.join);
                    self.videos_failed = pipeline.is_none();
                    pipeline
                }
                None => set.entry(contents, draw.join),
            };
            Some((pipeline?, texture, constants))
        });
        match shown {
            Some((pipeline, texture, constants)) => {
                recorder.draw(pipeline, texture, &constants, draw.rects.clone());
            }
            // The scene counts on what lies behind its opaque pieces not to show.
            None => {
                self.missing += 1;
                if draw.solid
                    && let Some(pipeline) = set.entry(Contents::Fill, draw.join)
                {
                    recorder.draw(pipeline, None, &draw.black(size), draw.rects.clone());
                }
            }
        }
    }
}
