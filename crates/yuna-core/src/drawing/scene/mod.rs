//! Yuna's scene ([`yuna_scene`]), fed at each refresh of an output what it shows
//! ([ADR-0205](../../../../../docs/adr/0205-the-scene-fed-from-each-frame-and-checked-against-smithays.md)).
//! Its render list is the frame: [`SceneFeed::draw_frame`] latches it and gives it to the GPU; what
//! the GPU then reads is held until it is done ([`GivenFrame`], `flights.rs`).
//!
//! The parts:
//!
//! - `picture.rs`: what one output shows, in plain values;
//! - `read.rs`: writes that picture from Yuna's state and Smithay's, and names the buffers;
//! - `tree.rs`: changes the scene from one picture to the next, by one batch of what changed;
//! - `copies.rs`: what the renderer reads of the clients' buffers, copied or in place;
//! - `check/`: in the tests, compares each render list with what Smithay makes of the same frame.
//!
//! Each output has a root of its own in the one scene, and a view of it: a window that goes from
//! one output to another gets new nodes there. Only what an output shows has nodes.

mod check;
mod copies;
mod picture;
mod read;
mod tree;

pub(crate) use read::{SurfaceShown, shown_in};

use rustc_hash::FxHashMap;
use wayland_server::protocol::wl_buffer::WlBuffer;
use wayland_server::protocol::wl_surface::WlSurface;
use yuna_colour::steps::{BlendFormat, BlendTarget};
use yuna_colour::video::VideoCoding;
use yuna_motion::Drawn;
use yuna_render::{Frame, RenderError, Renderer};
use yuna_scene::{
    Batch, Damage, Effects, Inert, Latch, NodeState, Refusal, RenderList, Scene, SceneId, ViewId,
    ViewRefusal,
};
use yuna_types::{DeviceId, OutputId, PixelRect};

use crate::Error;
use crate::drawing::Drawing;
use crate::drawing::at_pointer::AtPointer;
use crate::drawing::flights::{no_room_for_a_frame, overdue_frame};
use crate::drawing::frames::FailedDrawings;
use crate::drawing::render::{self, Target};
use crate::explicit_sync::ExplicitSync;
use crate::state::State;
use crate::xwayland::ShownMenus;

use check::{Checked, FrameCheck};
use picture::Picture;
use read::{HeldBuffers, Reader};
use tree::{Fed, OutputTree, Shape};

/// The scene, what feeds it, and what checks its lists.
#[derive(Debug)]
pub(crate) struct SceneFeed {
    scene: Scene,
    batch: Batch,
    effects: Effects,
    trees: FxHashMap<OutputId, OutputTree>,
    /// Whether the scene is locked: it then draws the lock's nodes alone, whatever else it was fed.
    is_locked: bool,
    reader: Reader,
    /// Checks each list, in the tests ([`Config::check_scene`](crate::Config::check_scene)).
    check: Option<FrameCheck>,
    /// What every output blends into.
    target: BlendTarget,
    /// The surfaces of the picture being fed, in its order: what the check finds Smithay's
    /// elements by.
    surfaces: Vec<WlSurface>,
    /// What shows at the pointer, as last read: empty but while it is drawn for captures.
    at_pointer: Picture,
    /// The nodes past a bound, so that a client that keeps making some logs a few lines.
    past_bounds: FailedDrawings,
    /// The batches the scene refused, so that a bug met at each frame logs a few lines.
    refused: FailedDrawings,
    /// The buffers not drawn, unread or too large, so that one met at each frame logs a few lines.
    undrawn: FailedDrawings,
    too_large: FailedDrawings,
}

/// A frame given to the GPU, with what it may still read of Yuna's and its clients'.
#[derive(Debug)]
pub(crate) struct GivenFrame {
    pub frame: Frame,
    /// How many rectangles were damaged.
    pub damaged: usize,
    list: RenderList,
    /// The dmabufs it shows: released to its client, one would be drawn in while the renderer still
    /// reads it. What was copied needs no such care.
    _dmabufs: HeldBuffers,
}

/// Why output `id` has no new frame: `error`, the renderer's.
pub(crate) fn not_drawn(id: OutputId, error: RenderError) -> Error {
    Error::Renderer(format!("cannot draw output {}: {error}", id.0))
}

/// Why output `id` has no new frame: `why`, on the scene's side.
fn no_frame(id: OutputId, why: impl std::fmt::Debug) -> Error {
    Error::Renderer(format!(
        "the scene has no frame of output {}: {why:?}",
        id.0
    ))
}

