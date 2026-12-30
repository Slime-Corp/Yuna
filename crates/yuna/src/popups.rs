//! Popups (`xdg_popup`): menus and tooltips, placed by their positioner within the output their
//! window is shown on, drawn just above their window, called back with it, and dismissed with it.
//!
//! Smithay's [`PopupManager`] keeps each window's popups in a tree on its toplevel's surface, each
//! with its place relative to the toplevel's window geometry. Popups are not windows of the
//! layout: they get no `WindowId` and never change it.
//!
//! A popup is placed when it is created and when it asks to be placed again (`reposition`): the
//! positioner's rules, then its constraint adjustments against the output its window is shown
//! on. Its initial commit gets its configure; its first buffer shows it. Its commits arm its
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
//! [`MAX_POPUPS_PER_WINDOW`] popups, a parent popup already dismissed, a chain of parents that is
//! broken or deeper than [`MAX_POPUP_DEPTH`], or a positioner with nonsense values. A second
//! `xdg_popup` on a surface whose first lives ends its client, as a second toplevel does
//! (`shell.rs`).

use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};

use smithay::desktop::{PopupKind, PopupManager};
use smithay::utils::{Logical, Point, Rectangle, Serial};
use smithay::wayland::compositor::{get_role, with_states};
use smithay::wayland::shell::xdg::{
    PopupSurface, PositionerState, XDG_POPUP_ROLE, XdgPopupSurfaceData,
};
use wayland_protocols::xdg::shell::server::xdg_popup::XdgPopup;
use wayland_protocols::xdg::shell::server::xdg_wm_base;
use wayland_server::protocol::wl_surface::WlSurface;
use wayland_server::{Resource, Weak};
use yuna_seat::PopupRefusal;
use yuna_types::{OutputId, SeatId, SurfaceId, WindowId};

use crate::seats::SeatData;
use crate::shell::{Toplevel, has_buffer, refuse_second_role};
use crate::state::State;

/// The deepest chain of popups accepted: menus nest a few levels. A deeper chain is a client's
/// nonsense, or a cycle of parents, which Smithay neither refuses nor survives: its walks up a
/// popup's parents and down a window's tree have no bound.
pub const MAX_POPUP_DEPTH: usize = 32;

/// The most popups one window may have, all depths together. Smithay's walks over a window's
/// popups, and Yuna's, are linear and run at each of its commits and refresh boundaries; a client
/// that opened popups without end would slow every one. Menus and their submenus stay far below.
pub const MAX_POPUPS_PER_WINDOW: usize = 64;

