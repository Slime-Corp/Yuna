//! Colours: what each output announces and each surface declares through `color-management-v1`
//! ([the rules](../../../../docs/rules/colours-declared.md)).
//!
//! An output announces one description: the monitor's PQ volume when it is HDR, gamma 2.2 and
//! sRGB otherwise, a new one when its HDR is turned on or off (`State::configure_output`), which
//! its `wp_color_management_output_v1` objects are told. A surface's preferred description is
//! its window's workspace's output's, whether the window is scrolled into view or not; before
//! its window maps, its seat's focused output's. Each surface's own description is in the
//! module's record of it, current once Smithay applies its state (`waits.rs`), for tests and
//! agents to read (`Compositor::window_colours`). A description changes nothing Yuna draws: no
//! pixel is converted until the colour pipeline of Stage 5.
//!
//! `yuna_colour::description` holds the descriptions, with no Wayland object; `protocol.rs` the
//! clients' objects and what each surface declared.

mod protocol;

use std::sync::Arc;

use smithay::wayland::compositor::{TraversalAction, get_role, with_surface_tree_downward};
use smithay::wayland::shell::xdg::XDG_POPUP_ROLE;
use wayland_server::Resource;
use yuna_colour::description::Description;
use yuna_surfaces::UpdateNumber;
use yuna_types::{OutputId, WindowId};
use yuna_wayland::colour::{
    ColourDispatch, CreatorRequest, DescriptionRequest, FeedbackRequest, ManagerRequest,
    ObjectKind, OutputRequest, SurfaceRequest,
};
use yuna_wayland::{Display, ObjectHandle, ObjectId};

use crate::input::window_of_surface;
use crate::popups::for_each_window_surface;
use crate::state::State;
pub(crate) use protocol::Colour;
pub use protocol::Record;
use protocol::{ColourChange, ColourView, Preferred};

impl ColourView for State {
    fn output_of(&self, output: &ObjectId) -> Option<OutputId> {
        self.output_of_object(output)
    }

    fn output_record(&self, output: OutputId) -> Option<Arc<Record>> {
        let index = self.output_index(output)?;
        Some(self.outputs[index].colour.clone())
    }

    /// Its window's workspace's output, else its seat's focused one.
    fn preferred_output(&self, surface: &ObjectId) -> Preferred {
        let Some(surface) = self.wl_surface_of(surface) else {
            return Preferred::NoSurface;
        };
        let window = window_of_surface(&surface)
            .and_then(|root| self.toplevels.get(&root.id()))
            .and_then(|toplevel| toplevel.window);
        // Its place alone: the layout reads no window's state, which each arrangement asking it
        // for every feedback would make the square of a busy workspace's windows.
        window
            .and_then(|window| self.layout.window_place(window))
            .and_then(|place| place.output)
            .or_else(|| self.layout.active_output(self.seat_id()))
            .and_then(|output| self.output_record(output))
            .map_or(Preferred::NoOutput, Preferred::Output)
    }

    fn next_commit(&self, surface: &ObjectId) -> Option<UpdateNumber> {
        let surface = self.wl_surface_of(surface)?;
        Some(crate::waits::next_commit(&surface))
    }
}

impl ColourDispatch for State {
    fn colour_manager_bound(&mut self, object: &ObjectHandle) {
        let display = Display::from_wayland(self.display_handle.clone());
        for event in protocol::offer(object.version()) {
            display.send_colour_manager_event(object.id(), event);
        }
    }

    fn colour_manager_request(&mut self, object: &ObjectHandle, request: ManagerRequest) {
        self.with_colour(|colour, view| colour.handle_manager_request(view, object, request));
    }

    fn colour_output_request(&mut self, object: &ObjectHandle, request: OutputRequest) {
        self.with_colour(|colour, view| colour.handle_output_request(view, object, request));
    }

    fn colour_surface_request(&mut self, object: &ObjectHandle, request: SurfaceRequest) {
        self.with_colour(|colour, view| colour.handle_surface_request(view, object, request));
    }

    fn colour_feedback_request(&mut self, object: &ObjectHandle, request: FeedbackRequest) {
        self.with_colour(|colour, view| colour.handle_feedback_request(view, object, request));
    }

    fn description_creator_request(&mut self, object: &ObjectHandle, request: CreatorRequest) {
        self.with_colour(|colour, _| colour.handle_creator_request(object, request));
    }

