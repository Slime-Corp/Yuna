//! Popups (`xdg_popup`): menus and tooltips, placed by their positioner within the output their
//! window is shown on, drawn just above their window, called back with it, and dismissed with it.
//!
//! [`Popups`] keeps those that are open (`popups/tree.rs`), each with its place from its window's
//! geometry. Popups are not windows of the layout: they get no `WindowId` and never change it.
//!
//! A popup is placed when it is created and when it asks to be placed again (`reposition`): the
//! positioner's rules, then its constraint adjustments against the output its window is shown
//! on (`popups/place.rs`). Its initial commit gets its configure; its first buffer shows it. Its commits arm its
//! window's output, and its frame callbacks and presentation feedback go with its window's
//! (`frames.rs`), at the hidden windows' rate when the window is hidden, never while it is
//! minimised.
//!
//! A popup that asks an explicit grab gets it as the seat's rules say
//! ([the rules](../../../docs/rules/seat.md#popups)): Yuna tells them the popup, its parent and its
//! window, and when one goes, and dismisses those that they dismiss. A grab that they refuse is
//! answered by dismissing the popup, as xdg-shell allows, but on a popup that has none of its own,
//! which is its client's error. While a layer surface holds the keyboard, none is given: the grab
//! would take it. A popup dismissed already takes none.
//!
//! A popup is dismissed (`popup_done`) when its window unmaps or goes, when it commits without a
//! buffer, and at once when it is created for a window that is not mapped or has
//! [`MAX_POPUPS_PER_WINDOW`] popups, a parent popup already dismissed, [`MAX_POPUP_DEPTH`] popups
//! under it, or a positioner with nonsense values. Those on it go with it. A second `xdg_popup` on a
//! surface whose first lives ends its client, as a second toplevel does (`shell.rs`).

mod place;
mod tree;

use std::sync::{Mutex, PoisonError};

use smithay::utils::{Rectangle, Serial};
use smithay::wayland::compositor::{get_role, with_states};
use smithay::wayland::shell::xdg::{
    PopupSurface, PositionerState, SurfaceCachedState, XDG_POPUP_ROLE,
};
use wayland_protocols::xdg::shell::server::xdg_popup::XdgPopup;
use wayland_protocols::xdg::shell::server::xdg_positioner::{
    Anchor, ConstraintAdjustment, Gravity,
};
use wayland_protocols::xdg::shell::server::xdg_wm_base;
use wayland_server::protocol::wl_surface::WlSurface;
use wayland_server::{Resource, Weak};
use yuna_seat::PopupRefusal;
use yuna_types::{OutputId, SurfaceId, WindowId};
use yuna_wayland::ObjectId;

pub(crate) use self::tree::{Popup, Popups};

use self::place::{Adjustments, Along, Place, Positioner, Side, Span};
use crate::seats::SeatData;
use crate::shell::{Toplevel, has_buffer, refuse_second_role};
use crate::state::State;

/// The deepest chain of popups accepted: menus nest a few levels. A deeper chain is a client's
/// nonsense.
pub const MAX_POPUP_DEPTH: usize = 32;

/// The most popups one window may have, all depths together. Yuna's walks over a window's popups are
/// linear and run at each of its commits and refresh boundaries; a client that opened popups without
/// end would slow every one. Menus and their submenus stay far below.
pub const MAX_POPUPS_PER_WINDOW: usize = 64;

/// The `xdg_popup` that holds the popup role of a surface, kept in the surface's data so that a
/// second one is found at once, without a walk over every popup. Weak: the role object holds its
/// surface, so a strong reference in the surface's data would make a cycle that is never freed.
struct PopupRoleHolder(Mutex<Weak<XdgPopup>>);

