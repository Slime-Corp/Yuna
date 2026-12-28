//! Checks the scene's render list, in the tests, against what Smithay makes of what the clients
//! told ([`elements`]): whatever differs fails the test, with what differs.
//!
//! At each refresh of an output:
//!
//! 1. every element of Smithay's has its entry, in the same order, at the same pixels, showing the
//!    same part of its buffer, turned the same way, at the same opacity, as opaque, and no entry is
//!    left over; where the scene found nothing changed, what shows of Smithay's elements is what
//!    showed at the last frame;
//! 2. each entry names what its surface holds, and what the scene is told changed in a surface's
//!    shared memory is all that changed in it ([`contents`]);
//! 3. every pixel that shows another part of a surface than at the output's last frame, or another
//!    surface, lies in the list's damage;
//! 4. a frame in which Smithay finds nothing to draw gives no list, but in two cases where the scene
//!    draws for nothing: nodes went, slid off the output or moved in the stack, all behind opaque
//!    ones, the scene drawing the old place of a node it no longer draws again without looking
//!    whether it showed; and a line of pixels too many, beside a surface that its viewport crops.
//!
//! How what changed in a buffer becomes damage of an output, and how the lists are drawn, are
//! checked by `yuna-scene`'s and `yuna-render`'s own tests.
//!
//! The scene's damage is not compared with Smithay's rectangle by rectangle: Smithay also draws
//! again what only slid in the stack, and joins rectangles, where the scene does not. So damage that
//! is too large passes: drawn for nothing, never wrong.
//!
//! Smithay and the scene differ in four places, where the scene is right:
//!
//! - a subsurface whose edge falls, on the output, on an exact half pixel left of or above its
//!   corner is a pixel larger in Smithay, which rounds away from zero, and the scene up (ADR-0187):
//!   what a subsurface that starts on the output's edge or before it shows of its buffer is
//!   compared to a pixel;
//! - an opaque region whose edges fall between pixels: the scene rounds it inward and keeps eight
//!   rectangles, Smithay rounds it to the nearest and keeps all. What the scene calls opaque must
//!   be so for Smithay, to a pixel for a part of a surface; the reverse is asked only where the
//!   client tells its whole surface opaque;
//! - an opaque region that changed without damage: nothing changes on screen, and the scene may
//!   draw its box again, or find nothing changed where Smithay hides more or less behind it. What
//!   shows, and what the scene draws where Smithay draws nothing, are not compared then;
//! - a buffer turned by a quarter, flipped or not, and shown in part: Smithay takes the turn the
//!   other way round to find the part, and shows the opposite one, turned by half in the buffer.
//!   It is compared so.
//!
//! A frame's places are not checked, nor the next one's damage, when it shows:
//!
//! - a surface farther than [`FAR`] from its window's corner, which Smithay places wrongly, its
//!   pixels saturating at 32 bits, and the scene rightly;
//! - a node past one of the scene's bounds, which Smithay draws and the scene does not.

mod contents;
mod elements;
mod pixels;
mod places;

use std::collections::HashMap;

use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::Id;
use smithay::utils::Transform;
use wayland_server::protocol::wl_surface::WlSurface;
use yuna_motion::Drawn;
use yuna_scene::{Damage, Latch, NodeId, RenderList};
use yuna_types::OutputId;

use super::copies::Copies;
use super::tree::OutputTree;
use crate::Error;
use crate::output::{OutputMode, VirtualOutput, to_i32};
use crate::render::SessionRenderer;
use crate::state::State;
use crate::xwayland::ShownMenus;

use contents::Contents;
use elements::NoDrawing;
use pixels::Pixels;
use places::{
    Showing, ToldOpaque, changed_outside, check_places, drawn_in_sight, drawn_on, same_showing,
    showing,
};

/// How far from its window's corner a surface may lie, in pixels, for Smithay to place it.
const FAR: f64 = (1 << 30) as f64;

/// The last frame of each output, and what the lists named.
#[derive(Debug)]
pub(super) struct FrameCheck {
    /// Whom Smithay's elements are made for.
    renderer: NoDrawing,
    /// The last frame of each output, unless its next is drawn whole.
    last: HashMap<OutputId, LastFrame>,
    /// The nodes of each output's last list.
    listed: HashMap<OutputId, Vec<NodeId>>,
    contents: Contents,
    pixels: Pixels,
}

/// What Smithay made of an output's last frame.
#[derive(Debug)]
struct LastFrame {
    mode: OutputMode,
    /// Finds what of its elements changed.
    damage: OutputDamageTracker,
    /// What showed of them.
    showing: Vec<Showing>,
    /// What the client of each surface told opaque.
    told_opaque: HashMap<Id, ToldOpaque>,
}

/// What a frame shows, and what the check needs of the feed that wrote its list.
pub(super) struct Checked<'a> {
    pub tree: &'a OutputTree,
    /// The surfaces of the picture fed, in its order.
    pub surfaces: &'a [WlSurface],
    /// Whether a node of it is past one of the scene's bounds.
    pub past_bounds: bool,
    /// Whether the output is to be drawn whole, whatever changed.
    pub whole: bool,
}

impl FrameCheck {
    /// Checks the lists of a renderer that draws no buffer with a side over `longest_side`.
    pub(super) fn new(longest_side: u32) -> FrameCheck {
        FrameCheck {
            renderer: NoDrawing::new(longest_side),
            last: HashMap::new(),
            listed: HashMap::new(),
            contents: Contents::default(),
            pixels: Pixels::default(),
        }
    }

