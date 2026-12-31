//! What clients are told of the outputs: `wl_output`, `xdg-output`, and the outputs that each surface
//! enters and leaves.
//!
//! The objects and what they hear are `protocol.rs`'s. The outputs themselves are in `output.rs`,
//! which says here what becomes of each.

mod protocol;

use yuna_types::OutputId;
use yuna_wayland::output::{OutputDispatch, XdgOutputManagerRequest};
use yuna_wayland::{Display, ObjectHandle, ObjectId};

use crate::state::State;
use protocol::Told;
pub(crate) use protocol::{OutputName, OutputObjects, OutputPlace};

impl OutputDispatch for State {
    fn output_bound(&mut self, output: u64, object: &ObjectHandle) {
        let client_scale = self.units_of_client(object);
        let told = self
            .output_objects
            .bound(OutputId(output), object, client_scale);
        self.tell_of_outputs(told);
    }

    fn output_object_destroyed(&mut self, object: &ObjectId) {
        self.output_objects.object_destroyed(object);
    }

    fn xdg_output_manager_request(&mut self, _: &ObjectHandle, request: XdgOutputManagerRequest) {
        let XdgOutputManagerRequest::GetXdgOutput { id, output } = request else {
            return;
        };
        let client_scale = self.units_of_client(id.handle());
        let told = self
            .output_objects
            .xdg_output_asked(id.handle(), &output, client_scale);
        self.tell_of_outputs(told);
    }

    fn xdg_output_destroyed(&mut self, object: &ObjectId) {
        self.output_objects.object_destroyed(object);
    }
}

yuna_wayland::delegate_outputs!(State);

impl State {
    /// How many units of the client of `object` a logical one is: 1 but for Xwayland, whose units are
    /// X11 pixels.
    fn units_of_client(&self, object: &ObjectHandle) -> f64 {
        self.client_of(object).map_or(1.0, |(_, scale)| scale)
    }

    fn tell_of_outputs(&self, told: Vec<Told>) {
        if told.is_empty() {
            return;
        }
        let display = Display::from_wayland(self.display_handle.clone());
        for told in told {
            match told {
                Told::Output(object, event) => display.send_output_event(&object, event),
                Told::XdgOutput(object, event) => display.send_xdg_output_event(&object, event),
                Told::Enter { surface, output } => display.send_surface_enter(&surface, &output),
                Told::Leave { surface, output } => display.send_surface_leave(&surface, &output),
            }
        }
    }

    /// Tells the clients of `output` where it is and what it is driven at now.
    pub(crate) fn tell_output_changed(&mut self, output: OutputId, place: OutputPlace) {
        let told = self.output_objects.changed(output, place);
        self.tell_of_outputs(told);
    }

    /// `surface` shows on `output`: its client is told so once.
    pub(crate) fn surface_enters(&mut self, output: OutputId, surface: &ObjectId) {
        let told = self.output_objects.enter(output, surface);
        self.tell_of_outputs(told);
    }

    /// `surface` shows on `output` no more.
    pub(crate) fn surface_leaves(&mut self, output: OutputId, surface: &ObjectId) {
        let told = self.output_objects.leave(output, surface);
        self.tell_of_outputs(told);
    }
}
