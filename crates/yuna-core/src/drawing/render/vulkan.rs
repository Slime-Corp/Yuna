//! Yuna's renderer (`yuna-render`) opened for the session, and what an output is drawn into. What it
//! draws are the scene's render lists: `scene/mod.rs` feeds the scene, latches it and draws
//! ([`SceneFeed::draw_frame`](crate::drawing::scene::SceneFeed::draw_frame)).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use yuna_colour::steps::BlendFormat;
use yuna_render::{
    Canvas, DeviceInfo, DmabufTarget, Frame, FrameTimes, Over, QueuePriority, Readback,
    RenderError, Renderer, Submission, Vulkan,
};
use yuna_types::{DeviceId, OutputId, PixelRect};

use super::{Device, gpu};
use crate::Error;
use crate::output::OutputMode;

/// How long a frame given to a GPU may be drawn before it is overdue (`flights.rs`), and how long the
/// manual clock, or a caller of the library's that reads pixels, waits for one.
const GPU_FRAME_BOUND: Duration = Duration::from_secs(5);

/// The same on the processor, which never hangs as a GPU may, but is slow: lavapipe compiles each
/// pipeline as it is first drawn with, which a loaded machine has lasted over 5 s.
const PROCESSOR_FRAME_BOUND: Duration = Duration::from_secs(60);

/// How long a frame of `renderer`'s may be drawn before it is overdue.
pub(crate) fn frame_bound(renderer: &Renderer) -> Duration {
    match renderer.device() {
        DeviceId::Processor => PROCESSOR_FRAME_BOUND,
        DeviceId::Gpu { .. } => GPU_FRAME_BOUND,
    }
}

/// The format an output is drawn in: 8 bits a colour, blue first in memory.
const FORMAT: BlendFormat = BlendFormat::Unorm8;

/// Opens the renderer on `device`, its pipelines compiled: no frame waits for them.
pub(crate) fn open(device: &Device) -> Result<Renderer, Error> {
    let failed = |e: RenderError| Error::Renderer(format!("cannot start Vulkan: {e}"));
    let vulkan = Vulkan::load(false).map_err(failed)?;
    let devices = vulkan.devices().map_err(failed)?;
    let device = match device {
        Device::Software => devices
            .iter()
            .find(|device| device.id == DeviceId::Processor)
            .ok_or_else(|| {
                Error::Renderer(
                    "no Vulkan 1.3 device on the processor: is Mesa's lavapipe installed, and does \
                     VK_DRIVER_FILES, if set, name it?"
                        .to_owned(),
                )
            })?,
        Device::Gpu(asked) => find_gpu(&devices, asked.as_deref())?,
    };
    // On the processor, what waits for a frame says when it ended (`flights.rs`).
    let times = match device.id {
        DeviceId::Processor => FrameTimes::Unknown,
        DeviceId::Gpu { .. } => FrameTimes::Noted,
    };
    let renderer =
        Renderer::open(&vulkan, device, &[FORMAT], QueuePriority::Normal, times).map_err(failed)?;
    if let Some(compiler) = renderer.compiler() {
        compiler.run().map_err(failed)?;
    }
    tracing::info!(device = device.name, "the renderer draws through Vulkan");
    // Yuna asks for a normal one, for agents always (ADR-0135): the one granted, so that a frame's
    // log can be weighed against a game's.
    tracing::info!(priority = ?renderer.priority(), "the renderer's GPU priority");
    Ok(renderer)
}

/// The GPU among `devices` to draw on: the one whose render node is `asked`, or the primary one
/// (ADR-0201). The node and how it was chosen go to the log.
fn find_gpu<'a>(devices: &'a [DeviceInfo], asked: Option<&Path>) -> Result<&'a DeviceInfo, Error> {
    let (gpus, nodes): (Vec<&DeviceInfo>, Vec<PathBuf>) = devices
        .iter()
        .filter_map(|device| match device.id {
            DeviceId::Gpu { major, minor } => Some((device, render_node(major, minor))),
            DeviceId::Processor => None,
        })
        .unzip();
    let (index, chosen) =
        gpu::choose(&nodes, asked, Path::new(gpu::SYS_CLASS_DRM)).map_err(|reason| {
            Error::Renderer(format!(
                "Vulkan: {reason}; does VK_DRIVER_FILES, if set, name the GPU's driver?"
            ))
        })?;
    tracing::info!(node = %nodes[index].display(), ?chosen, "the renderer's GPU");
    Ok(gpus[index])
}

