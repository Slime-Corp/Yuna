//! The elements Smithay makes of what an output shows, which the check compares the scene with:
//! Smithay finds where each surface lies, what it shows of its buffer and what is opaque, from what
//! its clients told, by code that Yuna did not write. They are made for [`NoDrawing`], a renderer
//! that takes any buffer and draws nothing. An X11 window's is Yuna's own, placed by
//! `render/x11_surface.rs`, by which the pointer finds it too.

use std::fmt;
use std::sync::PoisonError;

use drm_fourcc::DrmFourcc;
use smithay::backend::allocator::dmabuf::Dmabuf;
use smithay::backend::renderer::element::surface::{
    WaylandSurfaceRenderElement, render_elements_from_surface_tree,
};
use smithay::backend::renderer::element::utils::CropRenderElement;
use smithay::backend::renderer::element::{Element, Id, Kind};
use smithay::backend::renderer::sync::SyncPoint;
use smithay::backend::renderer::utils::{
    CommitCounter, DamageSet, DamageSnapshot, OpaqueRegions, RendererSurfaceStateUserData,
};
use smithay::backend::renderer::{
    Color32F, ContextId, DebugFlags, Frame, ImportDma, ImportDmaWl, ImportMem, ImportMemWl,
    Renderer, RendererSuper, Texture, TextureFilter, buffer_dimensions,
};
use smithay::utils::{Buffer, Logical, Physical, Point, Rectangle, Scale, Size, Transform};
use smithay::wayland::compositor::{SurfaceData, with_states};
use smithay::wayland::dmabuf::get_dmabuf;
use wayland_server::Resource;
use wayland_server::protocol::wl_buffer::WlBuffer;
use wayland_server::protocol::wl_surface::WlSurface;
use yuna_motion::Drawn;
use yuna_types::Rect;
use yuna_wayland::layer_shell::Layer;

use crate::dmabuf::shows_nothing;
use crate::drawing::render::{
    X11Shown, popup_surface_corner, window_pixels, x11_menu_shown, x11_offset_on,
    x11_surface_corner, x11_window_shown,
};
use crate::output::OutputState;
use crate::popups::Popup;
use crate::state::State;
use crate::xwayland::ShownMenus;

/// An element of a frame.
#[derive(Debug)]
pub(super) enum SurfaceElement {
    /// Part of a Wayland client's surface, cut to its window's rectangle, or whole for a popup or a
    /// layer surface.
    Wayland(Box<CropRenderElement<WaylandSurfaceRenderElement<NoDrawing>>>),
    /// An X11 window's surface.
    X11(X11Element),
}

impl SurfaceElement {
    fn inner(&self) -> &dyn Element {
        match self {
            SurfaceElement::Wayland(element) => element.as_ref(),
            SurfaceElement::X11(element) => element,
        }
    }
}

impl Element for SurfaceElement {
    fn id(&self) -> &Id {
        self.inner().id()
    }

    fn current_commit(&self) -> CommitCounter {
        self.inner().current_commit()
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.inner().src()
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.inner().geometry(scale)
    }

    fn transform(&self) -> Transform {
        self.inner().transform()
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.inner().damage_since(scale, commit)
    }

    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        self.inner().opaque_regions(scale)
    }

    fn alpha(&self) -> f32 {
        self.inner().alpha()
    }

    fn kind(&self) -> Kind {
        self.inner().kind()
    }
}

/// The elements of a frame of `output`, which shows `shown`, bottom to top, and the X11 menus
/// `menus`: front to back, as Smithay takes them. While the session is locked, the lock surface's.
pub(super) fn elements(
    renderer: &mut NoDrawing,
    state: &State,
    output: &OutputState,
    (shown, menus): (&[Drawn], &ShownMenus),
) -> Vec<SurfaceElement> {
    if state.is_locked() {
        let shown = state.lock_surface_on(output.id);
        return corner_elements(renderer, shown.map(|it| (it, (0, 0))), output);
    }
    let stack = output.stack(shown);
    let mut elements = popups_of(renderer, state, output, &[Layer::Overlay]);
    elements.extend(layer_elements(renderer, state, output, Layer::Overlay));
    // Menus over no window are over every window.
    for lone in menus.over_windows() {
        let shown = x11_menu_shown(&lone.surface, lone.corner, lone.x11_scale, output);
        elements.extend(x11_element(renderer, &lone.surface, shown, 1.0));
    }
    let from_beside = state.popups_from_beside(output);
    elements.extend(popups_elements(renderer, from_beside, output));
    let over_top = (stack.over_top, menus);
    elements.extend(windows_elements(renderer, state, output, over_top));
    if !stack.covered {
        elements.extend(popups_of(renderer, state, output, &[Layer::Top]));
        elements.extend(layer_elements(renderer, state, output, Layer::Top));
        let under = [Layer::Background, Layer::Bottom];
        elements.extend(popups_of(renderer, state, output, &under));
    }
    let under_top = (stack.under_top, menus);
    elements.extend(windows_elements(renderer, state, output, under_top));
    if !stack.covered {
        elements.extend(layer_elements(renderer, state, output, Layer::Bottom));
        elements.extend(layer_elements(renderer, state, output, Layer::Background));
    }
    elements
}

