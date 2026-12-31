//! `wl_output` and `xdg-output`, a protocol module in Yuna's own shape
//! ([the rules](../../../../docs/rules/protocol-modules.md)): the objects that clients have of each
//! output, what they are told of it, and the surfaces that it shows, each told which outputs it is on.
//!
//! An output that goes keeps its record until its global is destroyed, for a client that binds it
//! before it reads that it went, or that asks its `zxdg_output_v1`; no request of another protocol finds it
//! any more. Past that, its clients' objects are told nothing.

use rustc_hash::{FxHashMap, FxHashSet};
use yuna_types::OutputId;
use yuna_wayland::output::{OutputEvent, XdgOutputEvent};
use yuna_wayland::{ObjectHandle, ObjectId};

/// The version of `wl_output` from which it tells its scale, and that it told all.
const SCALE_AND_DONE_SINCE: u32 = 2;
/// The version of `wl_output` from which it tells its name and its description.
const NAME_SINCE: u32 = 4;
/// The version of `zxdg_output_v1` from which it tells its name and its description.
const XDG_NAME_SINCE: u32 = 2;
/// The version of `zxdg_output_v1` from which `wl_output` tells that it told all in its place.
const XDG_DONE_ENDS: u32 = 3;

/// Who an output is, for as long as it lives.
#[derive(Debug, Clone)]
pub(crate) struct OutputName {
    pub name: String,
    pub make: String,
    pub model: String,
}

impl OutputName {
    /// What to call it before a person.
    fn description(&self) -> String {
        format!("{} - {} - {}", self.make, self.model, self.name)
    }
}

/// Where an output is and what it is driven at, which may change.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct OutputPlace {
    /// Of its top-left corner, in logical units.
    pub position: (i32, i32),
    /// In physical pixels.
    pub size: (i32, i32),
    /// In millihertz.
    pub refresh: i32,
    /// Physical pixels per logical unit.
    pub scale: f64,
}

impl OutputPlace {
    fn mode(&self) -> OutputEvent {
        OutputEvent::Mode {
            size: self.size,
            refresh: self.refresh,
        }
    }

    fn geometry(&self, name: &OutputName) -> OutputEvent {
        OutputEvent::Geometry {
            position: self.position,
            make: name.make.clone(),
            model: name.model.clone(),
        }
    }

    /// The whole number at or above its scale, in the units of a client that has `client_scale` of them
    /// per logical unit.
    fn whole_scale(&self, client_scale: f64) -> OutputEvent {
        OutputEvent::Scale((self.scale.ceil() / client_scale).ceil().max(1.0) as i32)
    }

    fn logical_position(&self, client_scale: f64) -> XdgOutputEvent {
        let in_client = |logical: i32| (f64::from(logical) * client_scale).round() as i32;
        XdgOutputEvent::LogicalPosition(in_client(self.position.0), in_client(self.position.1))
    }

    fn logical_size(&self, client_scale: f64) -> XdgOutputEvent {
        let in_client = |physical: i32| (f64::from(physical) / self.scale * client_scale).round();
        XdgOutputEvent::LogicalSize(in_client(self.size.0) as i32, in_client(self.size.1) as i32)
    }
}

/// What the core is to send, in order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Told {
    /// To a `wl_output`.
    Output(ObjectId, OutputEvent),
    /// To a `zxdg_output_v1`.
    XdgOutput(ObjectId, XdgOutputEvent),
    /// A surface shows on the output of a `wl_output`.
    Enter { surface: ObjectId, output: ObjectId },
    /// A surface shows there no more.
    Leave { surface: ObjectId, output: ObjectId },
}

/// A client's object of an output, a `wl_output` or a `zxdg_output_v1`.
#[derive(Debug)]
struct Object {
    handle: ObjectHandle,
    /// How many of its client's units a logical one is: 1 but for Xwayland.
    client_scale: f64,
}

#[derive(Debug)]
struct Record {
    name: OutputName,
    place: OutputPlace,
    /// Its clients' `wl_output`, in the order they were bound.
    bound: Vec<Object>,
    /// Its clients' `zxdg_output_v1`.
    xdg: Vec<Object>,
    /// The surfaces that it shows, each told so.
    surfaces: FxHashSet<ObjectId>,
    is_gone: bool,
}

