//! What Smithay and the scene draw on an output, element by element and entry by entry: where each
//! lies, what it shows, and what shows of it behind the others.

use std::collections::HashMap;

use smithay::backend::renderer::buffer_has_alpha;
use smithay::backend::renderer::element::{Element, Id};
use smithay::backend::renderer::utils::with_renderer_surface_state;
use smithay::utils::{Buffer, Logical, Physical, Point, Rectangle};
use wayland_server::Resource;
use wayland_server::protocol::wl_surface::WlSurface;
use yuna_colour::video::VideoCoding;
use yuna_scene::{Content, Damage, Entry, Placement, RenderList};
use yuna_types::{PixelRect, Transform};

use super::Checked;
use super::contents::Contents;
use super::elements::SurfaceElement;
use crate::dmabuf::is_video;
use crate::drawing::scene::read::onto_surface;
use crate::output::{OutputState, to_i32};
use crate::state::State;

/// How far apart the same part of a buffer may be, in its pixels: the two paths divide in a
/// different order.
const SOURCE_SLACK: f64 = 1e-3;
/// How far apart the same opacity may be.
const OPACITY_SLACK: f32 = 1e-6;

/// An element of Smithay's on an output.
#[derive(Debug)]
pub(super) struct Drawn {
    pub surface: Id,
    shown: Shown,
    /// Its opaque pixels.
    opaque: Vec<Rectangle<i32, Physical>>,
    pub told_opaque: ToldOpaque,
}

/// What a client tells of its surface.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct ToldOpaque {
    /// Its opaque rectangles, in logical units from its corner.
    regions: Vec<Rectangle<i32, Logical>>,
    /// Whether one of them is all of it.
    whole: bool,
}

/// What shows of an element: the pixels no opaque one in front covers.
#[derive(Debug)]
pub(super) struct Showing {
    surface: Id,
    pixels: Vec<Rectangle<i32, Physical>>,
    /// The box that holds them, and what it shows.
    shown: Shown,
    /// What the whole of it shows, under what is in front of it.
    whole: Shown,
}

/// What a surface shows on an output.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Shown {
    /// Its pixels there.
    pixels: Rectangle<i32, Physical>,
    /// The part of its buffer over them.
    source: Rectangle<f64, Buffer>,
    transform: Transform,
    opacity: f32,
    /// How its client says that its video is coded, which Smithay does not know.
    coding: VideoCoding,
    /// How far from `source` Smithay's may be, in the buffer's pixels along each axis.
    slack: (f64, f64),
}

/// What `list` draws again since the last frame and that no opaque entry hides; none when it is the
/// whole output.
pub(super) fn drawn_in_sight(list: &RenderList) -> Option<Vec<Rectangle<i32, Physical>>> {
    let Damage::Rects(damage) = list.damage(1) else {
        return None;
    };
    // Past the background, which a locked list lacks.
    let entries = list.entries().iter().skip(usize::from(!list.locked()));
    let opaque = entries.filter(|entry| entry.opaque);
    let mut left = Rectangle::subtract_rects_many(
        damage.iter().map(|&rect| pixel_rect(rect)),
        opaque.map(|entry| pixel_rect(entry.visible)),
    );
    left.retain(|rect| !rect.is_empty());
    Some(left)
}

