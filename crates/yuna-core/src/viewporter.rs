//! `wp_viewporter`: a surface shows a part of its buffer, at a size of its own.
//!
//! The requests and each surface's viewport are `protocol.rs`'s. Smithay reads a viewport as it takes
//! the surface's buffer: until its store leaves (M2.16), the core gives it the viewport that applied, at
//! each of the surface's commits (`waits.rs`).

mod protocol;

use yuna_surfaces::UpdateNumber;
use yuna_wayland::viewporter::{ViewportRequest, ViewporterDispatch, ViewporterRequest};
use yuna_wayland::{Display, ObjectHandle, ObjectId, ProtocolError};

use crate::state::State;
pub(crate) use protocol::Viewporter;
use protocol::ViewporterView;

impl ViewporterView for State {
    fn next_commit(&self, surface: &ObjectId) -> Option<UpdateNumber> {
        let surface = self.wl_surface_of(surface)?;
        Some(crate::waits::next_commit(&surface))
    }
}

impl ViewporterDispatch for State {
    fn viewporter_request(&mut self, object: &ObjectHandle, request: ViewporterRequest) {
        let error = self.viewporter.handle_request(object, request);
        self.post_viewport_error(error);
    }

    fn viewport_request(&mut self, object: &ObjectHandle, request: ViewportRequest) {
        // Lent out, so that it can read the rest of the state.
        let mut viewporter = std::mem::take(&mut self.viewporter);
        let error = viewporter.handle_viewport_request(self, object, request);
        self.viewporter = viewporter;
        self.post_viewport_error(error);
    }

    fn viewport_destroyed(&mut self, object: &ObjectId) {
        let mut viewporter = std::mem::take(&mut self.viewporter);
        viewporter.object_destroyed(self, object);
        self.viewporter = viewporter;
    }
}

yuna_wayland::delegate_viewporter!(State);

impl State {
    /// Ends the client of `error`, if there is one. True if there is.
    pub(crate) fn post_viewport_error(&self, error: Option<ProtocolError>) -> bool {
        if let Some(error) = &error {
            Display::from_wayland(self.display_handle.clone()).post_error(error);
        }
        error.is_some()
    }

    /// The client of `surface` asks for a commit (`waits.rs`). True if its viewport makes it an error.
    pub(crate) fn viewport_pre_commit(&self, surface: &ObjectId) -> bool {
        self.post_viewport_error(self.viewporter.pre_commit(surface))
    }
}
