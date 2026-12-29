//! Where X11 windows' surfaces lie on an output
//! ([ADR-0068](../../../../docs/adr/0068-x11-windows-drawn-by-yuna-through-an-area-filter.md)): the
//! scene draws them there (`scene/read.rs`), and the pointer hit-tests them there (`input.rs`,
//! [`x11_surface_origin`]).
//!
//! Rootless Xwayland draws each window into a buffer of scale 1 at XWayland's scale S: the
//! largest scale among its seat's outputs when it started. A buffer pixel is an X11 pixel. On an
//! output of scale s, an X11 pixel covers s / S physical pixels: the renderer copies the buffer
//! texel for texel at s = S, averages it below, and scales it up above, on an output added since
//! Xwayland started
//! ([ADR-0206](../../../../docs/adr/0206-the-vulkan-renderer-as-built-opaque-pieces-an-area-filter-and-a-closed-set-of-pipelines.md)).
//!
//! A surface with a `wp_viewport`, which Xwayland sets while a fullscreen client emulates a mode
//! ([ADR-0069](../../../../docs/adr/0069-fullscreen-x11-games-gamescope-and-xwaylands-emulated-modes-kept.md)),
//! is as large, in X11 pixels, as its viewport's destination, and shows its viewport's source:
//! its texels then cover the destination × s / S physical pixels, copied where that is one pixel
//! a texel, as for a game that set the output's own mode.
//!
//! Its size is not rounded to whole logical units before it is scaled, as a Wayland surface's is: at
//! S = 1.5 one width in three would be a pixel off, and resampled even at s = S.

use std::sync::PoisonError;

use smithay::backend::renderer::utils::RendererSurfaceStateUserData;
use smithay::utils::{Buffer, Logical, Physical, Point, Rectangle, Size};
use smithay::wayland::compositor::{SurfaceData, with_states};
use smithay::wayland::viewporter::ViewportCachedState;
use wayland_server::protocol::wl_surface::WlSurface;
use yuna_types::Rect;

use super::window_pixels;
use crate::output::{VirtualOutput, to_i32};

/// Two scales closer than this are the same: s = S, and no rounding moves an edge.
const SAME_SCALE: f64 = 1e-9;

/// Where the surface of an X11 window shown as [`x11_window_shown`] says has its top-left
/// corner, in logical coordinates: the origin the pointer's position in it is measured from, so
/// that, converted by XWayland's scale as Smithay converts it for Xwayland, a point lands on the
/// X11 pixel drawn under it. None when the surface has no buffer or shows nothing at `rect`.
pub(crate) fn x11_surface_origin(
    surface: &WlSurface,
    geometry_offset: Point<i32, Buffer>,
    rect: Rect,
    x11_scale: f64,
    output: &VirtualOutput,
) -> Option<Point<f64, Logical>> {
    let size = x11_surface_size(surface, x11_scale)?;
    let placement = place(size, geometry_offset, rect, x11_scale, output)?;
    Some(logical_corner(placement, output))
}

/// Where the surface of an override-redirect window shown as [`x11_menu_shown`] says has its
/// top-left corner, in logical coordinates, as [`x11_surface_origin`] gives a window's. None
/// when the surface has no buffer or shows nothing on `output`.
pub(crate) fn x11_menu_origin(
    surface: &WlSurface,
    corner: Point<i32, Physical>,
    x11_scale: f64,
    output: &VirtualOutput,
) -> Option<Point<f64, Logical>> {
    let size = x11_surface_size(surface, x11_scale)?;
    let placement = place_at_corner(size, corner, x11_scale, output)?;
    Some(logical_corner(placement, output))
}