/// The objects that clients have of every output.
#[derive(Debug, Default)]
pub(crate) struct OutputObjects {
    by_output: FxHashMap<OutputId, Record>,
    /// The output of each `wl_output` and `zxdg_output_v1`, that may have gone before it.
    output_of: FxHashMap<ObjectId, OutputId>,
}

impl OutputObjects {
    pub(crate) fn output_added(&mut self, output: OutputId, name: OutputName, place: OutputPlace) {
        let record = Record {
            name,
            place,
            bound: Vec::new(),
            xdg: Vec::new(),
            surfaces: FxHashSet::default(),
            is_gone: false,
        };
        self.by_output.insert(output, record);
    }

    /// `output` is gone: it shows nothing, and no request of another protocol finds it.
    pub(crate) fn output_removed(&mut self, output: OutputId) {
        if let Some(record) = self.by_output.get_mut(&output) {
            record.is_gone = true;
            record.surfaces.clear();
        }
    }

    /// The global of `output`, gone before, is destroyed: no client binds it any more.
    pub(crate) fn global_destroyed(&mut self, output: OutputId) {
        self.by_output.remove(&output);
    }

    /// The output that a client's `wl_output` names, while it lives.
    pub(crate) fn output_of(&self, object: &ObjectId) -> Option<OutputId> {
        let output = *self.output_of.get(object)?;
        (!self.by_output.get(&output)?.is_gone).then_some(output)
    }

    /// The `wl_output` of `output` that the client of `surface` has.
    pub(crate) fn of_client(
        &self,
        output: OutputId,
        surface: &ObjectId,
    ) -> impl Iterator<Item = &ObjectId> {
        let bound = self.by_output.get(&output).map(|record| &record.bound);
        let objects = bound.into_iter().flatten().map(|object| object.handle.id());
        objects.filter(|object| object.same_client_as(surface))
    }

    /// A client, with `client_scale` of its units per logical one, bound `output`: `object` is its
    /// `wl_output`.
    pub(crate) fn bound(
        &mut self,
        output: OutputId,
        object: &ObjectHandle,
        client_scale: f64,
    ) -> Vec<Told> {
        let Some(record) = self.by_output.get_mut(&output) else {
            return Vec::new();
        };
        let (name, place) = (&record.name, &record.place);
        let mut events = vec![place.geometry(name), place.mode()];
        if object.version() >= NAME_SINCE {
            events.push(OutputEvent::Name(name.name.clone()));
            events.push(OutputEvent::Description(name.description()));
        }
        if object.version() >= SCALE_AND_DONE_SINCE {
            events.push(place.whole_scale(client_scale));
            events.push(OutputEvent::Done);
        }
        let events = events.into_iter();
        let shown = record.surfaces.iter();
        let shown = shown.filter(|surface| surface.same_client_as(object.id()));
        let told = events
            .map(|event| Told::Output(object.id().clone(), event))
            .chain(shown.map(|surface| Told::Enter {
                surface: surface.clone(),
                output: object.id().clone(),
            }))
            .collect();
        record.bound.push(Object {
            handle: object.clone(),
            client_scale,
        });
        self.output_of.insert(object.id().clone(), output);
        told
    }

    /// A client, with `client_scale` of its units per logical one, asks the `zxdg_output_v1` `object` of
    /// the output that its `wl_output` `of` names.
    pub(crate) fn xdg_output_asked(
        &mut self,
        object: &ObjectHandle,
        of: &ObjectId,
        client_scale: f64,
    ) -> Vec<Told> {
        let Some(output) = self.output_of.get(of).copied() else {
            return Vec::new();
        };
        let Some(record) = self.by_output.get_mut(&output) else {
            return Vec::new();
        };
        let (name, place) = (&record.name, &record.place);
        let mut events = vec![
            place.logical_position(client_scale),
            place.logical_size(client_scale),
        ];
        if object.version() >= XDG_NAME_SINCE {
            events.push(XdgOutputEvent::Name(name.name.clone()));
            events.push(XdgOutputEvent::Description(name.description()));
        }
        if object.version() < XDG_DONE_ENDS {
            events.push(XdgOutputEvent::Done);
        }
        let events = events.into_iter();
        let mut told: Vec<Told> = events
            .map(|event| Told::XdgOutput(object.id().clone(), event))
            .collect();
        let mut bound = record.bound.iter();
        let of = bound.find(|bound| bound.handle.id() == of);
        if let Some(of) = of.filter(|of| of.handle.version() >= SCALE_AND_DONE_SINCE) {
            told.push(Told::Output(of.handle.id().clone(), OutputEvent::Done));
        }
        record.xdg.push(Object {
            handle: object.clone(),
            client_scale,
        });
        self.output_of.insert(object.id().clone(), output);
        told
    }