impl SceneFeed {
    /// One for a renderer that draws buffers with no side over `longest_side`, and dmabufs for
    /// `device`. `is_checked` has its lists checked.
    pub(crate) fn new(longest_side: u32, device: DeviceId, is_checked: bool) -> SceneFeed {
        SceneFeed {
            // A Yuna has one scene, whose lists never leave its feed.
            scene: Scene::new(SceneId(0)),
            batch: Batch::new(),
            effects: Effects::new(),
            trees: FxHashMap::default(),
            is_locked: false,
            reader: Reader::new(longest_side, device),
            check: is_checked.then(|| FrameCheck::new(longest_side)),
            target: BlendTarget::sdr(BlendFormat::Unorm8),
            surfaces: Vec::new(),
            at_pointer: Picture::default(),
            past_bounds: FailedDrawings::default(),
            refused: FailedDrawings::default(),
            undrawn: FailedDrawings::default(),
            too_large: FailedDrawings::default(),
        }
    }

    /// Forgets `surface`, which its client destroyed.
    pub(crate) fn surface_destroyed(&mut self, surface: &WlSurface) {
        self.reader.surface_destroyed(surface);
    }

    /// The client of `surface` says `coding` of the videos that it shows, from now on.
    pub(crate) fn surface_coded(&mut self, surface: &WlSurface, coding: VideoCoding) {
        self.reader.surface_coded(surface, coding);
    }

    /// Forgets the content of `surface`, whose client took its buffer away.
    pub(crate) fn surface_emptied(&mut self, surface: &WlSurface) {
        self.reader.surface_emptied(surface);
    }

    /// Forgets the name of `buffer`, which its client destroyed.
    pub(crate) fn buffer_destroyed(&mut self, buffer: &WlBuffer) {
        self.reader.buffer_destroyed(buffer);
    }

    /// Takes `output`, removed, out of the scene.
    pub(crate) fn output_removed(&mut self, output: OutputId) {
        if let Some(check) = &mut self.check {
            check.output_removed(output);
        }
        if let Some(tree) = self.trees.remove(&output) {
            tree.remove(&mut self.scene, &mut self.batch, &mut self.effects);
        }
    }

    /// Takes back `given`, which the GPU is done with: its buffers may go back to their clients.
    pub(crate) fn take_back(&mut self, given: GivenFrame) {
        self.scene.return_list(given.list, &mut self.effects);
    }

    /// Lets go the renderer's copies of the contents nothing shows any more, and the dmabufs it
    /// imported that nothing shows or that their clients got back.
    pub(crate) fn release_textures(&mut self, renderer: &mut Renderer) {
        let scene = &self.scene;
        self.reader.forget_ended(
            |name| scene.buffer_uses(name) > 0,
            |name| renderer.forget(name),
        );
    }

    /// Feeds the scene what output `index` of `state` shows at this refresh, `shown` and `menus`.
    fn feed(
        &mut self,
        state: &State,
        index: usize,
        shown: (&[Drawn], &ShownMenus),
    ) -> Result<Fed, ViewRefusal> {
        let output = &state.outputs[index];
        let shape = Shape {
            width: output.mode.width(),
            height: output.mode.height(),
            scale: output.mode.scale(),
        };
        let tree = self
            .trees
            .entry(output.id)
            .or_insert_with(|| OutputTree::new(shape, render::BACKGROUND, self.target));
        self.surfaces.clear();
        let picture = tree.next_picture();
        self.reader
            .read(state, output, shown, picture, &mut self.surfaces);
        let fed = tree.feed(shape, &mut self.scene, &mut self.batch, &mut self.effects);
        self.log_past_bounds(state);
        fed
    }