/// The elements of the popups of the layer surfaces of `layers` on `output`, front to back.
fn popups_of(
    renderer: &mut NoDrawing,
    state: &State,
    output: &OutputState,
    layers: &[Layer],
) -> Vec<SurfaceElement> {
    popups_elements(renderer, state.popups_of_layers(output, layers), output)
}

/// The elements of `popups`, given back to front, each with its root's rectangle: front to back.
fn popups_elements(
    renderer: &mut NoDrawing,
    popups: Vec<(Rect, &Popup<WlSurface>)>,
    output: &OutputState,
) -> Vec<SurfaceElement> {
    let elements = popups.into_iter().rev().flat_map(|(rect, popup)| {
        popup_elements(renderer, std::slice::from_ref(popup), rect, 1.0, output)
    });
    elements.collect()
}

/// The elements of the layer surfaces of `layer` on `output`, front to back.
fn layer_elements(
    renderer: &mut NoDrawing,
    state: &State,
    output: &OutputState,
    layer: Layer,
) -> Vec<SurfaceElement> {
    let layers = state.mapped_layers_on(output.id, layer);
    corner_elements(renderer, layers.into_iter().rev(), output)
}

/// The elements of `surfaces`, no window's, each with its corner on `output` in logical units.
fn corner_elements(
    renderer: &mut NoDrawing,
    surfaces: impl IntoIterator<Item = (WlSurface, (i32, i32))>,
    output: &OutputState,
) -> Vec<SurfaceElement> {
    let scale = output.mode.scale().get();
    let mut elements = Vec::new();
    for (surface, (x, y)) in surfaces {
        let corner = Point::<i32, Logical>::from((x, y))
            .to_f64()
            .to_physical(scale)
            .to_i32_round();
        elements.extend(tree_elements(
            renderer,
            &surface,
            corner,
            (scale, 1.0),
            uncut(),
        ));
    }
    elements
}

/// The elements of the windows `shown`, given bottom to top, with their popups and their menus
/// among `menus`: front to back.
fn windows_elements(
    renderer: &mut NoDrawing,
    state: &State,
    output: &OutputState,
    (shown, menus): (&[Drawn], &ShownMenus),
) -> Vec<SurfaceElement> {
    let mut elements = Vec::new();
    for drawn in shown.iter().rev() {
        let toplevel = state.windows.get(&drawn.window);
        let Some(toplevel) = toplevel.and_then(|id| state.toplevels.get(id)) else {
            continue;
        };
        let alpha = drawn.alpha as f32;
        if let Some(x11) = toplevel.x11() {
            let geometry_offset = state.x11.geometry_offset(x11);
            // A window's menus are in front of it, behind the windows over it, and go with it, as
            // popups do.
            let corner = x11_surface_corner(geometry_offset, drawn.rect, x11.scale, output);
            for menu in menus.with(drawn.window) {
                let corner = x11_offset_on(corner, menu.offset, x11.scale, output);
                let shown = x11_menu_shown(&menu.surface, corner, x11.scale, output);
                elements.extend(x11_element(renderer, &menu.surface, shown, alpha));
            }
            let shown =
                x11_window_shown(&x11.surface, geometry_offset, drawn.rect, x11.scale, output);
            elements.extend(x11_element(renderer, &x11.surface, shown, alpha));
            continue;
        }
        let root = toplevel.wl_surface();
        let id = yuna_wayland::ObjectId::from_raw(root.id());
        let popups = state.popups.of(&id);
        elements.extend(popup_elements(renderer, popups, drawn.rect, alpha, output));
        elements.extend(window_elements(
            renderer,
            root,
            toplevel.geometry,
            drawn.rect,
            alpha,
            output,
        ));
    }
    elements
}