/// The whole surface of an override-redirect window shown as [`x11_menu_shown`] says, in the
/// output's physical pixels, before it is cut to the output. None in the same cases as
/// [`x11_menu_origin`].
pub(crate) fn x11_menu_rect(
    surface: &WlSurface,
    corner: Point<i32, Physical>,
    x11_scale: f64,
    output: &VirtualOutput,
) -> Option<Rectangle<i32, Physical>> {
    let size = x11_surface_size(surface, x11_scale)?;
    place_at_corner(size, corner, x11_scale, output).map(|placement| placement.buffer)
}

/// An X11 surface shown on an output, in its physical pixels.
#[derive(Debug, Clone, Copy)]
pub(crate) struct X11Shown {
    /// The whole surface.
    pub whole: Rectangle<i32, Physical>,
    /// What shows of it, in its window or on the output. Never empty.
    pub shown: Rectangle<i32, Physical>,
    /// The part of its buffer that the whole surface shows, in texels.
    pub source: Rectangle<f64, Buffer>,
}

/// Where the surface of an X11 window shows on `output`, if any of it does: its buffer, in X11
/// pixels, with the window geometry's corner, `geometry_offset` X11 pixels into the surface, at
/// `rect`'s corner, cut to `rect`. `x11_scale` is XWayland's scale, S.
///
/// The surface takes s / S physical pixels per X11 pixel on an output of scale s, its geometry
/// kept in X11 pixels. Its geometry's corner is `rect`'s, rounded to the output's pixels; where
/// its offset in the surface is not a whole number of pixels, the offset is rounded up, as a
/// Wayland window's is (`scene/picture.rs`). Its far edges lie the geometry's own size × s / S
/// from that corner, rounded once, so that a window keeps the width its rectangle gives it
/// whatever its offset.
///
/// None when the surface has no buffer, or nothing of it shows. Only the surface itself is shown, its
/// buffer scale and transform ignored: Xwayland's rootless surfaces have no subsurface, a buffer
/// scale of 1 and no transform.
pub(crate) fn x11_window_shown(
    surface: &WlSurface,
    geometry_offset: Point<i32, Buffer>,
    rect: Rect,
    x11_scale: f64,
    output: &VirtualOutput,
) -> Option<X11Shown> {
    x11_shown(surface, x11_scale, |size| {
        place(size, geometry_offset, rect, x11_scale, output)
    })
}

/// Where the surface of an override-redirect window, a menu's or a tooltip's, shows on `output`, if
/// any of it does: its buffer, in X11 pixels, its top-left corner at `corner`, in the output's
/// physical pixels, cut to the output, not to a window. None in the same cases as
/// [`x11_window_shown`].
pub(crate) fn x11_menu_shown(
    surface: &WlSurface,
    corner: Point<i32, Physical>,
    x11_scale: f64,
    output: &VirtualOutput,
) -> Option<X11Shown> {
    x11_shown(surface, x11_scale, |size| {
        place_at_corner(size, corner, x11_scale, output)
    })
}

fn x11_shown(
    surface: &WlSurface,
    x11_scale: f64,
    place_it: impl Fn(Size<i32, Buffer>) -> Option<Placement>,
) -> Option<X11Shown> {
    let (source, size) = with_states(surface, |states| {
        let buffer = buffer_size(states)?;
        Some(x11_view(states, buffer, x11_scale))
    })?;
    let Placement { buffer, shown } = place_it(size)?;
    Some(X11Shown {
        whole: buffer,
        shown,
        source,
    })
}

/// The top-left corner of `placement`'s whole surface, in logical coordinates.
fn logical_corner(placement: Placement, output: &VirtualOutput) -> Point<f64, Logical> {
    let scale = output.mode.scale().get();
    (
        output.rect.x + f64::from(placement.buffer.loc.x) / scale,
        output.rect.y + f64::from(placement.buffer.loc.y) / scale,
    )
        .into()
}

