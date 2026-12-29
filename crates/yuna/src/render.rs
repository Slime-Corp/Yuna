//! Drawing: the session's one renderer, `yuna-render`, on Vulkan
//! ([ADR-0106](../../../docs/adr/0106-vulkan-alone-and-uwui-hosted-for-what-yuna-draws.md)), what
//! each output is drawn into, and where each surface lies on an output.
//!
//! - `render/vulkan.rs`: opens the renderer, and holds each output's [`Target`];
//! - `render/gpu.rs`: chooses the GPU;
//! - `render/watch.rs`: the task that waits for the frames given to the GPU (`flights.rs`);
//! - `render/x11_surface.rs`: where an X11 window's surface lies.
//!
//! What is drawn is the scene's render lists, fed by `scene/`.

use std::path::PathBuf;

use smithay::utils::{Logical, Physical, Point, Rectangle};
use yuna_scene::Colour;
use yuna_types::Rect;

use crate::output::VirtualOutput;

mod gpu;
pub(crate) mod vulkan;
pub(crate) mod watch;
mod x11_surface;

pub(crate) use vulkan::Target;
pub(crate) use x11_surface::{
    X11Shown, x11_buffer_size, x11_menu_origin, x11_menu_rect, x11_menu_shown, x11_offset_on,
    x11_surface_corner, x11_surface_origin, x11_surface_size, x11_view, x11_window_shown,
};

/// The device the renderer draws on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Device {
    /// The processor, through Mesa's lavapipe: the same result on every machine and in CI, and no
    /// time taken from the GPU's games.
    #[default]
    Software,
    /// A GPU: the one whose render node is given, such as `/dev/dri/renderD128` or a link to it,
    /// or with none the primary one, which the firmware showed the boot on, else the first the
    /// driver lists (ADR-0201).
    Gpu(Option<PathBuf>),
}

/// What an output shows where no window is: (20, 20, 26) in 8 bits, each channel a whole 8-bit
/// level, so that no driver rounds it otherwise (a blue of 0.1, 25.5 levels, gave llvmpipe 26
/// and radeonsi 25).
pub(crate) const BACKGROUND: Colour = Colour {
    red: 20.0 / 255.0,
    green: 20.0 / 255.0,
    blue: 26.0 / 255.0,
    alpha: 1.0,
};

/// A window's rectangle `rect`, in the layout's logical coordinates, in `output`'s physical
/// pixels, each edge rounded to the nearest: a window's rectangle lies on its output's pixel
/// grid, its edges whole pixels up to rounding. Wayland and X11 windows are cut to it.
pub(crate) fn window_pixels(rect: Rect, output: &VirtualOutput) -> Rectangle<i32, Physical> {
    let scale = output.mode.scale().get();
    let to_physical = |x: f64, y: f64| -> Point<i32, Physical> {
        (
            ((x - output.rect.x) * scale).round() as i32,
            ((y - output.rect.y) * scale).round() as i32,
        )
            .into()
    };
    Rectangle::from_extremities(
        to_physical(rect.x, rect.y),
        to_physical(rect.right(), rect.bottom()),
    )
}

/// Where on `output`, in its pixels, a popup's surface has its corner: the popup's window geometry,
/// `geometry` in its surface, is `at` from the corner of its window, whose rectangle is `rect`. That
/// corner is rounded to the nearest pixel; the geometry's offset in its surface is rounded up, as a
/// window's is (`scene/picture.rs`).
pub(crate) fn popup_surface_corner(
    rect: Rect,
    at: Point<i32, Logical>,
    geometry: Rectangle<i32, Logical>,
    output: &VirtualOutput,
) -> Point<i32, Physical> {
    let scale = output.mode.scale().get();
    let corner: Point<i32, Physical> = (
        ((rect.x - output.rect.x + f64::from(at.x)) * scale).round() as i32,
        ((rect.y - output.rect.y + f64::from(at.y)) * scale).round() as i32,
    )
        .into();
    let offset: Point<i32, Physical> = (
        (f64::from(geometry.loc.x) * scale).ceil() as i32,
        (f64::from(geometry.loc.y) * scale).ceil() as i32,
    )
        .into();
    corner - offset
}