/// A window's elements on an output, front to back: its surface tree with the window geometry's
/// top-left corner at `rect`'s, cut to `rect`, at opacity `alpha`.
///
/// The surface is placed on whole pixels. Where the geometry's offset in its surface is not a
/// whole number of pixels (13 logical units at scale 1.5 are 19.5 pixels), the offset is rounded
/// up: the geometry's corner lands on the rectangle's corner or up to a pixel before it, so that
/// the cut takes a sliver of content rather than show the margin, a toolkit's shadow. The far
/// edges may then show up to a pixel of margin, cut at the rectangle.
fn window_elements(
    renderer: &mut NoDrawing,
    surface: &WlSurface,
    geometry: Rectangle<i32, Logical>,
    rect: Rect,
    alpha: f32,
    output: &OutputState,
) -> impl Iterator<Item = SurfaceElement> {
    let scale = output.mode.scale().get();
    let cut = window_pixels(rect, output);
    let offset: Point<i32, Physical> = (
        (f64::from(geometry.loc.x) * scale).ceil() as i32,
        (f64::from(geometry.loc.y) * scale).ceil() as i32,
    )
        .into();
    tree_elements(renderer, surface, cut.loc - offset, (scale, alpha), cut)
}

/// The elements of the popups `popups`, back to front, of the window whose rectangle is `rect`: front to back, at the window's opacity `alpha`. They are not cut to the
/// window: a menu may overflow it.
fn popup_elements(
    renderer: &mut NoDrawing,
    popups: &[Popup<WlSurface>],
    rect: Rect,
    alpha: f32,
    output: &OutputState,
) -> Vec<SurfaceElement> {
    let scale = output.mode.scale().get();
    let mut elements = Vec::new();
    for popup in popups.iter().rev() {
        let corner = popup_surface_corner(rect, (popup.at, popup.geometry), output);
        let surface = &popup.shown;
        elements.extend(tree_elements(
            renderer,
            surface,
            corner,
            (scale, alpha),
            uncut(),
        ));
    }
    elements
}

/// The box of what nothing cuts: past every surface that the check compares ([`super::FAR`]).
/// Smithay finds what a surface that grew or shrank uncovers by its box, which the output's edge
/// must not hide from it: it cuts what it draws to the output itself.
fn uncut() -> Rectangle<i32, Physical> {
    let far = super::FAR as i32;
    Rectangle::from_extremities((-far, -far), (far - 1, far - 1))
}

/// The elements of `root`'s tree with its corner at `corner`, front to back, cut to `cut`.
fn tree_elements(
    renderer: &mut NoDrawing,
    root: &WlSurface,
    corner: Point<i32, Physical>,
    (scale, alpha): (f64, f32),
    cut: Rectangle<i32, Physical>,
) -> impl Iterator<Item = SurfaceElement> {
    render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<NoDrawing>>(
        renderer,
        root,
        corner,
        scale,
        alpha,
        Kind::Unspecified,
    )
    .into_iter()
    .filter_map(move |element| CropRenderElement::from_element(element, scale, cut))
    .map(|element| SurfaceElement::Wayland(Box::new(element)))
}

/// An X11 window's surface, or a menu's, placed on one output.
#[derive(Debug)]
pub(super) struct X11Element {
    id: Id,
    /// Its buffer's size, in texels.
    buffer: Size<i32, Buffer>,
    /// Its buffer's damage, commit by commit.
    damage: DamageSnapshot<i32, Buffer>,
    shown: X11Shown,
    alpha: f32,
}

/// The element of the X11 surface `surface`, where it is `shown`; none where it is not, or for a
/// buffer `renderer` refuses.
fn x11_element(
    renderer: &NoDrawing,
    surface: &WlSurface,
    shown: Option<X11Shown>,
    alpha: f32,
) -> Option<SurfaceElement> {
    let shown = shown?;
    with_states(surface, |states| {
        let data = states.data_map.get::<RendererSurfaceStateUserData>()?;
        let data = data.lock().unwrap_or_else(PoisonError::into_inner);
        let Taken(buffer) = renderer.taken(data.buffer()?).ok()?;
        Some(SurfaceElement::X11(X11Element {
            id: Id::from_wayland_resource(surface),
            buffer,
            damage: data.damage(),
            shown,
            alpha,
        }))
    })
}

