//! Pure geometry for `wlr-layer-shell-unstable-v1`: anchoring, margins, exclusive zones and
//! working-area insets on one output.
//!
//! All coordinates are output-local logical units; intermediate sums use `i64` so extreme
//! client margins or sizes cannot overflow.

use yuna_wayland::layer_shell::{Anchor, Layer, Margin};

/// What placement needs of one layer surface on an output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlaceInput {
    pub layer: Layer,
    pub anchor: Anchor,
    pub desired_size: (u32, u32),
    pub margin: Margin,
    pub exclusive_zone: i32,
    pub exclusive_edge: Anchor,
    /// Whether the surface currently has a committed buffer (mapped). Only mapped surfaces
    /// reserve exclusive zones for other surfaces and tiled windows.
    pub mapped: bool,
}

/// The computed placement of one layer surface, in output-local logical coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Placed {
    /// Suggested size to send in `zwlr_layer_surface_v1.configure`.
    pub configure: (u32, u32),
    /// Top-left corner `(x, y)` on the output, in logical units.
    pub position: (i32, i32),
}

/// The output's usable area and edge insets left after all mapped exclusive-zone surfaces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct OutputZone {
    /// Reserved insets along `(top, right, bottom, left)` in logical units.
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

/// An axis-aligned integer rectangle in output-local logical coordinates (`i64` to avoid overflow).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Box64 {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

/// Deduces which single output edge a positive exclusive zone reserves.
///
/// If an explicit `exclusive_edge` (version 5) is set and anchored, it wins; otherwise a single
/// edge or an edge with both perpendicular edges deduces that edge, and all other anchor
/// combinations reserve no edge.
pub(crate) fn effective_exclusive_edge(anchor: Anchor, explicit: Anchor) -> Option<Anchor> {
    if !explicit.is_empty() && explicit.is_single_edge() && anchor.contains(explicit) {
        return Some(explicit);
    }
    let horiz = Anchor::LEFT.union(Anchor::RIGHT);
    let vert = Anchor::TOP.union(Anchor::BOTTOM);
    if anchor == Anchor::TOP || anchor == Anchor::TOP.union(horiz) {
        Some(Anchor::TOP)
    } else if anchor == Anchor::BOTTOM || anchor == Anchor::BOTTOM.union(horiz) {
        Some(Anchor::BOTTOM)
    } else if anchor == Anchor::LEFT || anchor == Anchor::LEFT.union(vert) {
        Some(Anchor::LEFT)
    } else if anchor == Anchor::RIGHT || anchor == Anchor::RIGHT.union(vert) {
        Some(Anchor::RIGHT)
    } else {
        None
    }
}

/// Places every layer surface in `inputs` on an output of logical size `(width, height)`,
/// returning the resulting [`OutputZone`] insets and one [`Placed`] per input in the same order.
///
/// Mapped surfaces with a positive exclusive zone and a valid exclusive edge are placed first (by
/// layer from `Overlay` down to `Background`, then input order), shrinking the usable rectangle
/// for subsequent surfaces and tiled windows. All other surfaces are placed afterwards against
/// either the full output (`exclusive_zone < 0`) or the remaining usable area (`exclusive_zone >= 0`).
pub(crate) fn arrange_output(
    (width, height): (i32, i32),
    inputs: &[PlaceInput],
) -> (OutputZone, Vec<Placed>) {
    let full = Box64 {
        x: 0,
        y: 0,
        w: i64::from(width.max(0)),
        h: i64::from(height.max(0)),
    };
    let mut usable = full;
    let mut out = vec![
        Placed {
            configure: (0, 0),
            position: (0, 0),
        };
        inputs.len()
    ];

    let reserves = |input: &PlaceInput| -> Option<Anchor> {
        if input.mapped && input.exclusive_zone > 0 {
            effective_exclusive_edge(input.anchor, input.exclusive_edge)
        } else {
            None
        }
    };

    // Pass 1: mapped surfaces that reserve an exclusive zone, top-most layer first.
    for layer in [Layer::Overlay, Layer::Top, Layer::Bottom, Layer::Background] {
        for (index, input) in inputs.iter().enumerate() {
            if input.layer != layer {
                continue;
            }
            let Some(edge) = reserves(input) else {
                continue;
            };
            out[index] = place_one(input, usable);
            shrink_usable(&mut usable, edge, input.exclusive_zone, input.margin);
        }
    }

    // Pass 2: all remaining surfaces (unmapped, exclusive_zone == 0, exclusive_zone < 0, or
    // positive exclusive zone with no effective edge).
    for (index, input) in inputs.iter().enumerate() {
        if reserves(input).is_some() {
            continue;
        }
        let bounds = if input.exclusive_zone < 0 {
            full
        } else {
            usable
        };
        out[index] = place_one(input, bounds);
    }

    let left = (usable.x - full.x).max(0) as f64;
    let top = (usable.y - full.y).max(0) as f64;
    let right = ((full.x + full.w) - (usable.x + usable.w)).max(0) as f64;
    let bottom = ((full.y + full.h) - (usable.y + usable.h)).max(0) as f64;
    let zone = OutputZone {
        top,
        right,
        bottom,
        left,
    };
    (zone, out)
}

