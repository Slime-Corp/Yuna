//! The popups that are open: which window or layer surface each is on, and where.
//!
//! Every popup hangs from its parent, a popup too or the *root* that they all belong to. Those of
//! one root are one list, in the order that they opened: xdg-shell stacks a new popup on top of all
//! those before it, and a parent always comes before what hangs from it. Each has its place from
//! the root's window geometry worked out as it changes, so that a frame reads the list and nothing
//! else, without a search nor an allocation.
//!
//! It knows surfaces by their ids, and tells nobody anything: `popups.rs` does.

use rustc_hash::FxHashMap;
use yuna_types::OutputId;
use yuna_wayland::ObjectId;

use super::beside::Beside;
use super::{MAX_POPUP_DEPTH, MAX_POPUPS_PER_WINDOW};

/// A popup that is open. `T` is what its reader needs of it: its surface, to draw it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Popup<T> {
    pub shown: T,
    surface: ObjectId,
    parent: ObjectId,
    /// How many popups it hangs from, itself counted.
    depth: usize,
    /// Its window geometry's corner, from its parent's.
    in_parent: (i32, i32),
    /// Its window geometry's corner, from its root's.
    pub at: (i32, i32),
    /// Its window geometry's corner in its own surface.
    pub geometry: (i32, i32),
    /// How many popups opened before it, of any root.
    pub opened: u64,
    /// The outputs that show it beside its own (`popups/beside.rs`).
    pub beside: Beside,
}

impl<T> Popup<T> {
    pub(crate) fn surface(&self) -> &ObjectId {
        &self.surface
    }

    /// The surface it opened on, a popup's or its root.
    pub(crate) fn parent(&self) -> &ObjectId {
        &self.parent
    }

    /// Its surface's corner, from its root's window geometry's: in floats, a client may put its
    /// geometry anywhere in its surface.
    pub(crate) fn surface_corner(&self) -> (f64, f64) {
        (
            f64::from(self.at.0) - f64::from(self.geometry.0),
            f64::from(self.at.1) - f64::from(self.geometry.1),
        )
    }
}

/// Why a popup does not open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// Its parent is a popup that is closed.
    ParentClosed,
    /// It is [`MAX_POPUP_DEPTH`] popups deep already.
    TooDeep,
    /// Its root has [`MAX_POPUPS_PER_WINDOW`] popups.
    TooMany,
    /// It is open already.
    Open,
}

/// The popups of every root.
#[derive(Debug)]
pub(crate) struct Popups<T> {
    /// Each root's, in the order that they opened: back to front. None is empty.
    of_root: FxHashMap<ObjectId, Vec<Popup<T>>>,
    /// The root of each popup.
    roots: FxHashMap<ObjectId, ObjectId>,
    /// How many popups opened.
    opened: u64,
}

impl<T> Default for Popups<T> {
    fn default() -> Self {
        Popups {
            of_root: FxHashMap::default(),
            roots: FxHashMap::default(),
            opened: 0,
        }
    }
}

impl<T> Popups<T> {
    /// Opens the popup of `surface` on `parent`, a popup too if `on_popup`, else the root; at its
    /// parent's corner until it is [moved](Popups::moved).
    pub(crate) fn open(
        &mut self,
        surface: ObjectId,
        shown: T,
        parent: &ObjectId,
        on_popup: bool,
    ) -> Result<(), Refused> {
        if self.roots.contains_key(&surface) {
            return Err(Refused::Open);
        }
        let (root, depth, at) = if on_popup {
            let above = self.get(parent).ok_or(Refused::ParentClosed)?;
            (self.roots[parent].clone(), above.depth + 1, above.at)
        } else {
            (parent.clone(), 1, (0, 0))
        };
        if depth > MAX_POPUP_DEPTH {
            return Err(Refused::TooDeep);
        }
        if self.of(&root).len() >= MAX_POPUPS_PER_WINDOW {
            return Err(Refused::TooMany);
        }
        self.roots.insert(surface.clone(), root.clone());
        self.of_root.entry(root).or_default().push(Popup {
            shown,
            surface,
            parent: parent.clone(),
            depth,
            in_parent: (0, 0),
            at,
            geometry: (0, 0),
            opened: self.opened,
            beside: Beside::default(),
        });
        self.opened += 1;
        Ok(())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.of_root.is_empty()
    }

    /// The root of the popup of `surface`; none if it is no open popup.
    pub(crate) fn root_of(&self, surface: &ObjectId) -> Option<&ObjectId> {
        self.roots.get(surface)
    }

    /// The popups of `root`, back to front.
    pub(crate) fn of(&self, root: &ObjectId) -> &[Popup<T>] {
        // Nearly always: a frame that shows no menu looks nothing up.
        if self.is_empty() {
            return &[];
        }
        self.of_root.get(root).map_or(&[], Vec::as_slice)
    }

    /// The popup of `surface`, if it is open.
    pub(crate) fn get(&self, surface: &ObjectId) -> Option<&Popup<T>> {
        let popups = self.of(self.roots.get(surface)?);
        popups.iter().find(|popup| popup.surface == *surface)
    }