impl State {
    /// A new popup: placed, tracked and told its window's scale, or dismissed when its window
    /// has too many popups or it cannot be placed.
    pub(crate) fn popup_created(&mut self, popup: PopupSurface, positioner: PositionerState) {
        if !take_popup_role(&popup) {
            refuse_second_role(popup.xdg_popup());
            return;
        }
        // A layer surface's popup has none yet (M2.13).
        let Some(parent) = popup.get_parent_surface() else {
            tracing::debug!("a popup without a parent is dismissed");
            popup.send_popup_done();
            return;
        };
        let on_popup = get_role(&parent) == Some(XDG_POPUP_ROLE);
        let root = if on_popup {
            self.root_of_popup(&parent)
        } else {
            Some(parent.clone())
        };
        let Some(root) = root else {
            tracing::debug!("a popup whose parent is dismissed is dismissed");
            popup.send_popup_done();
            return;
        };
        // A popup needs its window's place, and never shows without the menu it opens from: a
        // parent whose first image is not drawn yet shows now.
        if !has_buffer(&parent) {
            self.apply_waiting(&parent);
        }
        let Some(place) = self.place_popup(&root, &id_of(&parent), &positioner) else {
            tracing::debug!(
                "a popup without a mapped window, or with nonsense values, is dismissed"
            );
            popup.send_popup_done();
            return;
        };
        let surface = id_of(popup.wl_surface());
        let opened = self
            .popups
            .open(surface, popup.clone(), &id_of(&parent), on_popup);
        if let Err(refused) = opened {
            tracing::debug!(?refused, "a popup is dismissed");
            popup.send_popup_done();
            return;
        }
        set_pending(&popup, place, positioner);
        // So that its first buffer is drawn at its window's scale (`scale.rs`).
        self.tell_surface_preferred_scale(popup.wl_surface(), popup.wl_surface());
        // Its surface may wait for a frame callback asked before it was this popup's.
        if self
            .toplevels
            .get(&root.id())
            .is_some_and(Toplevel::is_unseen)
        {
            self.hidden_window_may_wait(&root);
        }
    }

    /// A commit in the popup whose surface is `popup_surface`, `surfaces` those it applied. Its
    /// initial commit gets its configure; every commit arms what its window's commits arm.
    pub(crate) fn popup_committed(&mut self, popup_surface: &WlSurface, surfaces: &[WlSurface]) {
        let surface = id_of(popup_surface);
        // A dismissed popup is no longer open: its client was told to destroy it.
        let Some(popup) = self.popups.get(&surface).map(|popup| popup.shown.clone()) else {
            return;
        };
        // Smithay resets the role of a popup that commits without a buffer, its parent included,
        // before this handler runs: it cannot be shown again, any later commit of it is its client's
        // protocol error.
        if popup.get_parent_surface().is_none() {
            self.dismiss_popup(&surface);
            return;
        }
        let in_parent = popup
            .with_committed_state(|state| state.map_or((0, 0), |state| state.geometry.loc.into()));
        let geometry = with_states(popup_surface, |states| {
            let mut state = states.cached_state.get::<SurfaceCachedState>();
            let geometry = state.current().geometry;
            geometry.map_or((0, 0), |geometry| geometry.loc.into())
        });
        self.popups.moved(&surface, in_parent, geometry);
        if !popup.is_initial_configure_sent() {
            match popup.send_configure() {
                Ok(_) => self.counters.configures += 1,
                Err(error) => tracing::debug!(%error, "a popup's configure was refused"),
            }
        }
        if let Some(root) = self.root_of_popup(popup_surface) {
            self.schedule_for_commit(&root, surfaces);
        }
    }

    /// A popup asks to be placed again with a new positioner: it is, and told so with `token`.
    pub(crate) fn popup_reposition_requested(
        &mut self,
        popup: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        let surface = id_of(popup.wl_surface());
        let Some(root) = self.root_of_popup(popup.wl_surface()) else {
            return;
        };
        let Some(parent) = self.popups.get(&surface).map(|it| it.parent().clone()) else {
            return;
        };
        match self.place_popup(&root, &parent, &positioner) {
            Some(place) => {
                set_pending(&popup, place, positioner);
                popup.send_repositioned(token);
                self.counters.configures += 1;
            }
            None => self.dismiss_popup(&surface),
        }
    }

    /// Dismisses the popup whose surface is `surface`, if it is open, with those on it.
    fn dismiss_popup(&mut self, surface: &ObjectId) {
        if let Some(root) = self.popups.root_of(surface).cloned() {
            let closed = self.popups.close(surface);
            self.popups_closed(&root, &closed, &closed);
        }
    }

    /// The client destroyed the `xdg_popup` of `popup`. Its error, while a popup on it is open.
    pub(crate) fn popup_destroyed(&mut self, popup: &PopupSurface) {
        let surface = id_of(popup.wl_surface());
        if let Some(on_it) = self.popups.on(&surface) {
            // On a surface that lives: the `xdg_wm_base` that xdg-shell names is Smithay's alone.
            on_it.shown.wl_surface().post_error(
                xdg_wm_base::Error::NotTheTopmostPopup,
                "xdg_popup was destroyed while it was not the topmost popup",
            );
        }
        self.popup_gone(&surface);
    }