/// Where [`x11_window_shown`] puts the top-left corner of an X11 window's surface on `output`,
/// in its physical pixels: its rectangle's corner less its geometry's offset in the surface,
/// `geometry_offset` X11 pixels, rounded up as there. The menus drawn with the
/// window are placed from it ([`x11_offset_on`]).
pub(crate) fn x11_surface_corner(
    geometry_offset: Point<i32, Buffer>,
    rect: Rect,
    x11_scale: f64,
    output: &VirtualOutput,
) -> Point<i32, Physical> {
    window_pixels(rect, output).loc - offset_pixels(geometry_offset, x11_scale, output)
}

/// The point `offset` X11 pixels from `corner` on `output`, in its physical pixels: the offset
/// × s / S, rounded to the nearest, exactly the offset at s = S.
pub(crate) fn x11_offset_on(
    corner: Point<i32, Physical>,
    offset: (i32, i32),
    x11_scale: f64,
    output: &VirtualOutput,
) -> Point<i32, Physical> {
    let in_pixels = x11_to_pixels(output.mode.scale().get(), x11_scale);
    corner
        + Point::from((
            in_pixels(offset.0).round() as i32,
            in_pixels(offset.1).round() as i32,
        ))
}

/// X11 pixels in physical pixels of an output of scale `scale`: × s / S, exactly the same at
/// s = S, where no rounding may move an edge.
fn x11_to_pixels(scale: f64, x11_scale: f64) -> impl Fn(i32) -> f64 {
    let same_scale = same_scale(scale, x11_scale);
    move |x11: i32| {
        if same_scale {
            f64::from(x11)
        } else {
            f64::from(x11) * scale / x11_scale
        }
    }
}

/// A geometry's offset of `geometry_offset` X11 pixels in its surface, in physical pixels of
/// `output`, rounded up: see [`x11_window_shown`].
fn offset_pixels(
    geometry_offset: Point<i32, Buffer>,
    x11_scale: f64,
    output: &VirtualOutput,
) -> Point<i32, Physical> {
    let in_pixels = x11_to_pixels(output.mode.scale().get(), x11_scale);
    (
        in_pixels(geometry_offset.x).ceil() as i32,
        in_pixels(geometry_offset.y).ceil() as i32,
    )
        .into()
}

/// The size of an X11 window's surface in X11 pixels, at XWayland's scale `x11_scale`: its
/// buffer's, or its viewport's destination's. None when it has no buffer.
pub(crate) fn x11_surface_size(surface: &WlSurface, x11_scale: f64) -> Option<Size<i32, Buffer>> {
    with_states(surface, |states| {
        let buffer = buffer_size(states)?;
        Some(viewed(states, buffer, x11_scale).map_or(buffer, |view| view.size))
    })
}

/// The size of the buffer that an X11 window's surface holds: the window's own, in X11 pixels,
/// where a viewport shows it larger, in an emulated mode. None when it has no buffer.
pub(crate) fn x11_buffer_size(surface: &WlSurface) -> Option<Size<i32, Buffer>> {
    with_states(surface, buffer_size)
}

/// The size of the buffer a surface holds, in texels.
fn buffer_size(states: &SurfaceData) -> Option<Size<i32, Buffer>> {
    let buffer = states
        .data_map
        .get::<RendererSurfaceStateUserData>()?
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .buffer_size()?;
    Some((buffer.w, buffer.h).into())
}

/// What an X11 surface whose buffer is `buffer` texels shows of it, in texels, and its size in X11
/// pixels, at XWayland's scale `x11_scale`: its viewport's view, or its whole buffer.
pub(crate) fn x11_view(
    states: &SurfaceData,
    buffer: Size<i32, Buffer>,
    x11_scale: f64,
) -> (Rectangle<f64, Buffer>, Size<i32, Buffer>) {
    match viewed(states, buffer, x11_scale) {
        Some(View { source, size }) => (source, size),
        None => (Rectangle::from_size(buffer.to_f64()), buffer),
    }
}

/// What a surface with a viewport shows, and how large it is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct View {
    /// The part of the buffer shown, in texels: the viewport's source, cut to the buffer.
    source: Rectangle<f64, Buffer>,
    /// The surface's size in X11 pixels: the viewport's destination, or the source's size.
    size: Size<i32, Buffer>,
}