    /// A popup that is open on that of `surface`, if any is.
    pub(crate) fn on(&self, surface: &ObjectId) -> Option<&Popup<T>> {
        let popups = self.of(self.roots.get(surface)?);
        popups.iter().find(|popup| popup.parent == *surface)
    }

    /// The popup of `surface` committed: its window geometry's corner is at `in_parent` from its
    /// parent's, and at `geometry` in its own surface. Those that hang from it follow. True if they moved.
    pub(crate) fn moved(
        &mut self,
        surface: &ObjectId,
        in_parent: (i32, i32),
        geometry: (i32, i32),
    ) -> bool {
        let popups = self.roots.get(surface);
        let Some(popups) = popups.and_then(|root| self.of_root.get_mut(root)) else {
            return false;
        };
        let Some(from) = popups.iter().position(|popup| popup.surface == *surface) else {
            return false;
        };
        popups[from].geometry = geometry;
        if popups[from].in_parent == in_parent {
            return false;
        }
        popups[from].in_parent = in_parent;
        // A parent comes before what hangs from it: its own place is right by then.
        for index in from..popups.len() {
            let (before, rest) = popups.split_at_mut(index);
            let popup = &mut rest[0];
            let parent = before.iter().find(|it| it.surface == popup.parent);
            let corner = parent.map_or((0, 0), |parent| parent.at);
            popup.at = (
                corner.0.saturating_add(popup.in_parent.0),
                corner.1.saturating_add(popup.in_parent.1),
            );
        }
        true
    }

    /// The popups that `output` shows beside their own.
    pub(crate) fn beside(&self, output: OutputId) -> impl Iterator<Item = &Popup<T>> {
        let popups = self.of_root.values().flatten();
        popups.filter(move |popup| popup.beside.outputs.contains(&output))
    }

    /// The outputs that show the popup of `surface` beside its own are those of `beside`: the ones before are
    /// given.
    pub(crate) fn set_beside(&mut self, surface: &ObjectId, beside: Beside) -> Beside {
        let popups = self.roots.get(surface);
        let mut popups = popups
            .and_then(|root| self.of_root.get_mut(root))
            .into_iter()
            .flatten();
        let popup = popups.find(|popup| popup.surface == *surface);
        popup.map_or_else(Beside::default, |popup| {
            std::mem::replace(&mut popup.beside, beside)
        })
    }

    /// Closes the popup of `surface` and those that hang from it: they are given, the topmost first.
    pub(crate) fn close(&mut self, surface: &ObjectId) -> Vec<Popup<T>> {
        let Some(root) = self.roots.get(surface).cloned() else {
            return Vec::new();
        };
        let Some(popups) = self.of_root.get_mut(&root) else {
            return Vec::new();
        };
        let mut closed: Vec<Popup<T>> = Vec::new();
        let mut index = 0;
        while let Some(popup) = popups.get(index) {
            let goes_with = |it: &Popup<T>| it.surface == popup.parent;
            if popup.surface == *surface || closed.iter().any(goes_with) {
                closed.push(popups.remove(index));
            } else {
                index += 1;
            }
        }
        if popups.is_empty() {
            self.of_root.remove(&root);
        }
        for popup in &closed {
            self.roots.remove(&popup.surface);
        }
        closed.reverse();
        closed
    }

    /// Closes every popup of `root`: they are given, the topmost first.
    pub(crate) fn close_all(&mut self, root: &ObjectId) -> Vec<Popup<T>> {
        let mut closed = self.of_root.remove(root).unwrap_or_default();
        for popup in &closed {
            self.roots.remove(&popup.surface);
        }
        closed.reverse();
        closed
    }

    /// Every root that has a popup.
    pub(crate) fn roots(&self) -> impl Iterator<Item = &ObjectId> {
        self.of_root.keys()
    }

    /// Checks that the two indexes agree, for tests. Says which rule is broken.
    pub(crate) fn check(&self) -> Result<(), String> {
        let mut listed = 0;
        for (root, popups) in &self.of_root {
            if popups.is_empty() || popups.len() > MAX_POPUPS_PER_WINDOW {
                return Err(format!("{root:?} has a list of {} popups", popups.len()));
            }
            for (index, popup) in popups.iter().enumerate() {
                listed += 1;
                let surface = &popup.surface;
                if self.roots.get(surface) != Some(root) {
                    return Err(format!(
                        "the popup {surface:?} is listed on {root:?}, not its root"
                    ));
                }
                let parent = popups[..index].iter().find(|it| it.surface == popup.parent);
                let (depth, corner) = match parent {
                    Some(parent) => (parent.depth + 1, parent.at),
                    None if popup.parent == *root => (1, (0, 0)),
                    None => return Err(format!("the popup {surface:?} has no parent before it")),
                };
                let at = (
                    corner.0.saturating_add(popup.in_parent.0),
                    corner.1.saturating_add(popup.in_parent.1),
                );
                if (popup.depth, popup.at) != (depth, at) {
                    return Err(format!(
                        "the popup {surface:?} is not {depth} deep at {at:?}"
                    ));
                }
            }
        }
        // Each listed has its root: as many roots leave none over, and no popup listed twice.
        if listed != self.roots.len() {
            return Err(format!("{listed} popups, {} roots", self.roots.len()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