/// Checks that `list` draws what `elements` do, over the background, or over nothing while the session
/// is locked, `contents` being what the
/// lists before it named.
pub(super) fn check_places(
    output: &OutputState,
    checked: &Checked,
    list: &RenderList,
    elements: &[Drawn],
    contents: &mut Contents,
) {
    let mut entries = list.entries().iter().enumerate();
    if !list.locked() {
        let background = entries.next();
        assert!(
            background.is_some_and(|(_, entry)| checked.tree.is_background(entry.node)
                && entry.opaque
                && pixel_rect(entry.visible) == pixels_of(output)),
            "output {}'s background is not whole under its windows: {background:?}",
            output.id.0
        );
    }
    let mut pictured = checked.tree.surfaces().zip(checked.surfaces);
    let in_scene: Vec<(Id, Shown, bool, Vec<_>)> = entries
        .map(|(index, entry)| {
            // The list draws the picture's surfaces in the picture's order.
            let surface = pictured.by_ref().find_map(|((shown, node), surface)| {
                (node == entry.node).then_some((shown.placement, surface))
            });
            let Some((placement, surface)) = surface else {
                panic!("the list draws a node out of the picture's order: {entry:?}");
            };
            contents.check_name(entry, surface);
            (
                Id::from_wayland_resource(surface),
                Shown {
                    coding: list.video_coding(entry),
                    ..entry_shown(entry, placement, list.opacity_over_all(index))
                },
                entry.opaque,
                list.opaque_pieces(index).map(pixel_rect).collect(),
            )
        })
        .collect();
    let same = in_scene.len() == elements.len()
        && in_scene
            .iter()
            .zip(elements)
            .all(|((surface, shown, opaque, pieces), element)| {
                *surface == element.surface
                    && shown.is(&element.shown)
                    && if *opaque {
                        covers(&element.opaque, element.shown.pixels)
                    } else {
                        !element.told_opaque.whole
                    }
                    && pieces
                        .iter()
                        .all(|&piece| is_about_in(&element.opaque, piece))
            });
    assert!(
        same,
        "output {} at scale {}: Smithay and the scene draw different things.\n\
         Smithay, back to front: {elements:#?}\nThe scene, whether opaque, and its opaque pieces: {in_scene:#?}",
        output.id.0,
        output.mode.scale().get()
    );
}

/// The pixels of `output`.
fn pixels_of(output: &OutputState) -> Rectangle<i32, Physical> {
    Rectangle::from_size((to_i32(output.mode.width()), to_i32(output.mode.height())).into())
}

/// Whether `rects` cover `pixels` whole.
fn covers(rects: &[Rectangle<i32, Physical>], pixels: Rectangle<i32, Physical>) -> bool {
    pixels.subtract_rects(rects.iter().copied()).is_empty()
}

/// Whether `rects` cover `piece`, to a pixel along each edge: Smithay rounds where one starts and
/// how long it is apart, and may end it a pixel short.
fn is_about_in(rects: &[Rectangle<i32, Physical>], piece: Rectangle<i32, Physical>) -> bool {
    let grown = rects.iter().map(|rect| {
        let corner = (rect.loc.x - 1, rect.loc.y - 1);
        Rectangle::new(corner.into(), (rect.size.w + 2, rect.size.h + 2).into())
    });
    piece.subtract_rects(grown).is_empty()
}

/// What shows of `elements`, given back to front.
pub(super) fn showing(elements: &[Drawn]) -> Vec<Showing> {
    let mut in_front: Vec<Rectangle<i32, Physical>> = Vec::new();
    let mut showing = Vec::new();
    for element in elements.iter().rev() {
        let pixels = element
            .shown
            .pixels
            .subtract_rects(in_front.iter().copied());
        if let Some(bounds) = pixels.iter().copied().reduce(Rectangle::merge) {
            let whole = &element.shown;
            showing.push(Showing {
                surface: element.surface.clone(),
                pixels,
                shown: Shown {
                    pixels: bounds,
                    source: source_of(whole.source, whole.transform, whole.pixels, bounds),
                    slack: (SOURCE_SLACK, SOURCE_SLACK),
                    ..whole.clone()
                },
                whole: whole.clone(),
            });
        }
        in_front.extend_from_slice(&element.opaque);
    }
    showing
}

/// Whether the same shows of the same surfaces, in whatever order: two that lie apart may change
/// places in the stack.
pub(super) fn same_showing(last: &[Showing], now: &[Showing]) -> bool {
    last.len() == now.len()
        && now.iter().all(|now| {
            last.iter().any(|last| {
                last.surface == now.surface
                    && last.shown.is(&now.shown)
                    && last.pixels.iter().all(|&rect| covers(&now.pixels, rect))
                    && now.pixels.iter().all(|&rect| covers(&last.pixels, rect))
            })
        })
}