    /// A `wl_output` or a `zxdg_output_v1` went, by request or with its client.
    pub(crate) fn object_destroyed(&mut self, object: &ObjectId) {
        let output = self.output_of.remove(object);
        if let Some(record) = output.and_then(|output| self.by_output.get_mut(&output)) {
            record.bound.retain(|kept| kept.handle.id() != object);
            record.xdg.retain(|kept| kept.handle.id() != object);
        }
    }

    /// `output` is at `place` now. Its clients are told what changed, then that it is all: even when
    /// nothing did, since another protocol may have told a change that this ends.
    pub(crate) fn changed(&mut self, output: OutputId, place: OutputPlace) -> Vec<Told> {
        let Some(record) = self.by_output.get_mut(&output) else {
            return Vec::new();
        };
        let before = std::mem::replace(&mut record.place, place);
        let mode_changed = (before.size, before.refresh) != (place.size, place.refresh);
        let scale_changed = before.scale != place.scale;
        let moved = before.position != place.position;
        let mut told = Vec::new();
        for Object {
            handle,
            client_scale,
        } in &record.xdg
        {
            let mut tell = |event| told.push(Told::XdgOutput(handle.id().clone(), event));
            if mode_changed || scale_changed {
                tell(place.logical_size(*client_scale));
            }
            if moved {
                tell(place.logical_position(*client_scale));
            }
            if handle.version() < XDG_DONE_ENDS {
                tell(XdgOutputEvent::Done);
            }
        }
        for Object {
            handle,
            client_scale,
        } in &record.bound
        {
            let mut tell = |event| told.push(Told::Output(handle.id().clone(), event));
            if mode_changed {
                tell(place.mode());
            }
            if moved {
                tell(place.geometry(&record.name));
            }
            if handle.version() >= SCALE_AND_DONE_SINCE {
                if scale_changed {
                    tell(place.whole_scale(*client_scale));
                }
                tell(OutputEvent::Done);
            }
        }
        told
    }

    /// `surface` shows on `output`: told once, until it leaves.
    pub(crate) fn enter(&mut self, output: OutputId, surface: &ObjectId) -> Vec<Told> {
        let Some(record) = self.by_output.get_mut(&output) else {
            return Vec::new();
        };
        // Asked at each commit: nearly always it is there already.
        if record.is_gone || record.surfaces.contains(surface) {
            return Vec::new();
        }
        record.surfaces.insert(surface.clone());
        let objects = self.of_client(output, surface);
        objects
            .map(|object| Told::Enter {
                surface: surface.clone(),
                output: object.clone(),
            })
            .collect()
    }

    /// `surface` shows on `output` no more.
    pub(crate) fn leave(&mut self, output: OutputId, surface: &ObjectId) -> Vec<Told> {
        let record = self.by_output.get_mut(&output);
        if !record.is_some_and(|record| record.surfaces.remove(surface)) {
            return Vec::new();
        }
        let objects = self.of_client(output, surface);
        objects
            .map(|object| Told::Leave {
                surface: surface.clone(),
                output: object.clone(),
            })
            .collect()
    }

    pub(crate) fn surface_destroyed(&mut self, surface: &ObjectId) {
        for record in self.by_output.values_mut() {
            record.surfaces.remove(surface);
        }
    }

    /// How many outputs, objects of them and surfaces on them it keeps a record of.
    pub(crate) fn records(&self) -> (usize, usize, usize) {
        let surfaces = self.by_output.values().map(|record| record.surfaces.len());
        (self.by_output.len(), self.output_of.len(), surfaces.sum())
    }
}

#[cfg(test)]
mod tests;