    fn description_request(&mut self, object: &ObjectHandle, request: DescriptionRequest) {
        self.with_colour(|colour, _| colour.handle_description_request(object, request));
    }

    fn colour_object_destroyed(&mut self, kind: ObjectKind, object: &ObjectId) {
        self.with_colour(|colour, view| {
            colour.object_destroyed(view, kind, object);
            None
        });
    }
}

yuna_wayland::delegate_colour!(State);

/// Where a surface lies in its window, for those who read its colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceRole {
    /// The window's own surface.
    Window,
    /// A subsurface, of the window or of one of its popups.
    Subsurface,
    /// A popup's surface.
    Popup,
}

impl SurfaceRole {
    /// Its name, as MCP gives it.
    pub fn name(self) -> &'static str {
        match self {
            SurfaceRole::Window => "window",
            SurfaceRole::Subsurface => "subsurface",
            SurfaceRole::Popup => "popup",
        }
    }
}

/// A surface of a window that declared its colours, and what it declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceColourDescription {
    /// Where the surface lies in its window.
    pub role: SurfaceRole,
    /// What it declared.
    pub description: Description,
}

impl State {
    /// Has the module answer a client, and applies what it changes at once.
    fn with_colour(&mut self, ask: impl FnOnce(&mut Colour, &State) -> Option<ColourChange>) {
        // Lent out, so that it can read the rest of the state.
        let mut colour = std::mem::take(&mut self.colour);
        let change = ask(&mut colour, self);
        self.colour = colour;
        match change {
            None => {}
            Some(ColourChange::PostError(error)) => self.post(&error),
            Some(ColourChange::Tell { description, event }) => {
                Display::from_wayland(self.display_handle.clone())
                    .send_description_event(&description, event);
            }
        }
    }

    /// Answers the information asked during the last dispatch.
    pub(crate) fn send_pending_information(&mut self) {
        for (object, record) in self.colour.take_pending_information() {
            let events = protocol::information(&record.description);
            Display::from_wayland(self.display_handle.clone())
                .send_description_information(&object, &events);
        }
    }

    /// Tells every client that asks after `output`'s colours that they changed; the `wl_output.done`
    /// that must follow is the caller's.
    pub(crate) fn tell_output_colours_changed(&self, output: OutputId) {
        let display = Display::from_wayland(self.display_handle.clone());
        for object in self.colour.objects_of(output) {
            display.send_colour_output_changed(object);
        }
    }

    /// Tells each feedback object whose surface's preferred description changed. Called after
    /// each arrangement, which moves windows.
    pub(crate) fn update_preferred_descriptions(&mut self) {
        let mut colour = std::mem::take(&mut self.colour);
        let changed = colour.preferences_changed(self);
        self.colour = colour;
        for (object, identity) in changed {
            Display::from_wayland(self.display_handle.clone())
                .send_preferred_colours_changed(&object, identity);
        }
    }

    /// The colours the surfaces of `window` declared, as their last apply made them current: at a
    /// surface's own commit, or a synchronised subsurface's parent's. Its own surface's, its
    /// subsurfaces' and its popups', in that order; those that declared none are left out.
    pub(crate) fn window_colours(&self, window: WindowId) -> Vec<SurfaceColourDescription> {
        let Some(root) = self
            .windows
            .get(&window)
            .and_then(|id| self.toplevels.get(id))
            .map(|toplevel| toplevel.wl_surface().clone())
        else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for_each_window_surface(&root, |tree| {
            let tree_role = if get_role(tree) == Some(XDG_POPUP_ROLE) {
                SurfaceRole::Popup
            } else {
                SurfaceRole::Window
            };
            with_surface_tree_downward(
                tree,
                (),
                |_, _, _| TraversalAction::DoChildren(()),
                |surface, _, _| {
                    // The tree's root is the window's or the popup's surface; the rest are
                    // subsurfaces.
                    let role = if surface == tree {
                        tree_role
                    } else {
                        SurfaceRole::Subsurface
                    };
                    let id = ObjectId::from_raw(surface.id());
                    if let Some(declared) = self.colour.declared(&id) {
                        found.push(SurfaceColourDescription {
                            role,
                            description: declared.clone(),
                        });
                    }
                },
                |_, _, _| true,
            );
        });
        found
    }
}