    /// The `xdg_popup` whose surface is `surface` is gone, or that surface: it closes, untold, and
    /// those on it are dismissed.
    pub(crate) fn popup_gone(&mut self, surface: &ObjectId) {
        if let Some(root) = self.popups.root_of(surface).cloned() {
            let closed = self.popups.close(surface);
            let on_it = closed.split_last().map_or(&[][..], |(_, on_it)| on_it);
            self.popups_closed(&root, &closed, on_it);
        }
    }

    /// Dismisses every popup of the toplevel whose surface is `root`, which unmaps or goes,
    /// and ends the grabs they held.
    pub(crate) fn dismiss_popups_of(&mut self, root: &WlSurface) {
        let root = id_of(root);
        let closed = self.popups.close_all(&root);
        self.popups_closed(&root, &closed, &closed);
    }

    /// The popups `closed` of `root`, the topmost first, are open no more: those of `dismissed` are
    /// told so, none shows on an output nor has a grab, and their window's output draws again without
    /// them.
    fn popups_closed(
        &mut self,
        root: &ObjectId,
        closed: &[Popup<PopupSurface>],
        dismissed: &[Popup<PopupSurface>],
    ) {
        for popup in dismissed {
            popup.shown.send_popup_done();
        }
        let toplevel = root.raw().and_then(|root| self.toplevels.get(root));
        if let Some(output) = toplevel.and_then(|toplevel| toplevel.shown_on) {
            for popup in closed {
                self.tree_leaves(output, popup.shown.wl_surface());
            }
            // A popup gone is something new to draw.
            self.schedule_refresh_for_content(output, crate::rest::DrawCause::Popups);
        }
        // The lowest first: its grab ends those of the popups on it, and the keyboard goes back once.
        for popup in closed.iter().rev() {
            self.popup_leaves_seat(popup.shown.wl_surface());
        }
    }

    /// An explicit grab asked by a popup: granted, or refused by dismissing the popup. See the
    /// module's documentation.
    pub(crate) fn popup_grab_requested(&mut self, popup: PopupSurface, serial: Serial) {
        let surface = id_of(popup.wl_surface());
        // A popup that is not open was told `popup_done` when it was left: at its creation, or with
        // its parent or its window. It takes no grab.
        let Some(root) = self.root_of_popup(popup.wl_surface()) else {
            tracing::debug!("a grab asked by a popup dismissed already is refused");
            return;
        };
        if self.layer_shell_keyboard_focus().is_some() {
            tracing::debug!("a popup grab is refused: a layer surface holds the keyboard");
            self.dismiss_popup(&surface);
            return;
        }
        let parent = popup.get_parent_surface();
        let asked = parent.and_then(|parent| {
            let surfaces = (popup.wl_surface(), &parent, &root);
            self.ask_popup_grab(surfaces, serial.into())
        });
        match asked {
            Some(Ok(())) => {}
            Some(Err(PopupRefusal::ParentWithoutGrab)) => popup.wl_surface().post_error(
                xdg_wm_base::Error::NotTheTopmostPopup,
                "xdg_popup was not created on the topmost popup",
            ),
            Some(Err(refusal)) => {
                tracing::debug!(?refusal, "a popup grab is refused");
                // It may have closed it already, with the popups that it dismissed.
                self.dismiss_popup(&surface);
            }
            None => self.dismiss_popup(&surface),
        }
    }

    /// Dismisses `popups`, which the seat's rules say to, the topmost last; its pointer then looks at
    /// what they covered.
    pub(crate) fn dismiss_seats_popups(&mut self, popups: &[SurfaceId]) {
        let named = popups
            .iter()
            .rev()
            .filter_map(|popup| self.surface_named(*popup));
        for surface in named.collect::<Vec<_>>() {
            self.dismiss_popup(&id_of(&surface));
        }
        self.look_again();
    }