    pub(super) fn output_removed(&mut self, output: OutputId) {
        self.last.remove(&output);
        self.listed.remove(&output);
        self.pixels.forget(output);
    }

    /// Checks `latch`, what the view of `checked`'s tree gave for `output`, which shows `shown`,
    /// against what Smithay makes of the same, and what the scene was told changed against what
    /// `copies` reads.
    pub(super) fn check(
        &mut self,
        (state, output): (&State, &VirtualOutput),
        shown: (&[Drawn], &ShownMenus),
        checked: &Checked,
        copies: &mut Copies,
        latch: &Latch,
    ) {
        self.contents.check_copies(checked.tree.picture(), copies);
        let list = match latch {
            Latch::List(list) => Some(list),
            Latch::Unchanged => None,
            Latch::Busy => panic!("a list of output {} never came back", output.id.0),
        };
        let node_left = list.is_some_and(|list| self.node_left(output.id, list));
        let last = self
            .last
            .remove(&output.id)
            .filter(|last| last.mode == output.mode && !checked.whole);
        let far = FAR / output.mode.scale().get();
        let is_far = checked.tree.surfaces().any(|(shown, _)| {
            let corner = shown.place.corner;
            corner.x.abs() >= far || corner.y.abs() >= far
        });
        if is_far || checked.past_bounds {
            self.pixels.forget(output.id);
            return;
        }
        let elements = elements::elements(&mut self.renderer, state, output, shown);
        let drawn = drawn_on(output, checked, &elements);
        if let Some(list) = list {
            check_places(output, checked, list, &drawn, &mut self.contents);
        }
        let now = showing(&drawn);
        let told_opaque: HashMap<Id, ToldOpaque> = drawn
            .iter()
            .map(|element| (element.surface.clone(), element.told_opaque.clone()))
            .collect();
        let compared = last
            .as_ref()
            .filter(|last| !told_anew(&last.told_opaque, &told_opaque));
        if let Some(last) = compared {
            check_changes(output, list, &last.showing, &now);
        }
        let is_compared = compared.is_some();
        let (mut damage, age) = match last {
            Some(last) => (last.damage, 1),
            None => (damage_tracker(output.mode), 0),
        };
        let nothing_to_draw = match damage.damage_output(age, &elements) {
            Ok((damaged, _)) => damaged.is_none(),
            Err(error) => panic!("output {} has no mode: {error}", output.id.0),
        };
        if let Some(list) = list.filter(|_| is_compared && nothing_to_draw) {
            let is_known = drawn_in_sight(list).is_some_and(|rects| match rects.is_empty() {
                true => checked.tree.rearranged() || node_left,
                false => rects
                    .iter()
                    .all(|rect| rect.size.w == 1 || rect.size.h == 1),
            });
            assert!(
                is_known,
                "output {}: Smithay finds nothing to draw, the scene {:?} of {:#?}",
                output.id.0,
                list.damage(1),
                list.entries()
            );
        }
        self.last.insert(
            output.id,
            LastFrame {
                mode: output.mode,
                damage,
                showing: now,
                told_opaque,
            },
        );
    }

    /// Checks the pixels GLES drew on `output`: `drawing` is what drawing gave.
    pub(super) fn check_pixels(
        &mut self,
        renderer: &mut SessionRenderer,
        output: &mut VirtualOutput,
        list: Option<&RenderList>,
        drawing: &Result<Option<usize>, Error>,
    ) {
        match drawing {
            Ok(Some(_)) if self.last.contains_key(&output.id) => {
                self.pixels.check(renderer, output, list);
            }
            Ok(_) => {}
            // The buffer may hold part of the frame: the next one has nothing to be compared with.
            Err(_) => self.pixels.forget(output.id),
        }
    }

    /// Whether `list`, the new list of `output`, lacks a node its last one drew. It is the last one
    /// from now on.
    fn node_left(&mut self, output: OutputId, list: &RenderList) -> bool {
        let nodes: Vec<NodeId> = list.entries().iter().map(|entry| entry.node).collect();
        let last = self.listed.insert(output, nodes.clone());
        last.is_some_and(|last| last.iter().any(|node| !nodes.contains(node)))
    }
}

fn damage_tracker(mode: OutputMode) -> OutputDamageTracker {
    let size = (to_i32(mode.width()), to_i32(mode.height()));
    OutputDamageTracker::new(size, mode.scale().get(), Transform::Normal)
}

/// Whether the client of a surface drawn at the last frame too tells another opaque region than
/// then.
fn told_anew(last: &HashMap<Id, ToldOpaque>, now: &HashMap<Id, ToldOpaque>) -> bool {
    now.iter()
        .any(|(surface, told)| last.get(surface).is_some_and(|last| last != told))
}

/// Checks what the scene drew of what changed on `output` since its last frame, when `last` showed
/// and `now` does: `list`, or nothing.
fn check_changes(
    output: &VirtualOutput,
    list: Option<&RenderList>,
    last: &[Showing],
    now: &[Showing],
) {
    let Some(list) = list else {
        assert!(
            same_showing(last, now),
            "output {}: the scene found nothing changed, but what showed was {last:#?} and is \
             {now:#?}",
            output.id.0
        );
        return;
    };
    let Damage::Rects(damage) = list.damage(1) else {
        return;
    };
    if let Some(pixels) = changed_outside(last, now, damage) {
        panic!(
            "output {}: {pixels:?} shows something else, outside the scene's damage {damage:?}; \
             what showed was {last:#?} and is {now:#?}",
            output.id.0
        );
    }
}
