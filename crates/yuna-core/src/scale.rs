//! What each surface is told of its output's scale: `wp_fractional_scale_v1`'s preferred scale,
//! and `wl_surface.preferred_buffer_scale` and `preferred_buffer_transform` (`wl_surface`
//! version 6). A client that follows the fractional scale draws its buffer at its output's
//! physical size and sets its viewport's destination (`wp_viewporter`) to its logical size: one
//! buffer pixel then covers one physical pixel, and the window sits exactly on its pixels.
//!
//! A surface is told the scale of the output its window is shown on: when its fractional scale
//! object is created, at its commits (in practice its first: a new surface, a new subsurface),
//! when its window enters an output, and, for a popup, when it is created. A window that moves to
//! another output enters it before the configure that gives its size there (`frames.rs`), so
//! that the buffer that answers that configure is drawn at the new scale. A popup's surfaces
//! are told what their window is told. Only a change sends anything. A surface whose window is
//! on no output keeps the last value it was told. One never told anything learns what its
//! window's surface was last told, so that a subsurface or a popup added to a hidden window
//! matches its window; else, as a new window, the scale of its client's seat's active output,
//! where a new window opens, else the first output's, so that a window's first buffer is drawn
//! at the right scale. A cursor and a drag's icon are told that of the output the pointer is on, at their
//! commits.

mod fractional;

use std::cell::Cell;

use smithay::desktop::utils::with_surfaces_surface_tree;
use smithay::utils::Transform;
use smithay::wayland::compositor::{SurfaceData, get_role, send_surface_state, with_states};
use wayland_server::Resource;
use wayland_server::protocol::wl_surface::WlSurface;
use yuna_types::OutputId;
use yuna_wayland::fractional_scale::{FractionalScaleDispatch, ManagerRequest};
use yuna_wayland::seat::CURSOR_ROLE;
use yuna_wayland::{Display, ObjectHandle, ObjectId};

use crate::popups::popup_toplevel;
use crate::state::{State, tree_root};
use crate::xwayland::DRAG_ICON_ROLE;
pub(crate) use fractional::FractionalScale;
use fractional::FractionalScaleChange;

/// What a surface is told of its output.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Preferred {
    /// The output's scale, as `wp_fractional_scale_v1` carries it.
    scale: f64,
    transform: Transform,
}

/// The last `Preferred` a surface was told, kept in its state's data map.
#[derive(Debug, Default)]
struct LastTold(Cell<Option<Preferred>>);

impl State {
    /// Tells every surface of the tree under `root` the scale of `output`, the output the tree is
    /// shown on. It takes any tree's root, so that a popup's surfaces can be told the output of
    /// their toplevel.
    pub(crate) fn tell_preferred_scale(&self, root: &WlSurface, output: OutputId) {
        let Some(preferred) = self.preferred_on(output) else {
            return;
        };
        with_surfaces_surface_tree(root, |surface, states| {
            self.tell_surface(surface, states, preferred)
        });
    }

    /// Tells `surface`, in the tree under `root`, the scale of the output the tree is shown on:
    /// its window's, a popup's tree being shown with its window. Shown nowhere, the surface keeps
    /// what it was told, or, never told anything, learns `preferred_never_told`. Called at each
    /// commit: a surface never told its scale, a new subsurface most often, learns it then; for
    /// the others nothing changed, and nothing is sent.
    pub(crate) fn tell_surface_preferred_scale(&self, root: &WlSurface, surface: &WlSurface) {
        let window = popup_toplevel(root).unwrap_or_else(|| root.clone());
        let preferred = match self.output_showing(&window) {
            Some(output) => self.preferred_on(output),
            None if with_states(surface, last_told).is_some() => return,
            None => self.preferred_never_told(&window),
        };
        if let Some(preferred) = preferred {
            with_states(surface, |states| {
                self.tell_surface(surface, states, preferred)
            });
        }
    }

    /// The output the toplevel, layer surface or lock surface whose surface is `window` is shown on.
    fn output_showing(&self, window: &WlSurface) -> Option<OutputId> {
        self.toplevels
            .get(&window.id())
            .and_then(|toplevel| toplevel.shown_on)
            .or_else(|| {
                let window = ObjectId::from_raw(window.id());
                let of_the_lock = || self.session_lock.output_of(&window);
                self.layer_shell.output_of(&window).or_else(of_the_lock)
            })
            .or_else(|| self.output_of_pointer_surface(window))
    }

