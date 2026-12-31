//! What two protocols add to a window: `xdg-decoration-unstable-v1`, where Yuna answers that the server
//! decorates, whatever is asked, and draws no title bar
//! ([ADR-0024](../../../../docs/adr/0024-no-title-bars.md)); and `xdg-dialog-v1`, whose hint is kept.

use yuna_wayland::xdg_decoration::{
    self, AFTER_A_BUFFER_SINCE, DecorationError, DecorationRequest,
};
use yuna_wayland::xdg_dialog::{self, DialogRequest};
use yuna_wayland::{ObjectHandle, ObjectId, ProtocolError};

use super::{Decoration, Dialog, Toplevel, XdgShell, XdgShellChange, XdgShellView, error};

/// The error of a client that destroys a window before its `decoration`.
pub(super) fn orphaned(decoration: &Decoration) -> ProtocolError {
    DecorationError::Orphaned.on(
        decoration.object.clone(),
        "the xdg_toplevel is destroyed before its decoration",
    )
}

impl XdgShell {
    pub(crate) fn handle_decoration_manager_request(
        &mut self,
        view: &impl XdgShellView,
        object: &ObjectHandle,
        request: xdg_decoration::ManagerRequest,
    ) -> Vec<XdgShellChange> {
        let xdg_decoration::ManagerRequest::GetToplevelDecoration { id, toplevel } = request else {
            return Vec::new();
        };
        let Some(surface) = self.of_object.get(&toplevel).cloned() else {
            return Vec::new();
        };
        let Some(toplevel) = self.toplevels.get_mut(&surface) else {
            return Vec::new();
        };
        if toplevel.decoration.is_some() {
            // On the manager, where WLCS expects it: the protocol lists this error with the decoration's own,
            // but the one refused never came to be.
            return error(DecorationError::AlreadyConstructed.on(
                object.id().clone(),
                "the xdg_toplevel has a decoration already",
            ));
        }
        if object.version() < AFTER_A_BUFFER_SINCE && view.has_buffer(&surface) {
            return error(
                DecorationError::UnconfiguredBuffer
                    .on(id.id().clone(), "the xdg_toplevel has a buffer already"),
            );
        }
        toplevel.decoration = Some(Decoration {
            object: id.id().clone(),
            is_owed: true,
        });
        self.of_object.insert(id.id().clone(), surface.clone());
        self.answer_decoration(view, &surface)
    }

    pub(crate) fn handle_decoration_request(
        &mut self,
        view: &impl XdgShellView,
        object: &ObjectHandle,
        request: DecorationRequest,
    ) -> Vec<XdgShellChange> {
        match request {
            DecorationRequest::Destroy => return Vec::new(),
            DecorationRequest::SetMode { mode } if !matches!(mode, 1 | 2) => {
                return error(
                    DecorationError::InvalidMode
                        .on(object.id().clone(), "the mode is none of the protocol's"),
                );
            }
            DecorationRequest::SetMode { .. } | DecorationRequest::UnsetMode => {}
        }
        let Some(surface) = self.of_object.get(object.id()).cloned() else {
            return Vec::new();
        };
        if let Some(Toplevel {
            decoration: Some(decoration),
            ..
        }) = self.toplevels.get_mut(&surface)
        {
            decoration.is_owed = true;
        }
        self.answer_decoration(view, &surface)
    }

    /// Answers a request on the decoration of the window `surface` by a configure, as the protocol asks:
    /// its first, when that is still to come.
    fn answer_decoration(
        &mut self,
        view: &impl XdgShellView,
        surface: &ObjectId,
    ) -> Vec<XdgShellChange> {
        let configure = self.configure_again(view, surface);
        let change = configure.map(XdgShellChange::ConfigureToplevel);
        change.into_iter().collect()
    }

    pub(crate) fn decoration_destroyed(&mut self, object: &ObjectId) {
        let surface = self.of_object.remove(object);
        let toplevel = surface.and_then(|surface| self.toplevels.get_mut(&surface));
        if let Some(toplevel) = toplevel {
            toplevel.decoration.take_if(|it| it.object == *object);
        }
    }

    pub(crate) fn handle_dialog_manager_request(
        &mut self,
        object: &ObjectHandle,
        request: xdg_dialog::ManagerRequest,
    ) -> Vec<XdgShellChange> {
        let xdg_dialog::ManagerRequest::GetXdgDialog { id, toplevel } = request else {
            return Vec::new();
        };
        let Some(surface) = self.of_object.get(&toplevel).cloned() else {
            return Vec::new();
        };
        let Some(toplevel) = self.toplevels.get_mut(&surface) else {
            return Vec::new();
        };
        if toplevel.dialog.is_some() {
            return error(xdg_dialog::ManagerError::AlreadyUsed.on(
                object.id().clone(),
                "the xdg_toplevel has a dialog object already",
            ));
        }
        toplevel.dialog = Some(Dialog {
            object: id.id().clone(),
            is_modal: false,
        });
        self.of_object.insert(id.id().clone(), surface);
        Vec::new()
    }

    pub(crate) fn handle_dialog_request(&mut self, object: &ObjectHandle, request: DialogRequest) {
        let DialogRequest::SetModal(is_modal) = request else {
            return;
        };
        let surface = self.of_object.get(object.id());
        let toplevel = surface.and_then(|surface| self.toplevels.get_mut(surface));
        if let Some(dialog) = toplevel.and_then(|toplevel| toplevel.dialog.as_mut()) {
            dialog.is_modal = is_modal;
        }
    }

    pub(crate) fn dialog_destroyed(&mut self, object: &ObjectId) {
        let surface = self.of_object.remove(object);
        let toplevel = surface.and_then(|surface| self.toplevels.get_mut(&surface));
        if let Some(toplevel) = toplevel {
            toplevel.dialog.take_if(|it| it.object == *object);
        }
    }

    /// Whether the client of the window `surface` said that it is a modal dialog, and has not taken it back.
    pub(crate) fn is_modal(&self, surface: &ObjectId) -> bool {
        let dialog = self
            .toplevels
            .get(surface)
            .and_then(|it| it.dialog.as_ref());
        dialog.is_some_and(|dialog| dialog.is_modal)
    }
}