/// The pixels that show a video coded otherwise than at the last frame: `last` and `now` are what showed
/// then and what shows now.
pub(super) fn coded_anew(last: &[Showing], now: &[Showing]) -> Vec<Rectangle<i32, Physical>> {
    let is_coded_anew = |now: &&Showing| {
        last.iter()
            .any(|last| last.surface == now.surface && last.whole.coding != now.whole.coding)
    };
    let coded_anew = now.iter().filter(is_coded_anew);
    coded_anew
        .flat_map(|showing| showing.pixels.iter().copied())
        .collect()
}

/// A pixel that shows something else than at the last frame, and that no rectangle of `damage`
/// holds, if there is one: `last` and `now` are what showed then and what shows now. What changed
/// in the buffers is not looked at.
pub(super) fn changed_outside(
    last: &[Showing],
    now: &[Showing],
    damage: &[PixelRect],
) -> Option<Rectangle<i32, Physical>> {
    let damage: Vec<_> = damage.iter().map(|&rect| pixel_rect(rect)).collect();
    let left = |pixels: Vec<Rectangle<i32, Physical>>| {
        let left = Rectangle::subtract_rects_many(pixels, damage.iter().copied());
        left.into_iter().find(|rect| !rect.is_empty())
    };
    let same_in = |of: &[Showing], showing: &Showing| {
        of.iter()
            .position(|other| showing.surface == other.surface && showing.maps_as(other))
    };
    // What each shows where it did not, and showed where it does not.
    let appeared = |of: &[Showing], than: &[Showing]| {
        of.iter().find_map(|showing| {
            let there = same_in(than, showing).map_or(&[][..], |same| &than[same].pixels);
            left(Rectangle::subtract_rects_many(
                showing.pixels.iter().copied(),
                there.iter().copied(),
            ))
        })
    };
    // Where two that show through each other changed places in the stack.
    let restacked = || {
        let places: Vec<_> = now.iter().map(|showing| same_in(last, showing)).collect();
        (0..now.len())
            .flat_map(|one| (one + 1..now.len()).map(move |other| (one, other)))
            .filter(|&(one, other)| places[one].zip(places[other]).is_some_and(|(a, b)| a > b))
            .find_map(|(one, other)| {
                let pairs = now[one].pixels.iter().flat_map(|a| {
                    let others = now[other].pixels.iter();
                    others.filter_map(|b| a.intersection(*b))
                });
                left(pairs.collect())
            })
    };
    appeared(now, last)
        .or_else(|| appeared(last, now))
        .or_else(restacked)
}

impl Showing {
    /// Whether `self` and `last`, of the same surface, show the same part of its buffer on each
    /// pixel both cover: one cut otherwise, or grown, does.
    fn maps_as(&self, last: &Showing) -> bool {
        let (now, last) = (&self.whole, &last.whole);
        let Some(common) = now
            .pixels
            .intersection(last.pixels)
            .filter(|common| !common.is_empty())
        else {
            return false;
        };
        let over_common = |shown: &Shown| Shown {
            pixels: common,
            source: source_of(shown.source, shown.transform, shown.pixels, common),
            slack: (SOURCE_SLACK, SOURCE_SLACK),
            ..shown.clone()
        };
        over_common(now).is(&over_common(last))
    }
}

impl Shown {
    /// Whether `element`, Smithay's, shows what `self`, the scene's, does.
    fn is(&self, element: &Shown) -> bool {
        let near = |a: f64, b: f64, slack: f64| (a - b).abs() < slack;
        let (ours, theirs) = (self.source, element.source);
        self.pixels == element.pixels
            && self.transform == element.transform
            && (self.opacity - element.opacity).abs() < OPACITY_SLACK
            && self.coding == element.coding
            && near(ours.loc.x, theirs.loc.x, self.slack.0)
            && near(ours.loc.y, theirs.loc.y, self.slack.1)
            && near(ours.size.w, theirs.size.w, self.slack.0)
            && near(ours.size.h, theirs.size.h, self.slack.1)
    }
}