    /// Draws what changed of output `index` of `state`, which shows `shown` and `menus`: the frame
    /// given to the GPU, which is not waited for, or none when nothing was damaged. The output has no
    /// frame in flight.
    fn draw_frame(
        &mut self,
        state: &mut State,
        index: usize,
        shown: (&[Drawn], &ShownMenus),
    ) -> Result<Option<GivenFrame>, Error> {
        let id = state.outputs[index].id;
        self.feed_to_draw(state, index, shown)?;
        let view = self
            .view_of(id)
            .ok_or_else(|| no_frame(id, "it has no view"))?;
        let output = &state.outputs[index];
        let whole = output.target.whole_next;
        if whole {
            self.scene.draw_whole(view).map_err(|e| no_frame(id, e))?;
        }
        let latch = self.scene.latch(view, output.frame, &mut self.effects);
        if let Ok(latch) = &latch {
            self.check_latched(state, index, shown, latch, whole);
        }
        let renderer = &mut state.drawing.renderer;
        // Before the frame is given to the GPU, which would have it wait for whoever draws in a
        // dmabuf still imported (ADR-0210).
        self.release_textures(renderer);
        if matches!(latch, Ok(Latch::List(_)))
            && state.waits.note_unfinished(self.reader.copies().shown())
        {
            state.counters.frames_with_unfinished_images += 1;
        }
        let drawn = match latch {
            Ok(Latch::List(list)) => {
                let target = &mut state.outputs[index].target;
                self.draw_list((renderer, &state.explicit_sync), target, id, list)
            }
            Ok(Latch::Unchanged) => Ok(None),
            Ok(Latch::Busy) => Err(no_frame(id, "its last list is still out")),
            Err(e) => Err(no_frame(id, e)),
        }?;
        if let Some(given) = &drawn
            && let Frame {
                missing, layered, ..
            } = given.frame
            && (missing > 0 || layered)
            && let Some(not_logged) = self.undrawn.failed(state.clock.now())
        {
            tracing::warn!(
                output = id.0,
                missing,
                layered,
                since_last_line = not_logged,
                "a frame lacks buffers that could not be read or had no memory, or, layered, the \
                 memory to fade or round a window as one picture"
            );
        }
        Ok(drawn)
    }

    /// Locks or unlocks the scene as `state` is, in a batch of its own, which no change of a picture may
    /// have refused. A feed made anew, after a GPU was lost, is locked here too.
    fn follow_lock(&mut self, state: &State) -> Result<(), Refusal> {
        let is_locked = state.is_locked();
        if self.is_locked != is_locked {
            self.batch.clear();
            self.batch.set_locked(is_locked);
            self.scene.apply(&self.batch, &mut self.effects)?;
            self.is_locked = is_locked;
        }
        Ok(())
    }

    /// Feeds the scene the frame of output `index` of `state`. A batch the scene refused, then took
    /// whole, is logged: the frame is right all the same.
    fn feed_to_draw(
        &mut self,
        state: &State,
        index: usize,
        shown: (&[Drawn], &ShownMenus),
    ) -> Result<(), Error> {
        let id = state.outputs[index].id;
        self.follow_lock(state)
            .map_err(|refusal| no_frame(id, refusal))?;
        let fed = self.feed(state, index, shown);
        // What the scene refuses is a bug of this feed: in the tests, it fails the test.
        assert!(
            self.check.is_none() || matches!(fed, Ok(Fed::Applied)),
            "the scene refused output {}'s frame: {fed:?}",
            id.0
        );
        match fed {
            Ok(Fed::Applied) => Ok(()),
            Ok(Fed::Rebuilt {
                refusal,
                again: None,
            }) => {
                if let Some(not_logged) = self.refused.failed(state.clock.now()) {
                    tracing::error!(
                        ?refusal,
                        output = id.0,
                        since_last_line = not_logged,
                        "the scene refused a frame's changes, and was fed it whole"
                    );
                }
                Ok(())
            }
            Ok(Fed::Rebuilt {
                again: Some(refusal),
                ..
            }) => Err(no_frame(id, refusal)),
            Err(refusal) => Err(no_frame(id, refusal)),
        }
    }

    /// Has the GPU draw `list`, output `id`'s, into `target`, which holds no frame from here until
    /// that one is done; none when `list` damages nothing.
    fn draw_list(
        &mut self,
        (renderer, explicit_sync): (&mut Renderer, &ExplicitSync),
        target: &mut Target,
        id: OutputId,
        list: RenderList,
    ) -> Result<Option<GivenFrame>, Error> {
        let damaged = match list.damage(1) {
            Damage::Whole => 1,
            Damage::Rects(rects) => rects.len(),
        };
        if damaged == 0 {
            self.scene.return_list(list, &mut self.effects);
            return Ok(None);
        }
        target.draw_whole();
        match renderer.draw(&list, &mut target.canvas, self.reader.copies()) {
            Ok(frame) => {
                // No client's request was read since the frame was fed: its surfaces still hold
                // what it shows.
                let _dmabufs = HeldBuffers::dmabufs_of(&self.surfaces, explicit_sync);
                Ok(Some(GivenFrame {
                    frame,
                    damaged,
                    list,
                    _dmabufs,
                }))
            }
            Err(error) => {
                self.scene.return_list(list, &mut self.effects);
                Err(not_drawn(id, error))
            }
        }
    }

