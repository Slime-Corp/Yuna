//! `color-representation-v1`: a client says how the codes of a video's picture stand for its colours
//! ([the rules](../../../docs/rules/clients-dmabufs.md)).
//!
//! The requests and what each surface says are `protocol.rs`'s. The scene is told what applied
//! (`waits.rs`), at each of the surface's commits.

mod protocol;

use yuna_surfaces::UpdateNumber;
use yuna_wayland::colour_representation::{
    ColourRepresentationDispatch, ManagerRequest, RepresentationRequest,
};
use yuna_wayland::{Display, ObjectHandle, ObjectId};

use crate::state::State;
use protocol::RepresentationView;
pub(crate) use protocol::{ColourRepresentation, Contents};

impl RepresentationView for State {
    fn next_commit(&self, surface: &ObjectId) -> Option<UpdateNumber> {
        let surface = self.wl_surface_of(surface)?;
        Some(crate::waits::next_commit(&surface))
    }

    fn contents(&self, surface: &ObjectId) -> Option<Contents> {
        let surface = self.wl_surface_of(surface)?;
        crate::waits::contents(&surface)
    }
}

impl ColourRepresentationDispatch for State {
    fn representation_manager_bound(&mut self, object: &ObjectHandle) {
        let display = Display::from_wayland(self.display_handle.clone());
        for event in protocol::offer() {
            display.send_representation_manager_event(object.id(), event);
        }
    }

    fn representation_manager_request(&mut self, object: &ObjectHandle, request: ManagerRequest) {
        // Lent out, so that it can read the rest of the state.
        let mut module = std::mem::take(&mut self.colour_representation);
        let error = module.handle_manager_request(self, object, request);
        self.colour_representation = module;
        if let Some(error) = error {
            self.post(&error);
        }
    }

    fn representation_request(&mut self, object: &ObjectHandle, request: RepresentationRequest) {
        let mut module = std::mem::take(&mut self.colour_representation);
        let error = module.handle_request(self, object, request);
        self.colour_representation = module;
        if let Some(error) = error {
            self.post(&error);
        }
    }

    fn representation_destroyed(&mut self, object: &ObjectId) {
        let mut module = std::mem::take(&mut self.colour_representation);
        module.object_destroyed(self, object);
        self.colour_representation = module;
    }
}

yuna_wayland::delegate_colour_representation!(State);