    /// Where a popup of the toplevel whose surface is `root` goes, in the window geometry of its
    /// parent, whose surface is `parent`: by its positioner, kept within the output its window is
    /// shown on as its constraint adjustments allow. None when it cannot be placed: nonsense values, no
    /// mapped window, or a parent popup that is closed.
    fn place_popup(
        &self,
        root: &WlSurface,
        parent: &ObjectId,
        positioner: &PositionerState,
    ) -> Option<Place> {
        let positioner = positioner_of(positioner);
        if !positioner.is_sane() {
            return None;
        }
        let toplevel = self.toplevels.get(&root.id())?;
        let window = toplevel.window?;
        // Where the parent's window geometry is, from the toplevel's.
        let (x, y) = if *parent == id_of(root) {
            (0, 0)
        } else {
            self.popups.get(parent)?.at
        };
        // A window shown on no output has nothing to keep its popups within.
        let mut area = self.window_output_area(window, toplevel.shown_on);
        if let Some(area) = &mut area {
            area.x.at = area.x.at.saturating_sub(x);
            area.y.at = area.y.at.saturating_sub(y);
        }
        Some(positioner.place(area))
    }

    /// The output `window` is shown on, from the window geometry's top-left corner, in whole
    /// logical units, from the last arrangement.
    fn window_output_area(&self, window: WindowId, shown_on: Option<OutputId>) -> Option<Place> {
        let output = &self.outputs[self.output_index(shown_on?)?];
        let placed = output
            .placed
            .iter()
            .find(|placed| placed.window == window)?;
        // `as` saturates: an output far away still gives an area, only a wrong one.
        let span = |at: f64, length: f64| Span::new(at.round() as i32, length.round() as i32);
        Some(Place {
            x: span(output.rect.x - placed.rect.x, output.rect.w),
            y: span(output.rect.y - placed.rect.y, output.rect.h),
        })
    }

    /// The surface of the window whose popup has the surface `popup`; none if it is no open popup.
    pub(crate) fn root_of_popup(&self, popup: &WlSurface) -> Option<WlSurface> {
        self.wl_surface_of(self.popups.root_of(&id_of(popup))?)
    }

    /// The surface of the window that the tree of `root` is part of: itself, but for a popup.
    pub(crate) fn window_of_tree(&self, root: &WlSurface) -> WlSurface {
        self.root_of_popup(root).unwrap_or_else(|| root.clone())
    }

    /// Runs `visit` on each surface whose tree makes a window: its toplevel's surface, then each of
    /// its popups', topmost first.
    pub(crate) fn for_each_window_surface(
        &self,
        root: &WlSurface,
        mut visit: impl FnMut(&WlSurface),
    ) {
        visit(root);
        for popup in self.popups.of(&id_of(root)).iter().rev() {
            visit(popup.shown.wl_surface());
        }
    }

    /// Checks Yuna's popups and the keyboard they take, for tests. The popups' own indexes agree
    /// (`popups/tree.rs`); each is on a mapped window, its surface and its `xdg_popup` alive. Each popup
    /// that has a grab is open. The keyboard is on a live surface or on none, or, while an arrangement
    /// is pending, on a surface gone since the last one: that arrangement moves it. Says which rule is
    /// broken.
    pub(crate) fn check_popups_and_keyboard(&self) -> Result<(), String> {
        self.popups.check()?;
        for root in self.popups.roots() {
            let window = root.raw().and_then(|root| self.toplevels.get(root));
            if window.is_none_or(|toplevel| toplevel.window.is_none()) {
                return Err(format!("popups are open on {root:?}, no mapped window"));
            }
            for popup in self.popups.of(root) {
                let popup = &popup.shown;
                if !popup.wl_surface().is_alive() || !popup.xdg_popup().is_alive() {
                    let id = popup.wl_surface().id();
                    return Err(format!("the popup {id} is open, but destroyed"));
                }
            }
        }
        if let Some(seat) = &self.serving.seat {
            self.check_grabs_and_keyboard(seat)?;
        }
        Ok(())
    }