    /// Has the GPU draw into `target` what output `index` of `state`, just fed, shows in the pixels of
    /// `shown`, with `shown` over it. Its surfaces are in the scene for that list alone.
    fn draw_over_output(
        &mut self,
        state: &mut State,
        index: usize,
        shown: &AtPointer,
        target: &mut Target,
    ) -> Result<GivenFrame, Error> {
        let output = &state.outputs[index];
        let (id, frame, scale) = (output.id, output.frame, output.mode.scale());
        let tree = self.trees.get(&id);
        let root = tree.and_then(OutputTree::root);
        let root = root.ok_or_else(|| no_frame(id, "it has no node"))?;
        let mut picture = std::mem::take(&mut self.at_pointer);
        picture.clear();
        for at_pointer in &shown.surfaces {
            if let Some(surface) = state.wl_surface_of(&at_pointer.surface) {
                let place = (at_pointer.corner, at_pointer.x11_scale);
                let surfaces = &mut self.surfaces;
                self.reader
                    .read_at_pointer(&surface, place, scale, &mut picture, surfaces);
            }
        }
        if let Some(named) = &shown.named {
            self.reader.read_named_cursor(named, scale, &mut picture);
        }
        self.batch.clear();
        let nodes = tree::add_at_pointer(&mut self.scene, &mut self.batch, root, &picture);
        self.at_pointer = picture;
        let applied = self.scene.apply(&self.batch, &mut self.effects);
        let config = tree::view_at_pointer(root, shown.rect, scale, self.target);
        let list = applied.map_err(|e| no_frame(id, e)).and_then(|()| {
            let view = self.scene.add_view(config).map_err(|e| no_frame(id, e))?;
            let latch = self.scene.latch(view, frame, &mut self.effects);
            // Its list stays out until the GPU is done with it.
            if self.scene.remove_view(view).is_err() {
                tracing::error!("the scene has no such view to remove");
            }
            match latch {
                Ok(Latch::List(list)) => Ok(list),
                Ok(_) => Err(no_frame(id, "its first list is not whole")),
                Err(e) => Err(no_frame(id, e)),
            }
        });
        let (scene, batch, effects) = (&mut self.scene, &mut self.batch, &mut self.effects);
        tree::remove_at_pointer(scene, batch, effects, &nodes);
        let list = list?;
        let drawn_by = (&mut *state.drawing.renderer, &state.explicit_sync);
        let given = self.draw_list(drawn_by, target, id, list)?;
        given.ok_or_else(|| no_frame(id, "its first list draws nothing"))
    }

    fn view_of(&self, output: OutputId) -> Option<ViewId> {
        self.trees.get(&output).and_then(OutputTree::view)
    }

    /// Checks what the scene, just fed the frame of output `index` of `state`, latched for it: see
    /// [`check`]. Nothing outside the tests. `whole` says that the output is drawn whole.
    fn check_latched(
        &mut self,
        state: &State,
        index: usize,
        shown: (&[Drawn], &ShownMenus),
        latch: &Latch,
        whole: bool,
    ) {
        let Some(check) = &mut self.check else {
            return;
        };
        let output = &state.outputs[index];
        if let Latch::List(list) = latch {
            assert_eq!(list.locked(), state.is_locked(), "a list of the other side");
        }
        assert!(
            self.reader
                .names_only_live(|object| state.display_handle.object_info(object.clone()).is_ok()),
            "a surface or a dmabuf kept its name past its life"
        );
        assert!(
            self.trees
                .keys()
                .all(|id| state.outputs.iter().any(|output| output.id == *id))
                && self.scene.view_count() == self.trees.len(),
            "an output that went kept its place in the scene"
        );
        let Some(tree) = self.trees.get(&output.id) else {
            panic!(
                "output {} was just fed, and has no place in the scene",
                output.id.0
            );
        };
        let checked = Checked {
            tree,
            surfaces: &self.surfaces,
            past_bounds: tree
                .nodes()
                .any(|node| self.scene.node_state(node) == NodeState::Inert),
            whole,
        };
        let copies = self.reader.copies();
        check.check((state, output), shown, &checked, copies, latch);
    }