/// What `elements`, Smithay's, front to back, show on `output`: back to front, without those that
/// show nothing.
pub(super) fn drawn_on(
    (state, output): (&State, &OutputState),
    checked: &Checked,
    elements: &[SurfaceElement],
) -> Vec<Drawn> {
    let pictured: HashMap<Id, (Placement, &WlSurface)> = checked
        .tree
        .surfaces()
        .zip(checked.surfaces)
        .map(|((shown, _), surface)| {
            (
                Id::from_wayland_resource(surface),
                (shown.placement, surface),
            )
        })
        .collect();
    let scale = output.mode.scale().get();
    elements
        .iter()
        .rev()
        .filter_map(|element| {
            let pictured = pictured.get(element.id());
            let surface = pictured.map(|&(_, surface)| surface);
            let mut shown = element_shown(element, scale, pixels_of(output), surface)?;
            if let Some(surface) = surface {
                shown.coding = coding_of(state, surface);
            }
            let is_x11 = pictured.is_some_and(|(placement, _)| *placement == Placement::X11);
            let mut told_opaque = surface.map(told_opaque).unwrap_or_default();
            // An X11 surface's buffer alone tells, and Yuna's X11 elements tell Smithay nothing.
            let opaque = if is_x11 {
                told_opaque.whole = surface.is_some_and(holds_no_alpha);
                let opaque = told_opaque.whole && shown.opacity >= 1.0;
                opaque.then_some(shown.pixels).into_iter().collect()
            } else {
                opaque_on(element, scale)
            };
            // Translucent, it is opaque nowhere.
            told_opaque.whole &= shown.opacity >= 1.0;
            Some(Drawn {
                surface: element.id().clone(),
                shown,
                opaque,
                told_opaque,
            })
        })
        .collect()
}

/// The opaque pixels of `element` on an output of `scale`.
fn opaque_on(element: &SurfaceElement, scale: f64) -> Vec<Rectangle<i32, Physical>> {
    let corner = element.geometry(scale.into()).loc;
    let regions = element.opaque_regions(scale.into());
    regions
        .into_iter()
        .map(|region| Rectangle::new(region.loc + corner, region.size))
        .collect()
}

/// What `surface`'s client tells opaque: all of it, for a buffer without alpha.
fn told_opaque(surface: &WlSurface) -> ToldOpaque {
    let told = with_renderer_surface_state(surface, |data| {
        let whole = Rectangle::from_size(data.view()?.dst);
        let regions = data.opaque_regions().unwrap_or(&[]).to_vec();
        Some(ToldOpaque {
            whole: regions.iter().any(|region| region.contains_rect(whole)),
            regions,
        })
    });
    told.flatten().unwrap_or_default()
}

/// Whether the buffer `surface` holds has a format without alpha.
fn holds_no_alpha(surface: &WlSurface) -> bool {
    let alpha = with_renderer_surface_state(surface, |data| {
        data.buffer().and_then(|buffer| buffer_has_alpha(buffer))
    });
    alpha.flatten() == Some(false)
}

/// What the client of `surface` says of its video's coding; nothing for another picture.
fn coding_of(state: &State, surface: &WlSurface) -> VideoCoding {
    let shows_video = with_renderer_surface_state(surface, |data| {
        data.buffer().is_some_and(|buffer| is_video(buffer))
    });
    match shows_video {
        Some(true) => {
            let id = yuna_wayland::ObjectId::from_raw(surface.id());
            state.colour_representation.applied(&id)
        }
        _ => VideoCoding::default(),
    }
}

/// What `element`, `surface`'s if known, shows on an output of `scale` whose pixels are `whole`;
/// none if nothing. How its video is coded is left out.
fn element_shown(
    element: &SurfaceElement,
    scale: f64,
    whole: Rectangle<i32, Physical>,
    surface: Option<&WlSurface>,
) -> Option<Shown> {
    let geometry = element.geometry(scale.into());
    let pixels = geometry
        .intersection(whole)
        .filter(|pixels| !pixels.is_empty())?;
    if element.alpha() <= 0.0 {
        return None;
    }
    let transform = onto_surface(element.transform());
    let mut source = element.src();
    if let Some(corner) = surface
        .filter(|_| transform.swaps_axes())
        .and_then(far_corner)
    {
        // Smithay's part is the opposite one: turned by half in the buffer, it is the right one.
        source.loc = (
            corner.x - source.loc.x - source.size.w,
            corner.y - source.loc.y - source.size.h,
        )
            .into();
    }
    Some(Shown {
        pixels,
        source: source_of(source, transform, geometry, pixels),
        transform,
        opacity: element.alpha(),
        coding: VideoCoding::default(),
        slack: (0.0, 0.0),
    })
}