    /// Checks the seat's popup grabs and keyboard, as `check_popups_and_keyboard` says.
    fn check_grabs_and_keyboard(&self, seat: &SeatData) -> Result<(), String> {
        let Some(rules) = &seat.rules else {
            return Err("the seat's rules are out between two rounds".to_owned());
        };
        for name in rules.seat().popups() {
            let popup = rules.surface(*name);
            if popup.and_then(|it| self.popups.get(&id_of(it))).is_none() {
                return Err(format!(
                    "seat {} gives a grab to {:?}, which is not an open popup",
                    seat.id.0,
                    popup.map(Resource::id)
                ));
            }
        }
        let on = rules.seat().keyboard_on();
        let is_gone = on.is_some_and(|on| {
            rules
                .surface(on.surface)
                .is_none_or(|surface| !surface.is_alive())
        });
        if is_gone && !self.layout_dirty {
            return Err(format!(
                "seat {}'s keyboard is on a surface that is gone, and no arrangement will move it",
                seat.id.0
            ));
        }
        Ok(())
    }
}

fn id_of(surface: &WlSurface) -> ObjectId {
    ObjectId::from_raw(surface.id())
}

/// Sets what the next configure of `popup` says.
fn set_pending(popup: &PopupSurface, place: Place, positioner: PositionerState) {
    let corner = (place.x.at, place.y.at);
    let size = (place.x.length, place.y.length);
    popup.with_pending_state(|state| {
        state.geometry = Rectangle::new(corner.into(), size.into());
        state.positioner = positioner;
    });
}

/// Records the `xdg_popup` of `popup` as the holder of its surface's popup role, unless another
/// one that lives holds it: Smithay gives the surface the role again, which xdg-shell forbids, and
/// tracking both would put the surface twice in its window's tree. False when another holds it.
/// A surface whose first `xdg_popup` was destroyed may take a new one.
fn take_popup_role(popup: &PopupSurface) -> bool {
    let xdg_popup = popup.xdg_popup();
    with_states(popup.wl_surface(), |states| {
        let holder = states
            .data_map
            .get_or_insert_threadsafe(|| PopupRoleHolder(Mutex::new(xdg_popup.downgrade())));
        let mut held_by = holder.0.lock().unwrap_or_else(PoisonError::into_inner);
        if held_by.is_alive() && *held_by != *xdg_popup {
            return false;
        }
        *held_by = xdg_popup.downgrade();
        true
    })
}

/// The rules that a client's positioner gives.
fn positioner_of(asked: &PositionerState) -> Positioner {
    let (anchor_x, anchor_y) = match asked.anchor_edges {
        Anchor::Top => (Side::Middle, Side::Start),
        Anchor::Bottom => (Side::Middle, Side::End),
        Anchor::Left => (Side::Start, Side::Middle),
        Anchor::Right => (Side::End, Side::Middle),
        Anchor::TopLeft => (Side::Start, Side::Start),
        Anchor::BottomLeft => (Side::Start, Side::End),
        Anchor::TopRight => (Side::End, Side::Start),
        Anchor::BottomRight => (Side::End, Side::End),
        _ => (Side::Middle, Side::Middle),
    };
    let (gravity_x, gravity_y) = match asked.gravity {
        Gravity::Top => (Side::Middle, Side::Start),
        Gravity::Bottom => (Side::Middle, Side::End),
        Gravity::Left => (Side::Start, Side::Middle),
        Gravity::Right => (Side::End, Side::Middle),
        Gravity::TopLeft => (Side::Start, Side::Start),
        Gravity::BottomLeft => (Side::Start, Side::End),
        Gravity::TopRight => (Side::End, Side::Start),
        Gravity::BottomRight => (Side::End, Side::End),
        _ => (Side::Middle, Side::Middle),
    };
    let may = |adjustment| asked.constraint_adjustment.contains(adjustment);
    let rect = asked.anchor_rect;
    Positioner {
        x: Along {
            size: asked.rect_size.w,
            anchor_rect: Span::new(rect.loc.x, rect.size.w),
            anchor: anchor_x,
            gravity: gravity_x,
            offset: asked.offset.x,
            adjustments: Adjustments {
                flip: may(ConstraintAdjustment::FlipX),
                slide: may(ConstraintAdjustment::SlideX),
                resize: may(ConstraintAdjustment::ResizeX),
            },
        },
        y: Along {
            size: asked.rect_size.h,
            anchor_rect: Span::new(rect.loc.y, rect.size.h),
            anchor: anchor_y,
            gravity: gravity_y,
            offset: asked.offset.y,
            adjustments: Adjustments {
                flip: may(ConstraintAdjustment::FlipY),
                slide: may(ConstraintAdjustment::SlideY),
                resize: may(ConstraintAdjustment::ResizeY),
            },
        },
    }
}