impl Element for X11Element {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.damage.current_commit()
    }

    /// The part of the buffer shown, in texels: `shown` taken back into the source.
    fn src(&self) -> Rectangle<f64, Buffer> {
        let X11Shown {
            whole,
            shown,
            source,
        } = self.shown;
        let across = |pixels: i32| f64::from(pixels) * source.size.w / f64::from(whole.size.w);
        let down = |pixels: i32| f64::from(pixels) * source.size.h / f64::from(whole.size.h);
        Rectangle::new(
            (
                source.loc.x + across(shown.loc.x - whole.loc.x),
                source.loc.y + down(shown.loc.y - whole.loc.y),
            )
                .into(),
            (across(shown.size.w), down(shown.size.h)).into(),
        )
    }

    /// Where it is drawn: it was placed for one output, at that output's scale.
    fn geometry(&self, _scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.shown.shown
    }

    /// The buffer's damage since `commit`, on the output's pixels, rounded outward and cut to what
    /// is shown, relative to it; all of it when `commit` is too old or none.
    fn damage_since(
        &self,
        _scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        let X11Shown {
            whole,
            shown,
            source,
        } = self.shown;
        let (across, down) = (
            f64::from(whole.size.w) / source.size.w,
            f64::from(whole.size.h) / source.size.h,
        );
        // A pixel that is no texel reads up to a texel past its footprint.
        let is_copy = across == 1.0 && down == 1.0;
        let reach = if is_copy { 0.0 } else { 1.0 };
        let in_pixels = |texel: f64, start: f64, scale: f64| (texel - start) * scale;
        let shown_in_whole = Rectangle::new(shown.loc - whole.loc, shown.size);
        self.damage
            .damage_since(commit)
            .unwrap_or_else(|| DamageSet::from_slice(&[Rectangle::from_size(self.buffer)]))
            .iter()
            .filter_map(|damaged| {
                let damaged = damaged.to_f64();
                let far = damaged.loc + damaged.size.to_point();
                let pixels = Rectangle::<i32, Physical>::from_extremities(
                    (
                        in_pixels(damaged.loc.x - reach, source.loc.x, across).floor() as i32,
                        in_pixels(damaged.loc.y - reach, source.loc.y, down).floor() as i32,
                    ),
                    (
                        in_pixels(far.x + reach, source.loc.x, across).ceil() as i32,
                        in_pixels(far.y + reach, source.loc.y, down).ceil() as i32,
                    ),
                );
                let cut = pixels.intersection(shown_in_whole)?;
                Some(Rectangle::new(cut.loc - shown_in_whole.loc, cut.size))
            })
            .collect()
    }

    fn alpha(&self) -> f32 {
        self.alpha
    }
}

/// A renderer that draws nothing: Smithay makes a surface's element only for a renderer that took
/// its buffer. This one notes the buffer's size, and refuses those that Yuna's own renderer does
/// not draw.
#[derive(Debug)]
pub(super) struct NoDrawing {
    context: ContextId<Taken>,
    longest_side: u32,
}

/// The size of a buffer taken, in texels.
#[derive(Debug, Clone, Copy)]
pub(super) struct Taken(Size<i32, Buffer>);

/// It takes no such buffer.
#[derive(Debug)]
pub(super) struct Refused;

/// What a renderer that draws nothing never has: a frame, or what it is drawn into.
#[derive(Debug)]
pub(super) enum Never {}

impl NoDrawing {
    /// One that refuses the buffers with a side over `longest_side`.
    pub(super) fn new(longest_side: u32) -> NoDrawing {
        NoDrawing {
            context: ContextId::new(),
            longest_side,
        }
    }

    fn taken(&self, buffer: &WlBuffer) -> Result<Taken, Refused> {
        if get_dmabuf(buffer).is_ok_and(shows_nothing) {
            return Err(Refused);
        }
        let size = buffer_dimensions(buffer).ok_or(Refused)?;
        let longest = u32::try_from(size.w.max(size.h)).map_err(|_| Refused)?;
        (longest <= self.longest_side)
            .then_some(Taken(size))
            .ok_or(Refused)
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a buffer that is not drawn")
    }
}

impl std::error::Error for Refused {}

impl Texture for Taken {
    fn width(&self) -> u32 {
        self.0.w.unsigned_abs()
    }

    fn height(&self) -> u32 {
        self.0.h.unsigned_abs()
    }

    fn format(&self) -> Option<DrmFourcc> {
        None
    }
}