/// Shrinks `usable` along `edge` by `exclusive_zone` plus the margin on `edge` (the protocol's
/// "exclusive zone includes the margin"), never expanding `usable` or making its size negative.
fn shrink_usable(usable: &mut Box64, edge: Anchor, exclusive_zone: i32, margin: Margin) {
    let edge_margin = match edge {
        Anchor::TOP => margin.top,
        Anchor::BOTTOM => margin.bottom,
        Anchor::LEFT => margin.left,
        Anchor::RIGHT => margin.right,
        _ => return,
    };
    let inset = (i64::from(exclusive_zone) + i64::from(edge_margin)).max(0);
    match edge {
        Anchor::TOP => {
            let take = inset.min(usable.h);
            usable.y += take;
            usable.h -= take;
        }
        Anchor::BOTTOM => {
            let take = inset.min(usable.h);
            usable.h -= take;
        }
        Anchor::LEFT => {
            let take = inset.min(usable.w);
            usable.x += take;
            usable.w -= take;
        }
        Anchor::RIGHT => {
            let take = inset.min(usable.w);
            usable.w -= take;
        }
        _ => {}
    }
}

/// Places one surface inside `bounds`.
fn place_one(input: &PlaceInput, bounds: Box64) -> Placed {
    let (cfg_w, x) = place_axis(
        input.anchor.contains(Anchor::LEFT),
        input.anchor.contains(Anchor::RIGHT),
        input.margin.left,
        input.margin.right,
        bounds.x,
        bounds.w,
        input.desired_size.0,
    );
    let (cfg_h, y) = place_axis(
        input.anchor.contains(Anchor::TOP),
        input.anchor.contains(Anchor::BOTTOM),
        input.margin.top,
        input.margin.bottom,
        bounds.y,
        bounds.h,
        input.desired_size.1,
    );
    Placed {
        configure: (cfg_w, cfg_h),
        position: (x, y),
    }
}

