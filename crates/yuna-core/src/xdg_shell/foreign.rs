//! `xdg-foreign-unstable-v2`: a window whose parent is another program's. The program of the parent
//! exports it under a handle, which it gives the other by its own means; the other imports it, and names
//! it as its window's parent.
//!
//! - **A handle is 128 random bits**, which no program guesses: only one that was given it goes above the
//!   window of another.
//! - **What was so named lasts as long as the two objects**: once either goes, or the window exported, the
//!   child has no parent. The importer is told when it is not its doing.

use std::collections::{HashMap, HashSet};
use std::fmt;

use rustc_hash::FxHashMap;
use yuna_wayland::xdg_foreign::{ExporterRequest, ForeignError, ImportedRequest, ImporterRequest};
use yuna_wayland::{ObjectHandle, ObjectId};

use super::{XdgShell, XdgShellChange, XdgShellView, error};

/// The handle of a window exported. Its text is 32 hexadecimal digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Handle(pub(crate) u128);

impl Handle {
    /// The handle whose text is `text`, which a client chose: none for any other text, though a number
    /// in it reads the same.
    fn read(text: &str) -> Option<Handle> {
        let handle = Handle(u128::from_str_radix(text, 16).ok()?);
        (handle.to_string() == text).then_some(handle)
    }
}

impl fmt::Display for Handle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:032x}", self.0)
    }
}

/// A `zxdg_exported_v2` whose window lives.
#[derive(Debug)]
struct Exported {
    surface: ObjectId,
    handle: Handle,
    /// The `zxdg_imported_v2` made from it.
    imports: HashSet<ObjectId>,
}

/// A `zxdg_imported_v2` whose window lives.
#[derive(Debug)]
struct Imported {
    /// The `zxdg_exported_v2` it is made from.
    from: ObjectId,
    /// The windows that have their parent by it.
    children: HashSet<ObjectId>,
}

/// The windows exported and imported.
#[derive(Debug, Default)]
pub(super) struct Foreign {
    exported: HashMap<ObjectId, Exported>,
    /// The `zxdg_exported_v2` of each handle.
    by_handle: FxHashMap<Handle, ObjectId>,
    /// The `zxdg_exported_v2`s of each window that has some.
    of_window: HashMap<ObjectId, HashSet<ObjectId>>,
    imported: HashMap<ObjectId, Imported>,
}

impl XdgShell {
    pub(crate) fn handle_exporter_request(
        &mut self,
        view: &impl XdgShellView,
        object: &ObjectHandle,
        request: ExporterRequest,
    ) -> Vec<XdgShellChange> {
        let ExporterRequest::ExportToplevel { id, surface } = request else {
            return Vec::new();
        };
        if !self.is_toplevel(&surface) {
            return error(ForeignError::InvalidSurface.on(
                object.id().clone(),
                "the surface to export has no xdg_toplevel",
            ));
        }
        // Without a handle, the window is as if it were not exported.
        let Some(handle) = view.new_handle() else {
            return Vec::new();
        };
        let object = id.id().clone();
        let foreign = &mut self.foreign;
        foreign.by_handle.insert(handle, object.clone());
        let of_window = foreign.of_window.entry(surface.clone()).or_default();
        of_window.insert(object.clone());
        let exported = Exported {
            surface,
            handle,
            imports: HashSet::new(),
        };
        foreign.exported.insert(object.clone(), exported);
        vec![XdgShellChange::Exported { object, handle }]
    }

    pub(crate) fn handle_importer_request(
        &mut self,
        request: ImporterRequest,
    ) -> Vec<XdgShellChange> {
        let ImporterRequest::ImportToplevel { id, handle } = request else {
            return Vec::new();
        };
        let object = id.id().clone();
        let foreign = &mut self.foreign;
        let from = Handle::read(&handle).and_then(|handle| foreign.by_handle.get(&handle));
        let Some(from) = from.cloned() else {
            return vec![XdgShellChange::ImportEnded { object }];
        };
        if let Some(exported) = foreign.exported.get_mut(&from) {
            exported.imports.insert(object.clone());
        }
        let children = HashSet::new();
        foreign.imported.insert(object, Imported { from, children });
        Vec::new()
    }