/// Where the buffer of `surface` ends, for a surface turned by a quarter: its size in whole logical
/// units, at its scale. A buffer whose sides are no multiple of its scale, a client's fault, ends a
/// little farther.
fn far_corner(surface: &WlSurface) -> Option<Point<f64, Buffer>> {
    let corner = with_renderer_surface_state(surface, |data| {
        let size = data.buffer_size()?;
        let scale = data.buffer_scale();
        // The surface's height runs along the buffer's rows.
        Some((f64::from(size.h * scale), f64::from(size.w * scale)).into())
    });
    corner.flatten()
}

/// What an entry of the list shows, of a surface placed by `placement`, at `opacity`, its groups'
/// included: Smithay fades each surface alone, by what all of them come to. How its video is coded is left
/// out.
fn entry_shown(entry: &Entry, placement: Placement, opacity: f32) -> Shown {
    let Content::Buffer { source, .. } = entry.content else {
        panic!("an entry of a surface draws no buffer: {entry:?}");
    };
    let destination = Rectangle::new(
        (entry.destination.x, entry.destination.y).into(),
        (
            to_i32(entry.destination.width),
            to_i32(entry.destination.height),
        )
            .into(),
    );
    let pixels = pixel_rect(entry.visible);
    // A pixel's worth of the buffer for a subsurface that starts off the output.
    let slack = |start: i32, length: i32, source: f64| {
        if placement == Placement::Edges && start <= 0 {
            SOURCE_SLACK + source / f64::from(length)
        } else {
            SOURCE_SLACK
        }
    };
    let (corner, size) = (destination.loc, destination.size);
    let slack = if entry.transform.swaps_axes() {
        // The buffer's width runs down the surface.
        (
            slack(corner.y, size.h, source.w),
            slack(corner.x, size.w, source.h),
        )
    } else {
        (
            slack(corner.x, size.w, source.w),
            slack(corner.y, size.h, source.h),
        )
    };
    let source = Rectangle::new((source.x, source.y).into(), (source.w, source.h).into());
    Shown {
        pixels,
        source: source_of(source, entry.transform, destination, pixels),
        transform: entry.transform,
        opacity,
        coding: VideoCoding::default(),
        slack,
    }
}

fn pixel_rect(rect: PixelRect) -> Rectangle<i32, Physical> {
    Rectangle::new(
        (to_i32(rect.x), to_i32(rect.y)).into(),
        (to_i32(rect.width), to_i32(rect.height)).into(),
    )
}

/// The part of `source` over `pixels`, when `transform` turns it to fill `destination`.
fn source_of(
    source: Rectangle<f64, Buffer>,
    transform: Transform,
    destination: Rectangle<i32, Physical>,
    pixels: Rectangle<i32, Physical>,
) -> Rectangle<f64, Buffer> {
    // The pixels' edges as fractions of the destination, each taken back to the source.
    let across = |x: i32| f64::from(x - destination.loc.x) / f64::from(destination.size.w);
    let down = |y: i32| f64::from(y - destination.loc.y) / f64::from(destination.size.h);
    let corner = |x: f64, y: f64| {
        let (a, b) = back(transform, x, y);
        (
            source.loc.x + a * source.size.w,
            source.loc.y + b * source.size.h,
        )
    };
    let one = corner(across(pixels.loc.x), down(pixels.loc.y));
    let other = corner(
        across(pixels.loc.x + pixels.size.w),
        down(pixels.loc.y + pixels.size.h),
    );
    Rectangle::from_extremities(
        (one.0.min(other.0), one.1.min(other.1)),
        (one.0.max(other.0), one.1.max(other.1)),
    )
}

