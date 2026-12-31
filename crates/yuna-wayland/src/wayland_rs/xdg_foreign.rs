//! The adaptor of `xdg-foreign-unstable-v2`.

use wayland_protocols::xdg::foreign::zv2::server::{
    zxdg_exported_v2::{self, ZxdgExportedV2},
    zxdg_exporter_v2::{self, ZxdgExporterV2},
    zxdg_imported_v2::{self, ZxdgImportedV2},
    zxdg_importer_v2::{self, ZxdgImporterV2},
};
use wayland_server::backend::ClientId as BackendClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Adaptor, Display, Global, handle_of};
use crate::xdg_foreign::{
    ExportedInterface, ExporterRequest, ForeignDispatch, ImportedInterface, ImportedRequest,
    ImporterRequest, VERSION,
};
use crate::{NewObject, ObjectId};

impl Display {
    /// Tells the client of `exported` the handle of the window that it exports; ignored if the object is
    /// already gone.
    pub fn send_export_handle(&self, exported: &ObjectId, handle: String) {
        if let Some(exported) = self.resource::<ZxdgExportedV2>(exported) {
            exported.handle(handle);
        }
    }

    /// Tells the client of `imported` that the window it imported is so no more; ignored if the object is
    /// already gone.
    pub fn end_import(&self, imported: &ObjectId) {
        if let Some(imported) = self.resource::<ZxdgImportedV2>(imported) {
            imported.destroyed();
        }
    }
}

/// Creates the `zxdg_exporter_v2` and `zxdg_importer_v2` globals on `display`, shown to every client.
pub fn create_xdg_foreign_globals<D>(display: &DisplayHandle)
where
    D: GlobalDispatch<ZxdgExporterV2, Global> + GlobalDispatch<ZxdgImporterV2, Global> + 'static,
{
    display.create_global::<D, ZxdgExporterV2, _>(VERSION, Global::for_all());
    display.create_global::<D, ZxdgImporterV2, _>(VERSION, Global::for_all());
}

impl<D> GlobalDispatch<ZxdgExporterV2, Global, D> for Adaptor
where
    D: ForeignDispatch + Dispatch<ZxdgExporterV2, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZxdgExporterV2>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> GlobalDispatch<ZxdgImporterV2, Global, D> for Adaptor
where
    D: ForeignDispatch + Dispatch<ZxdgImporterV2, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZxdgImporterV2>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<ZxdgExporterV2, (), D> for Adaptor
where
    D: ForeignDispatch + Dispatch<ZxdgExportedV2, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ZxdgExporterV2,
        request: zxdg_exporter_v2::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            zxdg_exporter_v2::Request::Destroy => ExporterRequest::Destroy,
            zxdg_exporter_v2::Request::ExportToplevel { id, surface } => {
                let new = data_init.init(id, ());
                ExporterRequest::ExportToplevel {
                    id: NewObject::<ExportedInterface>::new(handle_of(client, &new)),
                    surface: ObjectId::from_raw(surface.id()),
                }
            }
            _ => return,
        };
        state.exporter_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<ZxdgImporterV2, (), D> for Adaptor
where
    D: ForeignDispatch + Dispatch<ZxdgImportedV2, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ZxdgImporterV2,
        request: zxdg_importer_v2::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            zxdg_importer_v2::Request::Destroy => ImporterRequest::Destroy,
            zxdg_importer_v2::Request::ImportToplevel { id, handle } => {
                let new = data_init.init(id, ());
                ImporterRequest::ImportToplevel {
                    id: NewObject::<ImportedInterface>::new(handle_of(client, &new)),
                    handle,
                }
            }
            _ => return,
        };
        state.importer_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<ZxdgExportedV2, (), D> for Adaptor
where
    D: ForeignDispatch + 'static,
{
    fn request(
        _state: &mut D,
        _client: &Client,
        _resource: &ZxdgExportedV2,
        _request: zxdg_exported_v2::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        // Its only request destroys it, which `destroyed` tells.
    }

    fn destroyed(state: &mut D, _client: BackendClientId, resource: &ZxdgExportedV2, _data: &()) {
        state.exported_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

impl<D> Dispatch<ZxdgImportedV2, (), D> for Adaptor
where
    D: ForeignDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ZxdgImportedV2,
        request: zxdg_imported_v2::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            zxdg_imported_v2::Request::Destroy => ImportedRequest::Destroy,
            zxdg_imported_v2::Request::SetParentOf { surface } => ImportedRequest::SetParentOf {
                surface: ObjectId::from_raw(surface.id()),
            },
            _ => return,
        };
        state.imported_request(&handle_of(client, resource), request);
    }

    fn destroyed(state: &mut D, _client: BackendClientId, resource: &ZxdgImportedV2, _data: &()) {
        state.imported_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

/// Wires xdg-foreign's four interfaces on `$state` through [`Adaptor`], so that `$state` only
/// implements [`ForeignDispatch`].
#[macro_export]
macro_rules! delegate_xdg_foreign {
    ($state:ty) => {
        $crate::__delegate!($state, global ZxdgExporterV2, $crate::Global);
        $crate::__delegate!($state, global ZxdgImporterV2, $crate::Global);
        $crate::__delegate!($state, object ZxdgExporterV2);
        $crate::__delegate!($state, object ZxdgImporterV2);
        $crate::__delegate!($state, object ZxdgExportedV2);
        $crate::__delegate!($state, object ZxdgImportedV2);
    };
}