/// The view of a surface whose buffer is `buffer` texels, if it has a viewport. Smithay keeps
/// the destination in logical units, the X11 pixels Xwayland gave divided by XWayland's scale
/// `x11_scale` and rounded: they are multiplied back, rounded to whole X11 pixels. A source
/// outside the buffer, which Smithay refuses with a protocol error, is cut to it.
fn viewed(states: &SurfaceData, buffer: Size<i32, Buffer>, x11_scale: f64) -> Option<View> {
    let (source, destination) = {
        let mut cached = states.cached_state.get::<ViewportCachedState>();
        let viewport = cached.current();
        (viewport.src, viewport.dst)
    };
    if source.is_none() && destination.is_none() {
        return None;
    }
    let whole = Rectangle::<f64, Buffer>::from_size(buffer.to_f64());
    let source = source
        .map(|src| {
            Rectangle::<f64, Buffer>::new(
                (src.loc.x, src.loc.y).into(),
                (src.size.w, src.size.h).into(),
            )
        })
        .and_then(|src| src.intersection(whole))
        .unwrap_or(whole);
    let size = match destination {
        Some(destination) => (
            (f64::from(destination.w) * x11_scale).round() as i32,
            (f64::from(destination.h) * x11_scale).round() as i32,
        )
            .into(),
        None => (source.size.w.round() as i32, source.size.h.round() as i32).into(),
    };
    Some(View { source, size })
}

/// Where an X11 surface is drawn on an output, in its physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Placement {
    /// The whole surface, at s / S physical pixels per X11 pixel.
    buffer: Rectangle<i32, Physical>,
    /// What is drawn of it: its part inside its window's rectangle. Never empty.
    shown: Rectangle<i32, Physical>,
}

/// Where a surface of `buffer_size` X11 pixels is drawn on `output`, as [`x11_window_shown`]
/// says. None when nothing of it shows: an empty surface, an empty rectangle, a surface whose
/// size rounds to no pixel, one whose geometry's offset lies past its far edge, or one wholly
/// outside its rectangle.
fn place(
    buffer_size: Size<i32, Buffer>,
    geometry_offset: Point<i32, Buffer>,
    rect: Rect,
    x11_scale: f64,
    output: &VirtualOutput,
) -> Option<Placement> {
    let window = window_pixels(rect, output);
    place_in(
        buffer_size,
        geometry_offset,
        window.loc,
        window,
        x11_scale,
        output,
    )
}

/// Where a surface of `buffer_size` X11 pixels is drawn on `output` as [`x11_menu_shown`]
/// says: its top-left corner at `corner`, cut to the output. None when nothing of it shows.
fn place_at_corner(
    buffer_size: Size<i32, Buffer>,
    corner: Point<i32, Physical>,
    x11_scale: f64,
    output: &VirtualOutput,
) -> Option<Placement> {
    let whole =
        Rectangle::from_size((to_i32(output.mode.width()), to_i32(output.mode.height())).into());
    place_in(
        buffer_size,
        Point::default(),
        corner,
        whole,
        x11_scale,
        output,
    )
}

/// Where a surface of `buffer_size` X11 pixels is drawn on `output`: its geometry's corner,
/// `geometry_offset` X11 pixels into it, at `corner`, cut to `cut`, all in the output's physical
/// pixels.
fn place_in(
    buffer_size: Size<i32, Buffer>,
    geometry_offset: Point<i32, Buffer>,
    corner: Point<i32, Physical>,
    cut: Rectangle<i32, Physical>,
    x11_scale: f64,
    output: &VirtualOutput,
) -> Option<Placement> {
    let in_pixels = x11_to_pixels(output.mode.scale().get(), x11_scale);
    let offset = offset_pixels(geometry_offset, x11_scale, output);
    // From the geometry's corner to the far edge: the X11 pixels past the offset, rounded once.
    let past_corner =
        |side: i32, offset: i32| in_pixels(side.saturating_sub(offset)).round() as i32;
    let size: Size<i32, Physical> = (
        offset.x + past_corner(buffer_size.w, geometry_offset.x),
        offset.y + past_corner(buffer_size.h, geometry_offset.y),
    )
        .into();
    if size.w <= 0 || size.h <= 0 {
        return None;
    }
    let buffer = Rectangle::new(corner - offset, size);
    let shown = buffer.intersection(cut)?;
    Some(Placement { buffer, shown })
}

