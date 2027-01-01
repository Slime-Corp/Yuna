//! The drawing and the captures, a part of the core apart, which alone reaches what it holds.
//!
//! [`State`](crate::state::State) keeps it as two fields, [`Drawing`] and [`Captures`], whose own
//! are private to this folder: the compiler refuses a protocol module that would reach the
//! renderer or a queue of captures. The rest of the core tells it what went or changed by the
//! methods below, and asks for frames and captures by those that its modules give `State`. It
//! reads the rest of `State` to draw it: the layout, the outputs, the windows and their surfaces.
//!
//! - `frames.rs`: the frame loop; `flights.rs`: a frame from its drawing to its end;
//! - `scene/`: what each frame shows, fed to `yuna-scene`; `render.rs`: the renderer, on Vulkan;
//! - `recovery.rs`: what follows a frame that failed, or a GPU lost;
//! - `capture.rs`: the captures asked; `captures_out.rs` and `capture_task.rs`: their copies;
//!   `changes.rs`: what is drawn again of what a capture showed; `at_pointer.rs`: the cursor and a
//!   drag's icon, for those that ask them, and `named_cursors.rs`: the cursor's pictures, from the theme;
//! - `fences.rs`: when a client's buffer is drawn; `video_pipelines.rs`: when a video can be.

use yuna_clock::ClockMode;
use yuna_render::{Dmabuf, GpuMemory, RenderError, Renderer};
use yuna_types::{DeviceId, OutputId, PixelRect};

use crate::Error;
use crate::clock::Clock;
use crate::output::OutputMode;
use crate::state::State;
use crate::wlr_screencopy::WlrFrame;

use at_pointer::Shown;
use capture::{CaptureTicket, PendingCapture, WatchedFrame};
use captures_out::{CapturesOut, ClientEnd};
use changes::{Watch, Watches};
use flights::FramesOut;
use frames::{FrameLists, Telling, UnshownFrames};
use named_cursors::NamedCursors;
use recovery::Recovery;
use render::{Device, Target};
use scene::SceneFeed;
use video_pipelines::VideoPipelines;

pub(crate) mod at_pointer;
pub(crate) mod capture;
pub(crate) mod capture_task;
pub(crate) mod captures_out;
pub(crate) mod changes;
pub(crate) mod fences;
pub(crate) mod flights;
pub(crate) mod frames;
pub(crate) mod named_cursors;
pub(crate) mod recovery;
pub(crate) mod render;
pub(crate) mod scene;
pub(crate) mod video_pipelines;

/// A hook run when a frame's drawing has ended, before Yuna reads the time it ended at.
type DrawHook = Box<dyn FnMut(&mut Clock)>;

/// A hook run just before the renderer imports a client's dmabuf, once Yuna's checks took it.
type DmabufImportHook = Box<dyn FnMut()>;

/// The renderer, what it is fed, and the frames it draws.
pub(crate) struct Drawing {
    renderer: Box<Renderer>,
    /// The scene, whose lists the renderer draws; none while it is out, reading the state
    /// (`scene/mod.rs`).
    scene_feed: Option<SceneFeed>,
    /// The lists each refresh fills anew (`frames.rs`).
    frame_lists: FrameLists,
    /// The surfaces of no window that no output shows, the lock's and those of X11 windows that Yuna never
    /// shows, waiting to be called back (`frames.rs`).
    unshown_frames: UnshownFrames,
    /// What the windows are looked up in after an arrangement (`frames.rs`).
    telling: Telling,
    /// The frames the GPU draws, beside those their outputs hold (`flights.rs`).
    frames_out: FramesOut,
    /// What was tried since the last frame drawn, of what failed (`recovery.rs`).
    recovery: Recovery,
    pub(crate) video_pipelines: VideoPipelines,
    /// Whether a window closed, a surface or a dmabuf's buffer was destroyed, a commit changed a
    /// surface's buffer or a frame ended since the last round: the textures of what nothing shows
    /// any more wait to be freed, and dmabufs to go back to their clients.
    buffers_changed: bool,
    draw_hook: Option<DrawHook>,
    dmabuf_import_hook: Option<DmabufImportHook>,
}

impl Drawing {
    /// Draws through `renderer`, opened on `device`; nothing before [`Drawing::feed_scene`].
    pub(crate) fn new(renderer: Box<Renderer>, device: &Device) -> Drawing {
        Drawing {
            renderer,
            scene_feed: None,
            frame_lists: FrameLists::default(),
            unshown_frames: UnshownFrames::default(),
            telling: Telling::default(),
            frames_out: FramesOut::new(),
            recovery: Recovery::new(device.clone()),
            video_pipelines: VideoPipelines::default(),
            buffers_changed: false,
            draw_hook: None,
            dmabuf_import_hook: None,
        }
    }

    /// Makes the scene, which reads the clients' dmabufs as made for `device`, and checks each of
    /// its frames if `is_checked`.
    pub(crate) fn feed_scene(&mut self, device: DeviceId, is_checked: bool) {
        let longest_side = self.renderer.longest_side();
        self.scene_feed = Some(SceneFeed::new(longest_side, device, is_checked));
    }