/// The largest coordinate or size, in logical units, a positioner may hold. Placing a popup adds a
/// few of them; within this bound the sums stay far from `i32`'s limits.
const MAX_POSITIONER_VALUE: u32 = 1 << 20;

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
        let Some(toplevel) = popup_toplevel(popup.wl_surface()) else {
            tracing::debug!("a popup whose chain of parents is broken is dismissed");
            popup.send_popup_done();
            return;
        };
        // A popup needs its window's place, and never shows without the menu it opens from: a
        // parent whose first image is not drawn yet shows now.
        if let Some(parent) = popup.get_parent_surface().filter(|it| !has_buffer(it)) {
            self.apply_waiting(&parent);
        }
        if PopupManager::popups_for_surface(&toplevel).count() >= MAX_POPUPS_PER_WINDOW {
            tracing::debug!("a window has its most popups; a new one is dismissed");
            popup.send_popup_done();
            return;
        }
        let Some(geometry) = self.place_popup(&toplevel, &popup, &positioner) else {
            tracing::debug!(
                "a popup without a mapped window, or with nonsense values, is dismissed"
            );
            popup.send_popup_done();
            return;
        };
        popup.with_pending_state(|state| {
            state.geometry = geometry;
            state.positioner = positioner;
        });
        if let Err(error) = self.popups.track_popup(PopupKind::Xdg(popup.clone())) {
            tracing::debug!(%error, "a popup could not be tracked; it is dismissed");
            popup.send_popup_done();
            return;
        }
        // So that its first buffer is drawn at its window's scale (`scale.rs`).
        self.tell_surface_preferred_scale(popup.wl_surface(), popup.wl_surface());
        // Its surface may wait for a frame callback asked before it was this popup's.
        if self
            .toplevels
            .get(&toplevel.id())
            .is_some_and(Toplevel::is_unseen)
        {
            self.hidden_window_may_wait(&toplevel);
        }
    }

    /// A commit in the popup whose surface is `popup_surface`, `surfaces` those it applied. Its
    /// initial commit gets its configure; every commit arms what its window's commits arm.
    pub(crate) fn popup_committed(&mut self, popup_surface: &WlSurface, surfaces: &[WlSurface]) {
        self.popups.commit(popup_surface);
        // A dismissed popup is no longer tracked: its client was told to destroy it.
        let Some(PopupKind::Xdg(popup)) = self.popups.find_popup(popup_surface) else {
            return;
        };
        // Smithay resets the role of a popup that commits without a buffer, its parent included,
        // before this handler runs.
        if popup.get_parent_surface().is_none() {
            self.popup_unmapped(&popup);
            return;
        }
        if !popup.is_initial_configure_sent() {
            match popup.send_configure() {
                Ok(_) => self.counters.configures += 1,
                Err(error) => tracing::debug!(%error, "a popup's configure was refused"),
            }
        }
        if let Some(toplevel) = popup_toplevel(popup_surface) {
            self.schedule_for_commit(&toplevel, surfaces);
        }
    }

    /// A popup asks to be placed again with a new positioner: it is, and told so with `token`.
    pub(crate) fn popup_reposition_requested(
        &mut self,
        popup: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        if self.popups.find_popup(popup.wl_surface()).is_none() {
            return;
        }
        let Some(toplevel) = popup_toplevel(popup.wl_surface()) else {
            return;
        };
        match self.place_popup(&toplevel, &popup, &positioner) {
            Some(geometry) => {
                popup.with_pending_state(|state| {
                    state.geometry = geometry;
                    state.positioner = positioner;
                });
                popup.send_repositioned(token);
                self.counters.configures += 1;
            }
            None => self.dismiss_popup(&toplevel, &popup),
        }
    }

    /// A popup committed without a buffer. Smithay took it as its unmapping and reset its role,
    /// its parent included, so that it cannot be shown again: any later commit of it is its
    /// client's protocol error. It is dismissed with the popups over it, without a configure, and
    /// its window's output draws again without them.
    fn popup_unmapped(&mut self, popup: &PopupSurface) {
        match self.window_holding(popup.wl_surface()) {
            Some(toplevel) => self.dismiss_popup(&toplevel, popup),
            None => popup.send_popup_done(),
        }
    }

    /// A popup's `xdg_popup` or its surface is gone: its window's output draws again without it,
    /// and a grab it held may end.
    pub(crate) fn popup_gone(&mut self, popup_surface: &WlSurface) {
        if let Some(toplevel) = popup_toplevel(popup_surface) {
            self.refresh_output_of(&toplevel);
        }
        self.popup_leaves_seat(self.serving.served.id(), popup_surface);
    }

    /// An explicit grab asked by a popup: granted, or refused by dismissing the popup. See the
    /// module's documentation.
    pub(crate) fn popup_grab_requested(&mut self, popup: PopupSurface, serial: Serial) {
        let Some(toplevel) = popup_toplevel(popup.wl_surface()) else {
            popup.send_popup_done();
            return;
        };
        // A popup Yuna no longer tracks was told `popup_done` when it was left: at its creation,
        // or with its parent or its window. It takes no grab.
        if !is_tracked(&toplevel, popup.wl_surface()) {
            tracing::debug!("a grab asked by a popup dismissed already is refused");
            return;
        }
        if self.layer_shell_keyboard_focus().is_some() {
            tracing::debug!("a popup grab is refused: a layer surface holds the keyboard");
            self.dismiss_popup(&toplevel, &popup);
            return;
        }
        let parent = popup.get_parent_surface();
        let asked = parent.and_then(|parent| {
            let surfaces = (popup.wl_surface(), &parent, &toplevel);
            self.ask_popup_grab(self.serving.served.id(), surfaces, serial.into())
        });
        match asked {
            Some(Ok(())) => {}
            Some(Err(PopupRefusal::ParentWithoutGrab)) => popup.wl_surface().post_error(
                xdg_wm_base::Error::NotTheTopmostPopup,
                "xdg_popup was not created on the topmost popup",
            ),
            Some(Err(refusal)) => {
                tracing::debug!(?refusal, "a popup grab is refused");
                // The refusal may have dismissed it already, with the popups that it closed.
                if is_tracked(&toplevel, popup.wl_surface()) {
                    self.dismiss_popup(&toplevel, &popup);
                }
            }
            None => self.dismiss_popup(&toplevel, &popup),
        }
    }

    /// Dismisses `popups`, which `seat`'s rules say to, the topmost last; its pointer then looks at
    /// what they covered.
    pub(crate) fn dismiss_seats_popups(&mut self, seat: SeatId, popups: &[SurfaceId]) {
        let named = popups
            .iter()
            .rev()
            .filter_map(|popup| self.surface_named(seat, *popup));
        for surface in named.collect::<Vec<_>>() {
            let Some(PopupKind::Xdg(popup)) = self.popups.find_popup(&surface) else {
                continue;
            };
            match popup_toplevel(&surface) {
                Some(toplevel) => self.dismiss_popup(&toplevel, &popup),
                None => popup.send_popup_done(),
            }
        }
        self.look_again(seat);
    }

    /// Dismisses every popup of the toplevel whose surface is `toplevel`, which unmaps or goes,
    /// and ends the grabs they held.
    pub(crate) fn dismiss_popups_of(&mut self, toplevel: &WlSurface) {
        let popups: Vec<PopupKind> = PopupManager::popups_for_surface(toplevel)
            .map(|(popup, _)| popup)
            .collect();
        // Topmost first, so that each popup is told once: dismissing one tells the popups over it.
        for popup in &popups {
            if PopupManager::dismiss_popup(toplevel, popup).is_err()
                && let PopupKind::Xdg(popup) = popup
            {
                // The toplevel's surface is gone, and its tree with it: each popup is told here.
                popup.send_popup_done();
            }
        }
        for popup in &popups {
            self.popup_leaves_seat(self.serving.served.id(), popup.wl_surface());
        }
    }

    /// Where a popup of the toplevel whose surface is `toplevel_surface` goes, relative to its
    /// parent's window geometry: by its positioner, kept within the output its window is shown on
    /// as its constraint adjustments allow. None when it cannot be placed: nonsense values, no
    /// mapped window, or a parent popup no longer tracked.
    fn place_popup(
        &self,
        toplevel_surface: &WlSurface,
        popup: &PopupSurface,
        positioner: &PositionerState,
    ) -> Option<Rectangle<i32, Logical>> {
        if !positioner_is_sane(positioner) {
            return None;
        }
        let toplevel = self.toplevels.get(&toplevel_surface.id())?;
        let window = toplevel.window?;
        let parent = popup.get_parent_surface()?;
        // Where the parent's window geometry is, relative to the toplevel's.
        let parent_offset = if parent == *toplevel_surface {
            Point::default()
        } else {
            PopupManager::popups_for_surface(toplevel_surface)
                .find(|(tracked, _)| *tracked.wl_surface() == parent)
                .map(|(_, at)| at)?
        };
        // A window shown on no output has nothing to keep its popups within.
        let Some(output) = self.window_output_rect(window, toplevel.shown_on) else {
            return Some(positioner.get_geometry());
        };
        let target = Rectangle::new(output.loc - parent_offset, output.size);
        Some(positioner.get_unconstrained_geometry(target))
    }

    /// The output `window` is shown on, as a rectangle relative to the window geometry's
    /// top-left corner, in whole logical units, from the last arrangement.
    fn window_output_rect(
        &self,
        window: WindowId,
        shown_on: Option<OutputId>,
    ) -> Option<Rectangle<i32, Logical>> {
        let output = &self.outputs[self.output_index(shown_on?)?];
        let placed = output
            .placed
            .iter()
            .find(|placed| placed.window == window)?;
        // `as` saturates: an output far away still gives a rectangle, only a wrong one.
        let x = (output.rect.x - placed.rect.x).round() as i32;
        let y = (output.rect.y - placed.rect.y).round() as i32;
        let size = (output.rect.w.round() as i32, output.rect.h.round() as i32);
        Some(Rectangle::new((x, y).into(), size.into()))
    }

    /// Dismisses `popup` and the popups over it, which leave their window's tree, and whose grabs
    /// end.
    fn dismiss_popup(&mut self, toplevel: &WlSurface, popup: &PopupSurface) {
        let kind = PopupKind::Xdg(popup.clone());
        if !is_tracked(toplevel, popup.wl_surface())
            || PopupManager::dismiss_popup(toplevel, &kind).is_err()
        {
            popup.send_popup_done();
        }
        self.refresh_output_of(toplevel);
        self.popup_leaves_seat(self.serving.served.id(), popup.wl_surface());
    }

    /// The toplevel surface whose popup tree holds the popup of `popup_surface`, searched among
    /// its client's windows: for a popup whose chain of parents is gone. Popups are tracked only
    /// on mapped windows, so at most [`crate::MAX_WINDOWS_PER_CLIENT`] trees of at most
    /// [`MAX_POPUPS_PER_WINDOW`] popups are read.
    fn window_holding(&self, popup_surface: &WlSurface) -> Option<WlSurface> {
        let popup_id = popup_surface.id();
        self.windows
            .values()
            .filter(|surface| surface.same_client_as(&popup_id))
            .filter_map(|surface| self.toplevels.get(surface))
            .map(|toplevel| toplevel.wl_surface())
            .find(|toplevel| is_tracked(toplevel, popup_surface))
            .cloned()
    }

    /// Checks Yuna's popups and the keyboard they take, for tests. Every popup tracked, all
    /// clients together, is in the tree of the mapped window its chain of parents leads to, and
    /// in no tree twice; one whose window's surface is destroyed, or whose chain is gone, is in
    /// no live window's tree. Each popup that has a grab is tracked on a mapped window. The keyboard is on a live surface or on none, or, while an arrangement is
    /// pending, on a surface gone since the last one: that arrangement moves it. Says which rule
    /// is broken. Walks every popup, and for each the trees of every window.
    pub(crate) fn check_popups_and_keyboard(&self) -> Result<(), String> {
        let is_mapped = |root: &WlSurface| {
            self.toplevels
                .get(&root.id())
                .is_some_and(|toplevel| toplevel.window.is_some())
        };
        for popup in self.xdg_shell_state.popup_surfaces() {
            let surface = popup.wl_surface();
            if self.popups.find_popup(surface).is_none() {
                continue;
            }
            match popup_toplevel(surface) {
                // Smithay keeps the tree of a destroyed surface while its popups live; Yuna
                // dismissed them, and must not count them.
                Some(root) if !root.is_alive() => {
                    if is_tracked(&root, surface) {
                        return Err(format!(
                            "the popup {} of the destroyed surface {} is counted as tracked",
                            surface.id(),
                            root.id()
                        ));
                    }
                }
                Some(root) if is_mapped(&root) && is_tracked(&root, surface) => {}
                // A popup whose chain of parents is gone, its role reset by a commit without a
                // buffer after its window's surface was destroyed: Smithay still finds it in the
                // dead window's tree. It must be in no live window's tree.
                None => {
                    if let Some(window) = self
                        .toplevels
                        .values()
                        .map(|toplevel| toplevel.wl_surface())
                        .find(|window| is_tracked(window, surface))
                    {
                        return Err(format!(
                            "the popup {}, whose parents are gone, is tracked in the tree of {}",
                            surface.id(),
                            window.id()
                        ));
                    }
                }
                Some(_) => {
                    return Err(format!(
                        "the popup {} is tracked, but not in the tree of a mapped window its \
                         parents lead to",
                        surface.id()
                    ));
                }
            }
        }
        let windows = self
            .windows
            .values()
            .filter_map(|surface| self.toplevels.get(surface));
        for toplevel in windows {
            let mut seen = HashSet::new();
            for (popup, _) in PopupManager::popups_for_surface(toplevel.wl_surface()) {
                if !seen.insert(popup.wl_surface().id()) {
                    return Err(format!(
                        "the popup {} is twice in the tree of {}",
                        popup.wl_surface().id(),
                        toplevel.wl_surface().id()
                    ));
                }
            }
        }
        if let Some(seat) = &self.serving.seat {
            self.check_grabs_and_keyboard(seat, &is_mapped)?;
        }
        Ok(())
    }

    /// Checks the seat's popup grabs and keyboard, as `check_popups_and_keyboard` says.
    fn check_grabs_and_keyboard(
        &self,
        seat: &SeatData,
        is_mapped: &impl Fn(&WlSurface) -> bool,
    ) -> Result<(), String> {
        let Some(rules) = &seat.rules else {
            return Err("the seat's rules are out between two rounds".to_owned());
        };
        for name in rules.seat().popups() {
            let popup = rules.surface(*name);
            let toplevel = popup.and_then(popup_toplevel).filter(is_mapped);
            let tracked = popup
                .zip(toplevel.as_ref())
                .is_some_and(|(popup, toplevel)| is_tracked(toplevel, popup));
            if !tracked {
                return Err(format!(
                    "seat {} gives a grab to {:?}, which is not a popup that a mapped window tracks",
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

    /// Arms the next refresh of the output the toplevel whose surface is `toplevel` is shown on,
    /// so that a popup that left it is no longer drawn.
    pub(crate) fn refresh_output_of(&mut self, toplevel: &WlSurface) {
        if let Some(output) = self
            .toplevels
            .get(&toplevel.id())
            .and_then(|toplevel| toplevel.shown_on)
        {
            // A popup gone is something new to draw.
            self.schedule_refresh_for_content(output, crate::rest::DrawCause::Popups);
        }
    }
}

/// Runs `visit` on each surface whose tree makes a window: its toplevel's surface, then each of its
/// popups', topmost first.
pub(crate) fn for_each_window_surface(toplevel: &WlSurface, mut visit: impl FnMut(&WlSurface)) {
    visit(toplevel);
    for (popup, _) in PopupManager::popups_for_surface(toplevel) {
        visit(popup.wl_surface());
    }
}

/// Whether the popup of `popup_surface` is in the popup tree of the toplevel whose surface is
/// `toplevel`, alive and not dismissed. Walks at most [`MAX_POPUPS_PER_WINDOW`] popups. Smithay
/// keeps the tree of a destroyed surface while its popups live, but each was dismissed when the
/// surface went (`dismiss_popups_of`): none of them is tracked.
pub(crate) fn is_tracked(toplevel: &WlSurface, popup_surface: &WlSurface) -> bool {
    toplevel.is_alive()
        && PopupManager::popups_for_surface(toplevel)
            .any(|(popup, _)| popup.wl_surface() == popup_surface)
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

/// The toplevel surface a popup belongs to, through its parent popups. None for a surface that
/// is not a popup, or whose chain of parents is broken (a parent destroyed, or never set),
/// cyclic, or deeper than [`MAX_POPUP_DEPTH`].
pub(crate) fn popup_toplevel(popup: &WlSurface) -> Option<WlSurface> {
    let mut surface = popup.clone();
    for _ in 0..=MAX_POPUP_DEPTH {
        if get_role(&surface) != Some(XDG_POPUP_ROLE) {
            return (surface != *popup).then_some(surface);
        }
        surface = popup_parent(&surface)?;
    }
    None
}

/// The parent a popup surface was created with; none once its `xdg_popup` is destroyed.
fn popup_parent(popup: &WlSurface) -> Option<WlSurface> {
    with_states(popup, |states| {
        let role = states.data_map.get::<XdgPopupSurfaceData>()?.lock().ok()?;
        role.parent.clone()
    })
}

/// Whether a positioner's values can be placed: a size set, and every value within
/// [`MAX_POSITIONER_VALUE`].
fn positioner_is_sane(positioner: &PositionerState) -> bool {
    let size = positioner.rect_size;
    let anchor = positioner.anchor_rect;
    let values = [
        size.w,
        size.h,
        anchor.loc.x,
        anchor.loc.y,
        anchor.size.w,
        anchor.size.h,
        positioner.offset.x,
        positioner.offset.y,
    ];
    size.w > 0
        && size.h > 0
        && values
            .iter()
            .all(|value| value.unsigned_abs() <= MAX_POSITIONER_VALUE)
}