/// The path of the render node of device number `major`, `minor`, as the kernel names it.
fn render_node(major: u32, minor: u32) -> PathBuf {
    let name = fs::read_link(format!("/sys/dev/char/{major}:{minor}"))
        .ok()
        .and_then(|device| device.file_name().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(format!("renderD{minor}")));
    Path::new("/dev/dri").join(name)
}

/// What an output is drawn into: one image, drawn again each frame, since an output has one frame
/// in flight at most.
#[derive(Debug)]
pub(crate) struct Target {
    pub(crate) canvas: Canvas,
    /// The output's last frame, which the image holds; none before the first, while one is drawn,
    /// and once one failed.
    pub(crate) frame: Option<Frame>,
    /// Whether the scene must give the next list whole, changed or not: the image does not hold the
    /// last one.
    pub(crate) whole_next: bool,
}

impl Target {
    /// Makes one for an output of `mode`.
    pub(crate) fn new(renderer: &Renderer, mode: OutputMode) -> Result<Target, Error> {
        Target::of_size(renderer, (mode.width(), mode.height()))
    }

    /// Makes one of `size`, in pixels.
    pub(crate) fn of_size(renderer: &Renderer, size: (u32, u32)) -> Result<Target, Error> {
        let canvas = renderer
            .canvas(size, FORMAT, 1)
            .map_err(|e| Error::Renderer(format!("cannot allocate an output's image: {e}")))?;
        Ok(Target {
            canvas,
            frame: None,
            whole_next: true,
        })
    }

    pub(crate) fn holds_a_frame(&self) -> bool {
        self.frame.is_some()
    }

    /// The image holds `frame`, done. One that lacked a client's pixels, or the memory to join a
    /// group as one picture, is shown, and the next is drawn whole.
    pub(crate) fn holds(&mut self, frame: Frame) {
        self.frame = Some(frame);
        self.whole_next = frame.missing > 0 || frame.layered;
    }

    /// The image holds no frame any more: the next is drawn whole, unless one in flight takes its
    /// place first ([`Target::holds`]).
    pub(crate) fn draw_whole(&mut self) {
        self.frame = None;
        self.whole_next = true;
    }

    /// The last frame, to lay over a copy of another image, its top-left corner at `at` there; none
    /// when it holds none.
    pub(crate) fn over(&mut self, at: (u32, u32)) -> Option<Over<'_>> {
        Some(Over {
            canvas: &mut self.canvas,
            frame: self.frame.as_ref()?,
            at,
        })
    }

    /// Gives the GPU a copy of `part` of the last frame into `into`, `over` laid over it.
    pub(crate) fn copy(
        &mut self,
        renderer: &mut Renderer,
        part: PixelRect,
        over: Option<Over<'_>>,
        into: &mut Readback,
    ) -> Result<Submission, RenderError> {
        let frame = self
            .frame
            .ok_or(RenderError::Refused("it holds no frame"))?;
        renderer.copy(&mut self.canvas, &frame, part, over, into)
    }

    /// Gives the GPU a copy of `part` of the last frame into a client's dmabuf, `into`, `over` laid
    /// over it.
    pub(crate) fn copy_to_dmabuf(
        &mut self,
        renderer: &mut Renderer,
        part: PixelRect,
        over: Option<Over<'_>>,
        into: &mut DmabufTarget,
    ) -> Result<Submission, RenderError> {
        let frame = self
            .frame
            .ok_or(RenderError::Refused("it holds no frame"))?;
        renderer.copy_to_dmabuf(&mut self.canvas, &frame, part, over, into)
    }

    /// The pixels of `part` of the last frame of output `id`, as bytes B, G, R, A, opaque, row by
    /// row from the top. Waits for the GPU: for a caller of the library's.
    pub(crate) fn read_pixels(
        &mut self,
        renderer: &mut Renderer,
        id: OutputId,
        part: PixelRect,
    ) -> Result<Vec<u8>, Error> {
        let frame = self
            .frame
            .ok_or_else(|| Error::Renderer(format!("output {} holds no frame to read", id.0)))?;
        let mut pixels = renderer
            .read(&mut self.canvas, &frame, part)
            .map_err(|e| Error::Renderer(format!("cannot read output {}: {e}", id.0)))?;
        // The renderer leaves an output's alpha unsaid.
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        Ok(pixels)
    }
}

/// `pixels`, as [`Target::read_pixels`] gives them, as bytes R, G, B, A.
pub(crate) fn red_first(mut pixels: Vec<u8>) -> Vec<u8> {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    pixels
}
