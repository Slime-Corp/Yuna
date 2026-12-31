//! The windows the core knows, whichever shell their clients speak: one record each
//! ([`Toplevel`]), found by its surface or, while the layout holds it, by its id there.
//!
//! What is counted and listed of them, their ids in order, how many each client has, which wait hidden
//! for frame callbacks, is kept here in step with the records: a window opens, closes, waits and goes
//! by one call each. Nothing else sets what a record says of these (`window`, `hidden_wait`, `owner`).

use std::collections::{BTreeSet, HashMap};
use std::ops::Bound;
use std::time::Duration;

use rustc_hash::FxHashMap;
use yuna_types::WindowId;
use yuna_wayland::ObjectId;

use crate::drawing::frames::HiddenFrames;
use crate::shell::{Toplevel, WindowOwner};

/// Every window with a record, open in the layout or not.
#[derive(Debug)]
pub(crate) struct Windows {
    of_surface: HashMap<ObjectId, Toplevel>,
    /// The surface of each window the layout holds, read in constant time on the paths of every frame.
    surfaces: FxHashMap<WindowId, ObjectId>,
    /// The same windows, in the order they opened: what their descriptions walk, and a page of them from
    /// its cursor.
    in_order: BTreeSet<WindowId>,
    /// How many windows the layout holds of each client, for its cap.
    of_owner: HashMap<WindowOwner, usize>,
    /// The windows no output shows, hidden or refused, that wait for frame callbacks, by when they are due.
    hidden_frames: HiddenFrames<ObjectId>,
    /// The next window's id: ids increase and are never reused.
    next_id: u64,
}

impl Windows {
    /// None yet; the first to open has the id `first`.
    pub(crate) fn new(first: u64) -> Windows {
        Windows {
            of_surface: HashMap::new(),
            surfaces: FxHashMap::default(),
            in_order: BTreeSet::new(),
            of_owner: HashMap::new(),
            hidden_frames: HiddenFrames::default(),
            next_id: first,
        }
    }

    /// The record of the window whose surface is `surface`, if it is a window's.
    pub(crate) fn get(&self, surface: &ObjectId) -> Option<&Toplevel> {
        self.of_surface.get(surface)
    }

    pub(crate) fn get_mut(&mut self, surface: &ObjectId) -> Option<&mut Toplevel> {
        self.of_surface.get_mut(surface)
    }

    pub(crate) fn contains(&self, surface: &ObjectId) -> bool {
        self.of_surface.contains_key(surface)
    }

    /// The record of `window`, one the layout holds.
    pub(crate) fn of(&self, window: WindowId) -> Option<&Toplevel> {
        self.of_surface.get(self.surfaces.get(&window)?)
    }

    pub(crate) fn of_mut(&mut self, window: WindowId) -> Option<&mut Toplevel> {
        self.of_surface.get_mut(self.surfaces.get(&window)?)
    }

    /// Every record, in no order.
    pub(crate) fn all(&self) -> impl Iterator<Item = &Toplevel> + Clone {
        self.of_surface.values()
    }

    /// The windows the layout holds, in the order they opened.
    pub(crate) fn open(&self) -> impl Iterator<Item = WindowId> {
        self.in_order.iter().copied()
    }

    /// Those that opened after `window`; all of them for none.
    pub(crate) fn open_after(&self, window: Option<WindowId>) -> impl Iterator<Item = WindowId> {
        let from = window.map_or(Bound::Unbounded, Bound::Excluded);
        self.in_order.range((from, Bound::Unbounded)).copied()
    }

    /// How many windows the layout holds.
    pub(crate) fn open_count(&self) -> usize {
        self.surfaces.len()
    }

    /// How many of them are `owner`'s.
    pub(crate) fn open_count_of(&self, owner: &WindowOwner) -> usize {
        self.of_owner.get(owner).copied().unwrap_or(0)
    }

    /// The id that the next window to open has.
    pub(crate) fn next_id(&self) -> WindowId {
        WindowId(self.next_id)
    }

    /// `surface` is a window's from now on, not open yet. One that has a record keeps it.
    pub(crate) fn insert(&mut self, surface: ObjectId, record: impl FnOnce() -> Toplevel) {
        self.of_surface.entry(surface).or_insert_with(record);
    }