/// Whether an output of scale `scale` is at XWayland's scale `x11_scale`, up to rounding.
fn same_scale(scale: f64, x11_scale: f64) -> bool {
    (scale - x11_scale).abs() < SAME_SCALE
}

#[cfg(test)]
mod tests {
    use wayland_server::Display;
    use yuna_motion::Settings;
    use yuna_types::Tiling;

    use super::*;
    use crate::clock::ClockMode;
    use crate::output::OutputMode;
    use crate::render::Device;
    use crate::seats::ServedSeat;
    use crate::state::{OWNER_SEAT, State};

    /// The outputs of a compositor, and the display its globals live on, dropped after it.
    struct Outputs {
        state: State,
        _display: Display<State>,
    }

    impl Outputs {
        /// Outputs of `width` × `height` pixels at `scale`, laid out left to right.
        fn new(outputs: &[(u32, u32, f64)]) -> Outputs {
            let display = Display::<State>::new().expect("a Wayland display");
            let mut state = State::new(
                display.handle(),
                ClockMode::Manual,
                &Device::Software,
                (ServedSeat::Owner, 1),
                (Tiling::Dwindle, Settings::default()),
            )
            .expect("lavapipe's renderer");
            for &(width, height, scale) in outputs {
                let mode = OutputMode::new(width, height, 60.0, scale).expect("a valid mode");
                state.add_output(OWNER_SEAT, mode).expect("an output");
            }
            Outputs {
                state,
                _display: display,
            }
        }

        fn get(&self, index: usize) -> &VirtualOutput {
            &self.state.outputs[index]
        }
    }

    fn pixels(corner: (i32, i32), size: (i32, i32)) -> Rectangle<i32, Physical> {
        Rectangle::new(corner.into(), size.into())
    }

    /// A surface of `size` X11 pixels, its geometry at its corner, at XWayland's scale 1.5.
    fn placed(size: (i32, i32), rect: Rect, output: &VirtualOutput) -> Placement {
        place(size.into(), Point::default(), rect, 1.5, output).expect("a placement")
    }

    #[test]
    fn a_surfaces_size_is_its_buffers_times_s_over_s_max() {
        let outputs = Outputs::new(&[(1024, 3, 1.5), (1024, 3, 1.0)]);
        for width in 1..=1000 {
            // The window's rectangle is the whole output: it cuts nothing.
            let output = outputs.get(0);
            let placement = placed((width, 3), output.rect, output);
            assert_eq!(placement.buffer, pixels((0, 0), (width, 3)), "{width}");
            assert_eq!(placement.shown, placement.buffer, "{width}");
            // Width × 2/3, rounded, never a half.
            let output = outputs.get(1);
            let placement = placed((width, 3), output.rect, output);
            let expected = pixels((0, 0), ((2 * width + 1) / 3, 2));
            assert_eq!(placement.buffer, expected, "{width}");
            assert_eq!(placement.shown, placement.buffer, "{width}");
        }
        // A game's emulated mode (ADR-0069): its viewport's destination, the output at 1 as X11 sees
        // it at S = 1.5.
        let outputs = Outputs::new(&[(1920, 1080, 1.0)]);
        let output = outputs.get(0);
        let placement = placed((2880, 1620), output.rect, output);
        assert_eq!(placement.buffer, pixels((0, 0), (1920, 1080)));
    }