    pub(crate) fn set_draw_hook(&mut self, hook: DrawHook) {
        self.draw_hook = Some(hook);
    }

    pub(crate) fn set_dmabuf_import_hook(&mut self, hook: DmabufImportHook) {
        self.dmabuf_import_hook = Some(hook);
    }

    /// The longest side of an image that the renderer draws, in pixels.
    pub(crate) fn longest_side(&self) -> u32 {
        self.renderer.longest_side()
    }

    /// The bytes that the renderer holds.
    pub(crate) fn memory(&self) -> GpuMemory {
        self.renderer.memory()
    }

    /// An image of `mode`'s size, for an output to be drawn into.
    pub(crate) fn target(&self, mode: OutputMode) -> Result<Target, Error> {
        Target::new(&self.renderer, mode)
    }

    /// Has the renderer import `dmabuf`, a client's new one, and let it go, or says why it cannot.
    pub(crate) fn check_dmabuf(&mut self, dmabuf: &Dmabuf<'_>) -> Result<(), RenderError> {
        if let Some(hook) = &mut self.dmabuf_import_hook {
            hook();
        }
        self.renderer.check_dmabuf(dmabuf)
    }

    /// A client made a video's buffer: the renderer can draw one soon.
    pub(crate) fn video_made(&mut self, clock: ClockMode) {
        self.video_pipelines.need(&self.renderer, clock);
    }

    /// Whether the renderer draws a video without compiling anything.
    pub(crate) fn is_ready_for_videos(&self) -> bool {
        self.renderer.is_ready_for_videos()
    }

    /// A window closed, or a commit changed a buffer: what nothing shows any more is let go at the
    /// round's end ([`Drawing::release_textures`]).
    pub(crate) fn contents_changed(&mut self) {
        self.buffers_changed = true;
    }

    pub(crate) fn output_removed(&mut self, output: OutputId) {
        if let Some(feed) = &mut self.scene_feed {
            feed.output_removed(output);
        }
    }

    /// Frees the renderer's textures of the surfaces and dmabufs that went since the last round,
    /// without drawing. A frame frees them too, but nothing draws for a hidden window that closes,
    /// and its textures would stay in memory at rest. Also lets go of each dmabuf a
    /// commit of this round gives back to its client, before the client is told: a frame of another
    /// output, or a capture, could else wait for what it draws there (ADR-0210).
    pub(crate) fn release_textures(&mut self) {
        if !std::mem::take(&mut self.buffers_changed) {
            return;
        }
        if let Some(feed) = &mut self.scene_feed {
            feed.release_textures(&mut self.renderer);
        }
        self.renderer.collect();
    }
}

/// The captures asked, copied and done, agents' and clients'.
pub(crate) struct Captures {
    /// Those waiting for their memory, or their output's refresh (`capture.rs`).
    pending: Vec<PendingCapture>,
    /// Those the GPU copies (`captures_out.rs`).
    out: CapturesOut,
    /// The agents' copied or failed, until the compositor's user takes them.
    done: Vec<(CaptureTicket, Result<WatchedFrame, String>)>,
    /// Who watches what is drawn again (`changes.rs`).
    watches: Watches,
    /// The cursors that programs name, for the captures that ask what shows at the pointer.
    named: NamedCursors,
    /// The next agent's capture's ticket: tickets increase and are never reused.
    next_ticket: u64,
}

impl Captures {
    /// Captures of what `drawing` draws; none yet.
    pub(crate) fn new(drawing: &Drawing) -> Captures {
        Captures {
            pending: Vec::new(),
            out: CapturesOut::new(&drawing.renderer),
            done: Vec::new(),
            watches: Watches::default(),
            named: NamedCursors::default(),
            next_ticket: 1,
        }
    }

    /// Shows the cursors that programs name as `named` says.
    pub(crate) fn show_named_cursors(&mut self, named: NamedCursors) {
        self.named = named;
    }

    /// How many wait for their memory or their output's refresh.
    pub(crate) fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Watches what is drawn again of `output`, or of `part` of it, from its next frame on.
    pub(crate) fn watch(&mut self, output: OutputId, part: Option<PixelRect>) -> Watch {
        self.watches.watch(output, part)
    }

    /// Abandons the copies of the clients' frames that `are_they` names, and gives those frames:
    /// their buffers are their clients' again.
    pub(crate) fn abandon(&mut self, are_they: impl Fn(&ClientEnd) -> bool) -> Vec<ClientEnd> {
        self.out.abandon(are_they)
    }

    /// The pictures of `request`'s manager, of its region, still being copied, the newest last.
    pub(crate) fn copied_for(&self, request: &WlrFrame) -> impl DoubleEndedIterator<Item = &Shown> {
        self.out.copied_for(request)
    }
}

impl State {
    /// The pixels of `region` of the last frame of the output at `index`, as
    /// [`Target::read_pixels`] gives them.
    pub(crate) fn read_pixels(
        &mut self,
        index: usize,
        region: PixelRect,
    ) -> Result<Vec<u8>, Error> {
        let output = &mut self.outputs[index];
        let renderer = &mut self.drawing.renderer;
        output.target.read_pixels(renderer, output.id, region)
    }
}