impl RendererSuper for NoDrawing {
    type Error = Refused;
    type TextureId = Taken;
    type Framebuffer<'buffer> = Never;
    type Frame<'frame, 'buffer>
        = Never
    where
        'buffer: 'frame,
        Self: 'frame;
}

impl Renderer for NoDrawing {
    fn context_id(&self) -> ContextId<Taken> {
        self.context.clone()
    }

    fn downscale_filter(&mut self, _filter: TextureFilter) -> Result<(), Refused> {
        Ok(())
    }

    fn upscale_filter(&mut self, _filter: TextureFilter) -> Result<(), Refused> {
        Ok(())
    }

    fn set_debug_flags(&mut self, _flags: DebugFlags) {}

    fn debug_flags(&self) -> DebugFlags {
        DebugFlags::empty()
    }

    fn render<'frame, 'buffer>(
        &'frame mut self,
        framebuffer: &'frame mut Never,
        _output_size: Size<i32, Physical>,
        _dst_transform: Transform,
    ) -> Result<Never, Refused>
    where
        'buffer: 'frame,
    {
        match *framebuffer {}
    }

    fn wait(&mut self, _sync: &SyncPoint) -> Result<(), Refused> {
        Err(Refused)
    }
}

impl ImportMem for NoDrawing {
    fn import_memory(
        &mut self,
        _data: &[u8],
        _format: DrmFourcc,
        _size: Size<i32, Buffer>,
        _flipped: bool,
    ) -> Result<Taken, Refused> {
        Err(Refused)
    }

    fn update_memory(
        &mut self,
        _texture: &Taken,
        _data: &[u8],
        _region: Rectangle<i32, Buffer>,
    ) -> Result<(), Refused> {
        Err(Refused)
    }

    fn mem_formats(&self) -> Box<dyn Iterator<Item = DrmFourcc>> {
        Box::new(std::iter::empty())
    }
}

impl ImportMemWl for NoDrawing {
    fn import_shm_buffer(
        &mut self,
        buffer: &WlBuffer,
        _surface: Option<&SurfaceData>,
        _damage: &[Rectangle<i32, Buffer>],
    ) -> Result<Taken, Refused> {
        self.taken(buffer)
    }
}

impl ImportDma for NoDrawing {
    fn import_dmabuf(
        &mut self,
        _dmabuf: &Dmabuf,
        _damage: Option<&[Rectangle<i32, Buffer>]>,
    ) -> Result<Taken, Refused> {
        Err(Refused)
    }
}

impl ImportDmaWl for NoDrawing {
    fn import_dma_buffer(
        &mut self,
        buffer: &WlBuffer,
        _surface: Option<&SurfaceData>,
        _damage: &[Rectangle<i32, Buffer>],
    ) -> Result<Taken, Refused> {
        self.taken(buffer)
    }
}

impl Texture for Never {
    fn width(&self) -> u32 {
        match *self {}
    }

    fn height(&self) -> u32 {
        match *self {}
    }

    fn format(&self) -> Option<DrmFourcc> {
        match *self {}
    }
}

impl Frame for Never {
    type Error = Refused;
    type TextureId = Taken;

    fn context_id(&self) -> ContextId<Taken> {
        match *self {}
    }

    fn clear(&mut self, _color: Color32F, _at: &[Rectangle<i32, Physical>]) -> Result<(), Refused> {
        match *self {}
    }

    fn draw_solid(
        &mut self,
        _dst: Rectangle<i32, Physical>,
        _damage: &[Rectangle<i32, Physical>],
        _color: Color32F,
    ) -> Result<(), Refused> {
        match *self {}
    }

    fn render_texture_from_to(
        &mut self,
        _texture: &Taken,
        _src: Rectangle<f64, Buffer>,
        _dst: Rectangle<i32, Physical>,
        _damage: &[Rectangle<i32, Physical>],
        _opaque_regions: &[Rectangle<i32, Physical>],
        _src_transform: Transform,
        _alpha: f32,
    ) -> Result<(), Refused> {
        match *self {}
    }

    fn transformation(&self) -> Transform {
        match *self {}
    }

    fn output_size(&self) -> Size<i32, Physical> {
        match *self {}
    }

    fn wait(&mut self, _sync: &SyncPoint) -> Result<(), Refused> {
        match *self {}
    }

    fn finish(self) -> Result<SyncPoint, Refused> {
        match self {}
    }
}