    #[test]
    fn a_surface_with_nothing_to_show_has_no_place() {
        let outputs = Outputs::new(&[(64, 64, 1.0)]);
        let rect = Rect::new(0.0, 0.0, 64.0, 64.0);
        let output = outputs.get(0);
        for size in [(0, 0), (0, 10), (10, 0)] {
            assert_eq!(
                place(size.into(), Point::default(), rect, 1.5, output),
                None
            );
        }
        // One X11 pixel at S = 4 is a quarter of a pixel at 1: it rounds to none.
        assert_eq!(
            place((1, 1).into(), Point::default(), rect, 4.0, output),
            None
        );
        // A window with no area shows nothing of its buffer.
        let flat = Rect::new(5.0, 5.0, 0.0, 10.0);
        assert_eq!(
            place((10, 10).into(), Point::default(), flat, 1.5, output),
            None
        );
    }

    #[test]
    fn a_surfaces_far_edge_is_its_geometrys_size_scaled_from_its_corner() {
        // The geometry starts o = 1 X11 pixel into a buffer w wide, at s / S = 2/3: its far edge
        // lies round((w − o) × 2/3) pixels from the geometry's corner, the window's own width
        // rounded once, whatever the offset's rounding before the corner.
        let outputs = Outputs::new(&[(1024, 64, 1.0)]);
        let output = outputs.get(0);
        let rect = Rect::new(10.0, 10.0, 900.0, 40.0);
        let corner = window_pixels(rect, output).loc.x;
        for (width, far_edge) in [(1001, 667), (2, 1)] {
            let placement =
                place((width, 30).into(), (1, 0).into(), rect, 1.5, output).expect("a placement");
            let buffer = placement.buffer;
            assert_eq!(
                buffer.loc.x + buffer.size.w - corner,
                far_edge,
                "{width} X11 pixels, 1 before the corner"
            );
        }
    }

    #[test]
    fn a_surface_past_its_output_or_its_window_is_cut_to_it() {
        // Larger than the output: 1067 × 800 pixels.
        let outputs = Outputs::new(&[(640, 480, 1.0)]);
        let rect = Rect::new(0.0, 0.0, 1067.0, 800.0);
        let placement = placed((1600, 1200), rect, outputs.get(0));
        assert_eq!(placement.buffer, pixels((0, 0), (1067, 800)));
        // A menu is cut to the output, wherever its corner is.
        let menu = place_at_corner((1600, 1200).into(), (-20, -10).into(), 1.5, outputs.get(0));
        let menu = menu.expect("a placement");
        assert_eq!(menu.buffer, pixels((-20, -10), (1067, 800)));
        assert_eq!(menu.shown, pixels((0, 0), (640, 480)));

        // Its corner 20 by 10 logical units off its output's.
        let outputs = Outputs::new(&[(400, 300, 1.5), (400, 300, 1.0)]);
        for (index, buffer) in [
            (0, pixels((-30, -15), (300, 300))),
            (1, pixels((-20, -10), (200, 200))),
        ] {
            let output = outputs.get(index);
            let rect = Rect::new(output.rect.x - 20.0, output.rect.y - 10.0, 200.0, 200.0);
            assert_eq!(placed((300, 300), rect, output).buffer, buffer);
        }

        // Its geometry starts 30 by 15 X11 pixels into its buffer, a shadow's margin: 20 by 10
        // pixels at 1 under S = 1.5. Its window's rectangle cuts it.
        let outputs = Outputs::new(&[(200, 200, 1.0)]);
        let rect = Rect::new(10.0, 10.0, 100.0, 80.0);
        let offset = (30, 15).into();
        let placement = place((300, 300).into(), offset, rect, 1.5, outputs.get(0));
        let placement = placement.expect("a placement");
        assert_eq!(placement.buffer, pixels((-10, 0), (200, 200)));
        assert_eq!(placement.shown, pixels((10, 10), (100, 80)));
    }
}