/// Places one axis (`(configure_size, position)`). Placement uses the configured size, never the
/// attached buffer size, so the top-left corner stays at the configured rectangle even when a
/// client attaches a differently sized buffer.
fn place_axis(
    anchor_start: bool,
    anchor_end: bool,
    margin_start: i32,
    margin_end: i32,
    avail_start: i64,
    avail_len: i64,
    desired: u32,
) -> (u32, i32) {
    let margin_start = i64::from(margin_start);
    let margin_end = i64::from(margin_end);
    let desired_i64 = i64::from(desired);
    let (configure, pos) = match (anchor_start, anchor_end) {
        (true, true) => {
            let span_start = avail_start + margin_start;
            let span_len = (avail_len - margin_start - margin_end).max(0);
            let cfg = if desired == 0 { span_len } else { desired_i64 };
            let pos = span_start + (span_len - cfg) / 2;
            (cfg, pos)
        }
        (true, false) => {
            let pos = avail_start + margin_start;
            (desired_i64, pos)
        }
        (false, true) => {
            let pos = avail_start + avail_len - margin_end - desired_i64;
            (desired_i64, pos)
        }
        (false, false) => {
            let pos = avail_start + (avail_len - desired_i64) / 2;
            (desired_i64, pos)
        }
    };
    let cfg = u32::try_from(configure.clamp(0, i64::from(u32::MAX))).unwrap_or(0);
    let pos = pos.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    (cfg, pos)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(anchor: Anchor, size: (u32, u32), exclusive_zone: i32) -> PlaceInput {
        PlaceInput {
            layer: Layer::Top,
            anchor,
            desired_size: size,
            margin: Margin::default(),
            exclusive_zone,
            exclusive_edge: Anchor::NONE,
            mapped: true,
        }
    }

    #[test]
    fn top_bar_reserves_top_and_background_ignores_it() {
        let top_bar = bar(
            Anchor::TOP.union(Anchor::LEFT).union(Anchor::RIGHT),
            (0, 40),
            40,
        );
        let wallpaper = PlaceInput {
            layer: Layer::Background,
            anchor: Anchor::TOP
                .union(Anchor::BOTTOM)
                .union(Anchor::LEFT)
                .union(Anchor::RIGHT),
            desired_size: (0, 0),
            margin: Margin::default(),
            exclusive_zone: -1,
            exclusive_edge: Anchor::NONE,
            mapped: true,
        };
        let notification = PlaceInput {
            layer: Layer::Top,
            anchor: Anchor::TOP.union(Anchor::RIGHT),
            desired_size: (200, 60),
            margin: Margin {
                top: 8,
                right: 12,
                bottom: 0,
                left: 0,
            },
            exclusive_zone: 0,
            exclusive_edge: Anchor::NONE,
            mapped: true,
        };
        let (zone, placed) = arrange_output((1920, 1080), &[top_bar, wallpaper, notification]);
        assert_eq!(
            zone,
            OutputZone {
                top: 40.0,
                right: 0.0,
                bottom: 0.0,
                left: 0.0,
            }
        );
        assert_eq!(
            placed[0],
            Placed {
                configure: (1920, 40),
                position: (0, 0),
            }
        );
        assert_eq!(
            placed[1],
            Placed {
                configure: (1920, 1080),
                position: (0, 0),
            }
        );
        assert_eq!(
            placed[2],
            Placed {
                configure: (200, 60),
                position: (1920 - 12 - 200, 40 + 8),
            }
        );
    }

    #[test]
    fn explicit_size_kept_and_centred_when_anchored_to_opposite_edges() {
        let item = bar(
            Anchor::TOP.union(Anchor::LEFT).union(Anchor::RIGHT),
            (300, 32),
            0,
        );
        let (_, placed) = arrange_output((1000, 600), &[item]);
        assert_eq!(
            placed[0],
            Placed {
                configure: (300, 32),
                position: (350, 0),
            }
        );
    }

    #[test]
    fn explicit_exclusive_edge_disambiguates_a_corner() {
        let mut corner = bar(Anchor::TOP.union(Anchor::LEFT), (120, 40), 40);
        // Without explicit edge, a corner reserves nothing.
        let (zone_none, _) = arrange_output((1000, 600), &[corner]);
        assert_eq!(zone_none.top, 0.0);
        assert_eq!(zone_none.left, 0.0);

        corner.exclusive_edge = Anchor::TOP;
        corner.margin.top = 10;
        let (zone_top, _) = arrange_output((1000, 600), &[corner]);
        assert_eq!(zone_top.top, 50.0);
        assert_eq!(zone_top.left, 0.0);
    }

    #[test]
    fn two_top_bars_stack_and_unmapped_bar_reserves_nothing() {
        let first = bar(
            Anchor::TOP.union(Anchor::LEFT).union(Anchor::RIGHT),
            (0, 30),
            30,
        );
        let mut second = bar(
            Anchor::TOP.union(Anchor::LEFT).union(Anchor::RIGHT),
            (0, 20),
            20,
        );
        second.mapped = false;
        let (zone, placed) = arrange_output((800, 600), &[first, second]);
        assert_eq!(zone.top, 30.0);
        assert_eq!(placed[1].position, (0, 30));

        second.mapped = true;
        let (zone, placed) = arrange_output((800, 600), &[first, second]);
        assert_eq!(zone.top, 50.0);
        assert_eq!(placed[1].position, (0, 30));
    }

    #[test]
    fn extreme_margins_and_sizes_do_not_overflow() {
        let wild = PlaceInput {
            layer: Layer::Top,
            anchor: Anchor::TOP
                .union(Anchor::BOTTOM)
                .union(Anchor::LEFT)
                .union(Anchor::RIGHT),
            desired_size: (u32::MAX, 0),
            margin: Margin {
                top: i32::MAX,
                right: i32::MAX,
                bottom: i32::MIN,
                left: i32::MIN,
            },
            exclusive_zone: i32::MAX,
            exclusive_edge: Anchor::TOP,
            mapped: true,
        };
        let (zone, placed) = arrange_output((1920, 1080), &[wild]);
        assert!(zone.top.is_finite() && zone.top <= 1080.0);
        assert_eq!(placed.len(), 1);
    }
}