    /// The output that the pointer is on, for a cursor or a drag's icon.
    fn output_of_pointer_surface(&self, surface: &WlSurface) -> Option<OutputId> {
        matches!(get_role(surface), Some(CURSOR_ROLE | DRAG_ICON_ROLE))
            .then(|| self.output_at(self.pointer_place()?))?
            .map(|output| output.id)
    }

    fn preferred_on(&self, output: OutputId) -> Option<Preferred> {
        let output = &self.outputs[self.output_index(output)?];
        Some(Preferred {
            scale: output.mode.scale().get(),
            transform: output.output.current_transform(),
        })
    }

    /// What a surface of the window whose surface is `window`, shown nowhere and never told
    /// anything, learns: what `window` was last told; else, as a new window, the seat's
    /// active output, where its new windows open; else the first output.
    fn preferred_never_told(&self, window: &WlSurface) -> Option<Preferred> {
        with_states(window, last_told)
            .or_else(|| {
                self.layout
                    .active_output(self.seat_id())
                    .and_then(|output| self.preferred_on(output))
            })
            .or_else(|| {
                let first = self.outputs.first()?;
                self.preferred_on(first.id)
            })
    }

    /// Tells one surface `preferred`. Each event goes out only when its value changes.
    fn tell_surface(&self, surface: &WlSurface, states: &SurfaceData, preferred: Preferred) {
        let last = states.data_map.get_or_insert(LastTold::default);
        let last = last.0.replace(Some(preferred));
        if last.is_none_or(|last| last.scale != preferred.scale) {
            self.send_fractional_scale(surface, preferred.scale);
        }
        send_surface_state(
            surface,
            states,
            buffer_scale(preferred.scale),
            preferred.transform,
        );
    }

    /// Sends `scale` to the fractional scale object of `surface`, if it has one.
    fn send_fractional_scale(&self, surface: &WlSurface, scale: f64) {
        let surface = ObjectId::from_raw(surface.id());
        if let Some(object) = self.fractional_scale.object_of(&surface) {
            let display = Display::from_wayland(self.display_handle.clone());
            display.send_preferred_scale(object, (scale * 120.0).round() as u32);
        }
    }

    /// A client asks the preferred scale of `surface`: it learns it at once, even if it was told
    /// it before through `wl_surface` alone.
    fn tell_new_fractional_scale(&self, surface: &ObjectId) {
        let Some(surface) = self.wl_surface_of(surface) else {
            return;
        };
        if let Some(last) = with_states(&surface, last_told) {
            self.send_fractional_scale(&surface, last.scale);
        }
        self.tell_surface_preferred_scale(&tree_root(&surface), &surface);
    }

    /// The fractional scale that `surface` was last told, once its client asked for it; none when it
    /// never asked, or was never told one.
    pub(crate) fn fractional_scale_followed_by(&self, surface: &WlSurface) -> Option<f64> {
        let id = ObjectId::from_raw(surface.id());
        if !self.fractional_scale.is_followed_by(&id) {
            return None;
        }
        with_states(surface, last_told).map(|last| last.scale)
    }
}

/// What the surface whose state is `states` was last told; none if it was never told anything.
fn last_told(states: &SurfaceData) -> Option<Preferred> {
    states
        .data_map
        .get::<LastTold>()
        .and_then(|last| last.0.get())
}

/// The buffer scale `wl_surface` prefers for an output's scale: its integer ceiling.
fn buffer_scale(scale: f64) -> i32 {
    // An output's scale is checked to lie within 0.25–8 when it is created.
    (scale.ceil() as i32).max(1)
}

impl FractionalScaleDispatch for State {
    fn fractional_scale_request(&mut self, object: &ObjectHandle, request: ManagerRequest) {
        match self.fractional_scale.handle_request(object, request) {
            None => {}
            Some(FractionalScaleChange::PostError(error)) => {
                Display::from_wayland(self.display_handle.clone()).post_error(&error);
            }
            Some(FractionalScaleChange::Tell { surface }) => {
                self.tell_new_fractional_scale(&surface);
            }
        }
    }

    fn fractional_scale_destroyed(&mut self, object: &ObjectId) {
        self.fractional_scale.object_destroyed(object);
    }
}

yuna_wayland::delegate_fractional_scale!(State);

#[cfg(test)]
mod tests {
    use super::buffer_scale;

    #[test]
    fn the_buffer_scale_is_the_ceiling_of_the_outputs() {
        assert_eq!(buffer_scale(0.25), 1);
        assert_eq!(buffer_scale(1.0), 1);
        assert_eq!(buffer_scale(1.25), 2);
        assert_eq!(buffer_scale(1.5), 2);
        assert_eq!(buffer_scale(2.0), 2);
        assert_eq!(buffer_scale(8.0), 8);
    }
}