/// Where in a buffer, from 0 to 1 along each axis, lies what `transform` puts at `(x, y)` of its
/// surface: the inverse of the turns of [`yuna_scene`]'s documentation, *Transforms*.
fn back(transform: Transform, x: f64, y: f64) -> (f64, f64) {
    match transform {
        Transform::Normal => (x, y),
        Transform::Rotate90 => (1.0 - y, x),
        Transform::Rotate180 => (1.0 - x, 1.0 - y),
        Transform::Rotate270 => (y, 1.0 - x),
        Transform::Flipped => (1.0 - x, y),
        Transform::Flipped90 => (y, x),
        Transform::Flipped180 => (x, 1.0 - y),
        Transform::Flipped270 => (1.0 - y, 1.0 - x),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The top-left quarter of a surface, taken back to its buffer through each transform.
    #[test]
    fn a_corner_of_a_surface_goes_back_to_its_corner_of_the_buffer() {
        let source = Rectangle::from_size((100.0, 40.0).into());
        let corner = |transform: Transform| {
            let size = if transform.swaps_axes() {
                (40, 100)
            } else {
                (100, 40)
            };
            let quarter = Rectangle::from_size((size.0 / 2, size.1 / 2).into());
            let part = source_of(
                source,
                transform,
                Rectangle::from_size(size.into()),
                quarter,
            );
            assert_eq!((part.size.w, part.size.h), (50.0, 20.0));
            (part.loc.x, part.loc.y)
        };
        assert_eq!(corner(Transform::Normal), (0.0, 0.0));
        // Turned a quarter counter-clockwise, the buffer's top-right corner is at the top left.
        assert_eq!(corner(Transform::Rotate90), (50.0, 0.0));
        assert_eq!(corner(Transform::Rotate180), (50.0, 20.0));
        assert_eq!(corner(Transform::Rotate270), (0.0, 20.0));
        assert_eq!(corner(Transform::Flipped), (50.0, 0.0));
        // Flipped, then turned: its top-left corner stays where it was.
        assert_eq!(corner(Transform::Flipped90), (0.0, 0.0));
        assert_eq!(corner(Transform::Flipped180), (0.0, 20.0));
        assert_eq!(corner(Transform::Flipped270), (50.0, 20.0));
    }

    /// An element 100 pixels wide and tall at `(x, y)`, one pixel of its buffer to one of the output.
    fn element(surface: &Id, (x, y): (i32, i32), is_opaque: bool) -> Drawn {
        let pixels = Rectangle::new((x, y).into(), (100, 100).into());
        Drawn {
            surface: surface.clone(),
            shown: Shown {
                pixels,
                source: Rectangle::from_size((100.0, 100.0).into()),
                transform: Transform::Normal,
                opacity: 1.0,
                coding: VideoCoding::default(),
                slack: (0.0, 0.0),
            },
            opaque: is_opaque.then_some(pixels).into_iter().collect(),
            told_opaque: ToldOpaque::default(),
        }
    }

    #[test]
    fn what_shows_is_what_no_opaque_element_in_front_covers() {
        let (back, front) = (Id::new(), Id::new());
        let half = [element(&back, (0, 0), true), element(&front, (50, 0), true)];
        let half = showing(&half);
        assert_eq!(half.len(), 2);
        let of_back = half
            .iter()
            .find(|showing| showing.surface == back)
            .expect("the one behind shows");
        assert_eq!(
            of_back.shown.pixels,
            Rectangle::from_size((50, 100).into()),
            "its left half"
        );
        assert_eq!(
            of_back.shown.source,
            Rectangle::from_size((50.0, 100.0).into())
        );
        // Behind a translucent one it shows whole; behind an opaque one as large, not at all.
        let whole = [element(&back, (0, 0), true), element(&front, (0, 0), false)];
        assert_eq!(showing(&whole).len(), 2);
        let hidden = [element(&back, (0, 0), true), element(&front, (0, 0), true)];
        assert_eq!(showing(&hidden).len(), 1);
    }

    #[test]
    fn a_change_of_what_shows_is_seen_and_one_behind_an_opaque_element_is_not() {
        let (back, front) = (Id::new(), Id::new());
        let at = |back_at: (i32, i32), front_at: (i32, i32)| {
            showing(&[
                element(&back, back_at, true),
                element(&front, front_at, true),
            ])
        };
        let last = at((0, 0), (50, 0));
        assert!(same_showing(&last, &at((0, 0), (50, 0))));
        assert!(!same_showing(&last, &at((0, 0), (51, 0))), "one moved");
        assert!(!same_showing(&last, &at((0, 0), (0, 0))), "one is hidden");
        assert!(!same_showing(&last, &[]), "nothing shows");
        // Hidden, it may move behind the one in front.
        let hidden = at((200, 0), (200, 0));
        let mut small = element(&back, (210, 10), true);
        small.shown.pixels.size = (20, 20).into();
        let moved = showing(&[small, element(&front, (200, 0), true)]);
        assert!(same_showing(&hidden, &moved));
        // Another part of its buffer, at the same place.
        let mut elements = [element(&back, (0, 0), true), element(&front, (50, 0), true)];
        elements[0].shown.source.loc.x = 1.0;
        assert!(!same_showing(&last, &showing(&elements)));
        // Apart, two change places in the stack.
        let apart = at((0, 0), (300, 0));
        let mut swapped = [
            element(&front, (300, 0), true),
            element(&back, (0, 0), true),
        ];
        assert!(same_showing(&apart, &showing(&swapped)));
        swapped[0].shown.opacity = 0.5;
        assert!(!same_showing(&apart, &showing(&swapped)));
    }

    /// Smithay sees nothing change where a video is coded otherwise; the rest is not excused.
    #[test]
    fn a_video_coded_anew_shows_something_else_and_it_alone() {
        let (video, beside) = (Id::new(), Id::new());
        let mut elements = [
            element(&video, (0, 0), true),
            element(&beside, (100, 0), true),
        ];
        let last = showing(&elements);
        let site = Some(yuna_colour::video::ChromaSite::Centre);
        elements[0].shown.coding = VideoCoding { codes: None, site };
        let now = showing(&elements);
        assert!(!same_showing(&last, &now));
        assert!(changed_outside(&last, &now, &[]).is_some());
        assert_eq!(coded_anew(&last, &now), [elements[0].shown.pixels]);
        assert_eq!(coded_anew(&now, &now), []);
    }

    /// An output's damage must hold each pixel that shows something else than before.
    #[test]
    fn a_pixel_that_shows_something_else_outside_the_damage_is_found() {
        let (back, front) = (Id::new(), Id::new());
        let at = |front_at: (i32, i32), is_opaque| {
            showing(&[
                element(&back, (0, 0), true),
                element(&front, front_at, is_opaque),
            ])
        };
        let rect = |x, y, width, height| PixelRect {
            x,
            y,
            width,
            height,
        };
        let last = at((50, 0), true);
        assert_eq!(changed_outside(&last, &at((50, 0), true), &[]), None);
        // It slid by 10 pixels: its old place and its new one.
        let slid = at((60, 0), true);
        assert!(changed_outside(&last, &slid, &[]).is_some());
        assert_eq!(
            changed_outside(&last, &slid, &[rect(50, 0, 110, 100)]),
            None
        );
        let uncovered = Rectangle::new((50, 0).into(), (10, 100).into());
        assert_eq!(
            changed_outside(&last, &slid, &[rect(60, 0, 100, 100)]),
            Some(uncovered)
        );
        // It left.
        let alone = showing(&[element(&back, (0, 0), true)]);
        assert!(changed_outside(&last, &alone, &[rect(100, 0, 50, 100)]).is_some());
        assert_eq!(
            changed_outside(&last, &alone, &[rect(50, 0, 100, 100)]),
            None
        );
        // Two that show through each other change places: where both show.
        let through = |under: &Id, over: &Id| {
            let place = |id: &Id| if *id == back { (0, 0) } else { (50, 0) };
            showing(&[
                element(under, place(under), false),
                element(over, place(over), false),
            ])
        };
        let (last, swapped) = (through(&back, &front), through(&front, &back));
        assert!(changed_outside(&last, &swapped, &[rect(0, 0, 50, 100)]).is_some());
        assert_eq!(
            changed_outside(&last, &swapped, &[rect(50, 0, 50, 100)]),
            None
        );
    }
}
