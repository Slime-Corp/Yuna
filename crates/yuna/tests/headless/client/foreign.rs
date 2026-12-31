//! The test client's `xdg-foreign-unstable-v2`: a window exported to other clients, and one of theirs
//! imported to be a parent.

use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::xdg::foreign::zv2::client::{
    zxdg_exported_v2, zxdg_exporter_v2, zxdg_imported_v2, zxdg_importer_v2,
};
use yuna_core::Compositor;

use super::{Client, ClientState};

/// What was exported and imported, by the order it was asked.
#[derive(Default)]
pub(super) struct Foreign {
    exported: Vec<(zxdg_exported_v2::ZxdgExportedV2, Option<String>)>,
    /// With whether each was told that its window is imported no more.
    imported: Vec<(zxdg_imported_v2::ZxdgImportedV2, bool)>,
}

impl Client {
    /// Binds the global of `I`.
    fn bind_foreign<I>(&self) -> I
    where
        I: Proxy + 'static,
        ClientState: Dispatch<I, ()>,
    {
        let mut globals = self.state.announced_globals.iter();
        let global = globals.find(|(_, interface)| interface == I::interface().name);
        let (name, _) = global.expect("xdg-foreign is offered");
        self.registry.bind(*name, 1, &self.queue.handle(), ())
    }

    /// Exports `window`: the number of its export, and its handle.
    pub fn export(&mut self, compositor: &mut Compositor, window: usize) -> (usize, String) {
        let exporter: zxdg_exporter_v2::ZxdgExporterV2 = self.bind_foreign();
        let index = self.state.foreign.exported.len();
        let surface = &self.state.windows[window].surface;
        let exported = exporter.export_toplevel(surface, &self.queue.handle(), index);
        exporter.destroy();
        self.state.foreign.exported.push((exported, None));
        self.roundtrip(compositor);
        let handle = self.state.foreign.exported[index].1.clone();
        (index, handle.expect("a handle"))
    }

    /// Withdraws the export `index`.
    pub fn unexport(&mut self, index: usize) {
        self.state.foreign.exported[index].0.destroy();
    }

    /// Imports the window of `handle`: the number of its import.
    pub fn import(&mut self, handle: &str) -> usize {
        let importer: zxdg_importer_v2::ZxdgImporterV2 = self.bind_foreign();
        let index = self.state.foreign.imported.len();
        let imported = importer.import_toplevel(handle.to_owned(), &self.queue.handle(), index);
        importer.destroy();
        self.state.foreign.imported.push((imported, false));
        index
    }

    /// Makes the window imported as `index` the parent of `window`.
    pub fn set_foreign_parent(&mut self, index: usize, window: usize) {
        let surface = &self.state.windows[window].surface;
        self.state.foreign.imported[index].0.set_parent_of(surface);
    }

    /// Whether the client was told that the import `index` ended.
    pub fn import_ended(&self, index: usize) -> bool {
        self.state.foreign.imported[index].1
    }
}

impl Dispatch<zxdg_exported_v2::ZxdgExportedV2, usize> for ClientState {
    fn event(
        state: &mut Self,
        _: &zxdg_exported_v2::ZxdgExportedV2,
        event: zxdg_exported_v2::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_exported_v2::Event::Handle { handle } = event {
            state.foreign.exported[*index].1 = Some(handle);
        }
    }
}

impl Dispatch<zxdg_imported_v2::ZxdgImportedV2, usize> for ClientState {
    fn event(
        state: &mut Self,
        _: &zxdg_imported_v2::ZxdgImportedV2,
        event: zxdg_imported_v2::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_imported_v2::Event::Destroyed = event {
            state.foreign.imported[*index].1 = true;
        }
    }
}

delegate_noop!(ClientState: ignore zxdg_exporter_v2::ZxdgExporterV2);
delegate_noop!(ClientState: ignore zxdg_importer_v2::ZxdgImporterV2);
