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

use yuna_types::{OutputId, Rect};
use yuna_wayland::ObjectId;

use super::OpenPopup;
use crate::output::OutputState;
use crate::rest::DrawCause;
use crate::shell::bounds_of_tree;
use crate::state::State;

/// The outputs that show a popup beside its own, and where it is, in the layout.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Beside {
    /// Its root's window geometry's corner.
    pub root: (f64, f64),
    /// What its surfaces cover.
    covers: Rect,
    pub outputs: Vec<OutputId>,
}

/// What a commit in a popup brought.
#[derive(Debug, Clone, Copy)]
pub(super) struct Committed<'a> {
    pub popup: &'a ObjectId,
    /// Whether it has something new to show; else its client may only have moved it, or asked to be
    /// called back.
    pub content: bool,
}

impl State {
    /// The popups of the seat's other outputs that show on `output` too, back to front, each with where its
    /// root is, as a window has its rectangle.
    pub(crate) fn popups_from_beside(&self, output: &OutputState) -> Vec<(Rect, &OpenPopup)> {
        // Nearly always: a seat with one output.
        if self.outputs.len() < 2 {
            return Vec::new();
        }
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
    /// own. Those for which that changes draw again, as do those that show the popup `committed`.
    pub(super) fn show_popups_beside(&mut self, root: &ObjectId, committed: Option<Committed<'_>>) {
        let place = self.place_of_root(root);
        let mut news = Vec::new();
        for popup in self.popups.of(root) {
            let beside = place.map_or_else(Beside::default, |(shown_on, root)| {
                self.what_is_beside(shown_on, root, popup)
            });
            let committed = committed.filter(|it| it.popup == popup.surface());
            if beside != popup.beside || committed.is_some() && !beside.outputs.is_empty() {
                let content = beside != popup.beside || committed.is_some_and(|it| it.content);
                news.push((popup.clone(), beside, content));
            }
        }
        // Its window may have moved to an output beside, which is its own from now on.
        let own = self.output_of_root(root);
        for (before, beside, content) in news {
            let mut still = beside.outputs.clone();
            self.popups.set_beside(before.surface(), beside);
            for &output in &still {
                // Its tree may have a new surface.
                self.tree_enters(output, &before.shown);
                if content {
                    self.schedule_refresh_for_content(output, DrawCause::Popups);
                } else {
                    // As its own output does: it draws if something moved.
                    self.arm_refresh(output);
                }
            }
            still.extend(own);
            self.leaves_beside(&before, &still);
        }
    }

    /// The outputs that show the popup of `surface` beside its own; none for what is no open popup.
    pub(crate) fn outputs_beside_of(&self, surface: &ObjectId) -> Vec<OutputId> {
        let popup = self.popups.get(surface);
        popup.map_or_else(Vec::new, |popup| popup.beside.outputs.clone())
    }

    /// `popup` shows no more on the outputs beside where it did, but for those of `still`.
    pub(super) fn leaves_beside(&mut self, popup: &OpenPopup, still: &[OutputId]) {
        for &output in popup.beside.outputs.iter().filter(|it| !still.contains(it)) {
            self.tree_leaves(output, &popup.shown);
            self.schedule_refresh_for_content(output, DrawCause::Popups);
        }
    }

    /// `output` is removed: the popups that showed there from beside leave it. The next arrangement works out
    /// where they show from then on.
    pub(crate) fn popups_leave_removed(&mut self, output: OutputId) {
        let shown = self.popups.beside(output);
        let leaving: Vec<_> = shown.map(|popup| popup.shown.clone()).collect();
        for tree in leaving {
            self.tree_leaves(output, &tree);
        }
    }

    /// The output that shows the window or the layer surface `root`, and where its window geometry has its
    /// corner, in the layout; none while none does, nor for a window on its way out of view.
    fn place_of_root(&self, root: &ObjectId) -> Option<(OutputId, (f64, f64))> {
        if self.is_locked() {
            return None;
        }
        if let Some(toplevel) = self.windows.get(root) {
            let output = toplevel.shown_on?;
            let rect = self.placed_in_view(output, toplevel.window?)?;
            return Some((output, (rect.x, rect.y)));
        }
        let (output, (x, y)) = self.layer_shell.shown_at(root)?;
        let corner = self.outputs[self.output_index(output)?].rect;
        Some((output, (corner.x + f64::from(x), corner.y + f64::from(y))))
    }

    /// What the outputs of the seat of `shown_on`, but that one, show of `popup`, whose root is at `root`.
    fn what_is_beside(&self, shown_on: OutputId, root: (f64, f64), popup: &OpenPopup) -> Beside {
        let Some(own) = self.output_index(shown_on) else {
            return Beside::default();
        };
        let seat = self.outputs[own].seat;
        let mut beside = self
            .outputs
            .iter()
            .filter(|output| output.seat == seat && output.id != shown_on)
            .peekable();
        // Nearly always: nothing to measure.
        if beside.peek().is_none() {
            return Beside::default();
        }
        let bounds = bounds_of_tree(&popup.shown);
        let (x, y) = popup.surface_corner();
        let covers = Rect {
            x: root.0 + x + bounds.x,
            y: root.1 + y + bounds.y,
            w: bounds.w,
            h: bounds.h,
        };
        let has_image = covers.w > 0.0 && covers.h > 0.0;
        let shows = |output: &&OutputState| {
            has_image && covers.overlaps(&output.rect) && !output.is_to_be_covered()
        };
        let outputs: Vec<OutputId> = beside.filter(shows).map(|output| output.id).collect();
        if outputs.is_empty() {
            return Beside::default();
        }
        Beside {
            root,
            covers,
            outputs,
        }
    }
}
