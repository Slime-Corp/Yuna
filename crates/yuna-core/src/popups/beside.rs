//! What of a popup goes past an edge of its output, onto the outputs of its seat beside it.
//!
//! A popup is its window's, on the output that shows that window: it is placed within it, and called back and
//! told presented by its frames. Where it goes past an edge all the same, the outputs there draw the
//! rest over their windows, each at its own scale, but under a fullscreen window: nothing comes over
//! a game.
//!
//! Each popup keeps which outputs show it so, worked out as it commits, as windows are arranged and as layer
//! surfaces move, never by a frame. They draw again as it changes or goes, and its surfaces enter
//! and leave them. A window that moves has its popups beside at once where it goes.

use smithay::desktop::utils::bbox_from_surface_tree;
use wayland_server::protocol::wl_surface::WlSurface;
use yuna_types::{OutputId, Rect};
use yuna_wayland::ObjectId;

use super::Popup;
use crate::output::OutputState;
use crate::rest::DrawCause;
use crate::state::State;

/// The outputs that show a popup beside its own, and where its root's window geometry is, in the layout.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Beside {
    pub root: (f64, f64),
    pub outputs: Vec<OutputId>,
}

impl State {
    /// The popups of the seat's other outputs that show on `output` too, back to front, each with where its
    /// root is, as a window has its rectangle.
    pub(crate) fn popups_from_beside(
        &self,
        output: &OutputState,
    ) -> Vec<(Rect, &Popup<WlSurface>)> {
        let mut shown: Vec<_> = self.popups.beside(output.id).collect();
        // Of several windows, the last to open is on top, as on one.
        shown.sort_unstable_by_key(|popup| popup.opened);
        let with_root = shown.into_iter().map(|popup| {
            let (x, y) = popup.beside.root;
            let (w, h) = (0.0, 0.0);
            (Rect { x, y, w, h }, popup)
        });
        with_root.collect()
    }

    /// Works out again which outputs show the popups of the window or the layer surface `root` beside its
    /// own. Those for which that changes draw again, as do those that show `changed`, a popup that has
    /// something new to show.
    pub(super) fn show_popups_beside(&mut self, root: &ObjectId, changed: Option<&ObjectId>) {
        let place = self.place_of_root(root);
        let mut news = Vec::new();
        for popup in self.popups.of(root) {
            let beside = place.map_or_else(Beside::default, |(shown_on, root)| Beside {
                root,
                outputs: self.outputs_beside(shown_on, root, popup),
            });
            let is_new = beside.outputs != popup.beside.outputs
                || !beside.outputs.is_empty() && beside.root != popup.beside.root;
            // Its tree may have a new surface, which enters them.
            if is_new || changed == Some(popup.surface()) && !beside.outputs.is_empty() {
                news.push((popup.surface().clone(), popup.shown.clone(), beside));
            }
        }
        for (surface, shown, beside) in news {
            let outputs = beside.outputs.clone();
            let before = self.popups.set_beside(&surface, beside);
            for &output in &outputs {
                self.tree_enters(output, &shown);
                self.schedule_refresh_for_content(output, DrawCause::Popups);
            }
            self.leaves_beside(&shown, &before, &outputs);
        }
    }

    /// The popup whose surface is `shown` shows no more on the outputs of `before`, but for those of `still`.
    pub(super) fn leaves_beside(&mut self, shown: &WlSurface, before: &Beside, still: &[OutputId]) {
        for &output in before.outputs.iter().filter(|it| !still.contains(it)) {
            self.tree_leaves(output, shown);
            self.schedule_refresh_for_content(output, DrawCause::Popups);
        }
    }

    /// The output that shows the window or the layer surface `root`, and where its window geometry has its
    /// corner, in the layout; none while none does.
    fn place_of_root(&self, root: &ObjectId) -> Option<(OutputId, (f64, f64))> {
        if self.is_locked() {
            return None;
        }
        if let Some(toplevel) = root.raw().and_then(|root| self.toplevels.get(root)) {
            let output = toplevel.shown_on?;
            let rect = self.placed_on(output, toplevel.window?)?;
            return Some((output, (rect.x, rect.y)));
        }
        let (output, (x, y)) = self.layer_shell.shown_at(root)?;
        let corner = self.outputs[self.output_index(output)?].rect;
        Some((output, (corner.x + f64::from(x), corner.y + f64::from(y))))
    }

    /// The outputs of the seat of `shown_on`, but that one, that show some of `popup`, whose root is at `root`.
    fn outputs_beside(
        &self,
        shown_on: OutputId,
        root: (f64, f64),
        popup: &Popup<WlSurface>,
    ) -> Vec<OutputId> {
        let Some(own) = self.output_index(shown_on) else {
            return Vec::new();
        };
        let seat = self.outputs[own].seat;
        let mut beside = self
            .outputs
            .iter()
            .filter(|output| output.seat == seat && output.id != shown_on)
            .peekable();
        // Nearly always: nothing to measure.
        if beside.peek().is_none() {
            return Vec::new();
        }
        let bounds = bbox_from_surface_tree(&popup.shown, (0, 0));
        let (x, y) = popup.surface_corner();
        let rect = Rect {
            x: root.0 + x + f64::from(bounds.loc.x),
            y: root.1 + y + f64::from(bounds.loc.y),
            w: f64::from(bounds.size.w),
            h: f64::from(bounds.size.h),
        };
        beside
            .filter(|output| rect.overlaps(&output.rect) && !output.is_to_be_covered())
            .map(|output| output.id)
            .collect()
    }
}