    /// Logs what the last frame fed shows without: a buffer larger than the renderer draws, and the
    /// nodes the batch made inert, past a bound.
    fn log_past_bounds(&mut self, state: &State) {
        if let Some(size) = self.reader.too_large()
            && let Some(not_logged) = self.too_large.failed(state.clock.now())
        {
            tracing::warn!(
                width = size.width,
                height = size.height,
                since_last_line = not_logged,
                "a buffer larger than the renderer draws is not drawn"
            );
        }
        let Some(Inert { bound, .. }) = self.effects.inert().first() else {
            return;
        };
        if let Some(not_logged) = self.past_bounds.failed(state.clock.now()) {
            tracing::warn!(
                ?bound,
                nodes = self.effects.inert().len(),
                since_last_line = not_logged,
                "surfaces past a bound of the scene are not drawn"
            );
        }
    }
}

/// What the scene is told of the surfaces and buffers that go.
impl Drawing {
    pub(crate) fn surface_destroyed(&mut self, surface: &WlSurface) {
        self.buffers_changed = true;
        if let Some(feed) = &mut self.scene_feed {
            feed.surface_destroyed(surface);
        }
    }

    /// A commit of `surface` applied: its client says `coding` of the videos that it shows.
    pub(crate) fn surface_coded(&mut self, surface: &WlSurface, coding: VideoCoding) {
        if let Some(feed) = &mut self.scene_feed {
            feed.surface_coded(surface, coding);
        }
    }

    /// A commit left `surface` without a buffer.
    pub(crate) fn surface_emptied(&mut self, surface: &WlSurface) {
        if let Some(feed) = &mut self.scene_feed {
            feed.surface_emptied(surface);
        }
    }

    /// No capture shows the cursor that a client names any more.
    pub(crate) fn named_cursor_hidden(&mut self) {
        self.buffers_changed = true;
        if let Some(feed) = &mut self.scene_feed {
            feed.reader.named_cursor_hidden();
        }
    }

    /// `buffer` was destroyed. A dmabuf was imported when its buffer was created (`dmabuf.rs`): its
    /// texture goes with it, even if nothing draws again.
    pub(crate) fn buffer_destroyed(&mut self, buffer: &WlBuffer, is_dmabuf: bool) {
        self.buffers_changed |= is_dmabuf;
        if let Some(feed) = &mut self.scene_feed {
            feed.buffer_destroyed(buffer);
        }
    }
}

impl State {
    /// Tells those who watch output `index` what `given`, its new frame, draws again.
    fn note_drawn_again(&mut self, index: usize, given: &GivenFrame) {
        if self.captures.watches.is_empty() {
            return;
        }
        let output = &self.outputs[index];
        let whole = [PixelRect {
            x: 0,
            y: 0,
            width: output.mode.width(),
            height: output.mode.height(),
        }];
        let rects = match given.list.damage(1) {
            Damage::Whole => &whole,
            Damage::Rects(rects) => rects,
        };
        self.captures
            .watches
            .drew(output.id, rects, self.clock.now());
    }

    /// Has the GPU draw `shown` over what output `index` shows, just drawn or found unchanged: see
    /// [`SceneFeed::draw_over_output`].
    pub(crate) fn draw_over_output(
        &mut self,
        index: usize,
        shown: &AtPointer,
        target: &mut Target,
    ) -> Result<GivenFrame, Error> {
        let id = self.outputs[index].id;
        if self.too_many_frames_out() {
            return Err(no_room_for_a_frame(id));
        }
        let Some(mut feed) = self.drawing.scene_feed.take() else {
            return Err(no_frame(id, "it is being fed"));
        };
        let drawing = feed.draw_over_output(self, index, shown, target);
        self.drawing.scene_feed = Some(feed);
        drawing
    }

    /// Draws what changed of output `index`, which shows `shown` and the X11 menus `menus`, by giving
    /// it to the GPU: see [`SceneFeed::draw_frame`].
    pub(crate) fn draw_output(
        &mut self,
        index: usize,
        shown: (&[Drawn], &ShownMenus),
    ) -> Result<Option<GivenFrame>, Error> {
        let id = self.outputs[index].id;
        if self.outputs[index].flight.is_some() {
            // Its last frame is overdue: the GPU may still draw in its image.
            return Err(overdue_frame(id));
        }
        if self.too_many_frames_out() {
            return Err(no_room_for_a_frame(id));
        }
        // Taken out while it reads the state.
        let Some(mut feed) = self.drawing.scene_feed.take() else {
            return Err(no_frame(id, "it is being fed"));
        };
        let drawing = feed.draw_frame(self, index, shown);
        self.drawing.scene_feed = Some(feed);
        if let Ok(Some(given)) = &drawing {
            self.note_drawn_again(index, given);
        }
        drawing
    }
}