    pub(crate) fn handle_imported_request(
        &mut self,
        object: &ObjectHandle,
        request: ImportedRequest,
    ) -> Vec<XdgShellChange> {
        let ImportedRequest::SetParentOf { surface } = request else {
            return Vec::new();
        };
        if !self.is_toplevel(&surface) {
            return error(ForeignError::InvalidSurface.on(
                object.id().clone(),
                "the surface to give a parent has no xdg_toplevel",
            ));
        }
        let imported = self.foreign.imported.get(object.id());
        let parent = imported.and_then(|it| self.foreign.exported.get(&it.from));
        let Some(parent) = parent.map(|exported| exported.surface.clone()) else {
            return Vec::new();
        };
        // The protocol has no error for it, and the client cannot know: the parent is another's. The window
        // has none then.
        if self.closes_a_circle(&parent, &surface).is_some() {
            return self.set_parent(&surface, None, None);
        }
        let changes = self.set_parent(&surface, Some(parent), Some(object.id().clone()));
        if let Some(imported) = self.foreign.imported.get_mut(object.id()) {
            imported.children.insert(surface);
        }
        changes
    }

    pub(crate) fn exported_destroyed(&mut self, object: &ObjectId) -> Vec<XdgShellChange> {
        let Some(exported) = self.foreign.exported.remove(object) else {
            return Vec::new();
        };
        self.foreign.by_handle.remove(&exported.handle);
        if let Some(of_window) = self.foreign.of_window.get_mut(&exported.surface) {
            of_window.remove(object);
            if of_window.is_empty() {
                self.foreign.of_window.remove(&exported.surface);
            }
        }
        let mut changes = Vec::new();
        for object in exported.imports {
            changes.extend(self.end_import(&object));
            changes.push(XdgShellChange::ImportEnded { object });
        }
        changes
    }

    pub(crate) fn imported_destroyed(&mut self, object: &ObjectId) -> Vec<XdgShellChange> {
        let from = self.foreign.imported.get(object).map(|it| &it.from);
        if let Some(exported) = from.and_then(|from| self.foreign.exported.get_mut(from)) {
            exported.imports.remove(object);
        }
        self.end_import(object)
    }

    /// Forgets the `zxdg_imported_v2` `object`: the windows it gave their parent have none any more.
    fn end_import(&mut self, object: &ObjectId) -> Vec<XdgShellChange> {
        let Some(imported) = self.foreign.imported.remove(object) else {
            return Vec::new();
        };
        let children = imported.children.into_iter();
        children
            .flat_map(|child| self.set_parent(&child, None, None))
            .collect()
    }

    /// The window `surface` has its parent by no `zxdg_imported_v2` any more.
    pub(super) fn forget_import_of(&mut self, surface: &ObjectId) {
        let toplevel = self.toplevels.get_mut(surface);
        let by = toplevel.and_then(|toplevel| toplevel.parent_by.take());
        if let Some(imported) = by.and_then(|by| self.foreign.imported.get_mut(&by)) {
            imported.children.remove(surface);
        }
    }

    /// The window `surface` is gone: it is exported no more.
    pub(super) fn end_exports_of(&mut self, surface: &ObjectId) -> Vec<XdgShellChange> {
        let objects = self.foreign.of_window.remove(surface);
        let objects = objects.into_iter().flatten();
        objects
            .flat_map(|object| self.exported_destroyed(&object))
            .collect()
    }

    /// Whether nothing is exported nor imported, for the tests.
    #[cfg(test)]
    pub(super) fn has_nothing_foreign(&self) -> bool {
        let Foreign {
            exported,
            by_handle,
            of_window,
            imported,
        } = &self.foreign;
        exported.is_empty() && by_handle.is_empty() && of_window.is_empty() && imported.is_empty()
    }
}