    /// The layout holds the window of `surface`, by the id [`Windows::next_id`] gave: it counts as one of
    /// `owner`, and waits hidden no more.
    pub(crate) fn opened(&mut self, surface: &ObjectId, owner: Option<WindowOwner>) {
        self.stops_waiting(surface);
        let window = self.next_id();
        self.next_id += 1;
        let Some(toplevel) = self.of_surface.get_mut(surface) else {
            return;
        };
        if let Some(owner) = &owner {
            *self.of_owner.entry(owner.clone()).or_default() += 1;
        }
        toplevel.window = Some(window);
        toplevel.owner = owner;
        self.surfaces.insert(window, surface.clone());
        self.in_order.insert(window);
    }

    /// The window of `surface` leaves the layout: which it was, if it was open. It waits for no callback
    /// until it opens again.
    pub(crate) fn closed(&mut self, surface: &ObjectId) -> Option<WindowId> {
        let toplevel = self.of_surface.get_mut(surface)?;
        let window = toplevel.window.take()?;
        if let Some(owner) = toplevel.owner.take()
            && let Some(count) = self.of_owner.get_mut(&owner)
        {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.of_owner.remove(&owner);
            }
        }
        self.surfaces.remove(&window);
        self.in_order.remove(&window);
        self.stops_waiting(surface);
        Some(window)
    }

    /// `surface` is no window's any more.
    pub(crate) fn remove(&mut self, surface: &ObjectId) {
        self.closed(surface);
        self.stops_waiting(surface);
        self.of_surface.remove(surface);
    }

    /// The window of `surface`, which no output shows, waits for frame callbacks due at `due`, unless it
    /// waits already.
    pub(crate) fn waits(&mut self, surface: &ObjectId, due: Duration) {
        if let Some(toplevel) = self.of_surface.get_mut(surface)
            && toplevel.hidden_wait.is_none()
        {
            toplevel.hidden_wait = Some(self.hidden_frames.add(due, surface.clone()));
        }
    }

    /// The window of `surface` waits hidden for frame callbacks no more.
    pub(crate) fn stops_waiting(&mut self, surface: &ObjectId) {
        let toplevel = self.of_surface.get_mut(surface);
        if let Some(wait) = toplevel.and_then(|toplevel| toplevel.hidden_wait.take()) {
            self.hidden_frames.remove(wait);
        }
    }

    /// When the first of those that wait hidden is due its callbacks; none when none waits.
    pub(crate) fn earliest_due(&self) -> Option<Duration> {
        self.hidden_frames.earliest()
    }

    /// Takes the hidden windows whose callbacks are due at `now`, the earliest first: they wait no more.
    pub(crate) fn take_due(&mut self, now: Duration) -> Vec<ObjectId> {
        let due = self.hidden_frames.take_due(now);
        for surface in &due {
            if let Some(toplevel) = self.of_surface.get_mut(surface) {
                toplevel.hidden_wait = None;
            }
        }
        due
    }

    /// Whether what is counted and listed is what the records say, for tests (`State::check_windows`): says
    /// what is not.
    pub(crate) fn check(&self) -> Result<(), String> {
        for (window, surface) in &self.surfaces {
            let toplevel = self
                .get(surface)
                .ok_or_else(|| format!("window {} has no toplevel", window.0))?;
            if toplevel.window != Some(*window) {
                return Err(format!(
                    "window {}'s toplevel holds {:?}",
                    window.0, toplevel.window
                ));
            }
        }
        for (surface, toplevel) in &self.of_surface {
            if let Some(window) = toplevel.window
                && self.surfaces.get(&window) != Some(surface)
            {
                return Err(format!("{surface:?}'s window {} is not recorded", window.0));
            }
        }
        let ids: BTreeSet<WindowId> = self.surfaces.keys().copied().collect();
        if ids != self.in_order {
            return Err(format!(
                "the ids in order, {:?}, are not those of the windows, {ids:?}",
                self.in_order
            ));
        }
        let mut counted: HashMap<WindowOwner, usize> = HashMap::new();
        for toplevel in self.all() {
            if let (Some(_), Some(owner)) = (toplevel.window, &toplevel.owner) {
                *counted.entry(owner.clone()).or_default() += 1;
            }
        }
        if counted != self.of_owner {
            return Err(format!(
                "the windows counted per client, {:?}, are not those mapped, {counted:?}",
                self.of_owner
            ));
        }
        let waits = self.all().filter_map(|toplevel| toplevel.hidden_wait);
        if !self.hidden_frames.holds(waits) {
            return Err(
                "the hidden windows counted waiting are not the toplevels that hold a wait"
                    .to_owned(),
            );
        }
        Ok(())
    }
}
