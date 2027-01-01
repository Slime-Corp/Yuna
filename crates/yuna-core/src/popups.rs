//! Popups (`xdg_popup`): menus and tooltips, placed by their positioner within the output their
//! window is shown on, drawn just above their window, called back with it, and dismissed with it.
//!
//! [`Popups`] keeps those that are open (`popups/tree.rs`), each with its place from its window's
//! geometry. Popups are not windows of the layout: they get no `WindowId` and never change it.
//!
//! What is said of a popup's window below holds for its layer surface, when it opens from a bar or a
//! wallpaper (`get_popup`): the popup is that surface's, within its output.
//!
//! A popup is placed at its initial commit and when it asks to be placed again (`reposition`): the
//! positioner's rules, then its constraint adjustments against the output its window is shown
//! on (`popups/place.rs`). One whose client asks it (`set_reactive`) is also as its window, its output or
//! the popup it is on moves, if that changes its place. That commit gets its configure; its first buffer shows it. Its commits arm its
//! window's output, and its frame callbacks and presentation feedback go with its window's
//! (`frames.rs`), at the hidden windows' rate when the window is hidden, never while it is
//! minimised.
//!
//! A popup that asks an explicit grab gets it as the seat's rules say
//! ([the rules](../../../docs/rules/seat.md#popups)): Yuna tells them the popup, its parent and its
//! window, and when one goes, and dismisses those that they dismiss. A grab that they refuse is
//! answered by dismissing the popup, as xdg-shell allows, but on a popup that has none of its own,
//! which is its client's error. While a layer surface holds the keyboard, none but its own popups are
//! given one: the grab would take it. A popup of a layer surface that has no keyboard, a bar's, takes it from
//! where it is. A popup dismissed already takes none.
//!
//! A popup is dismissed (`popup_done`) when its window unmaps or goes, and at once when it opens on a
//! window that is not mapped or has [`MAX_POPUPS_PER_WINDOW`] popups, on a parent popup already
//! dismissed, over [`MAX_POPUP_DEPTH`] popups, or by a positioner with nonsense values. Those on it go
//! with it. One that its client unmaps, by a commit without a buffer, closes untold, and opens again by
//! its next commit, as a new one does.

mod beside;
mod place;
mod tree;

use smithay::utils::Serial;
use smithay::wayland::compositor::get_role;
use wayland_server::Resource;
use wayland_server::protocol::wl_surface::WlSurface;
use yuna_seat::PopupRefusal;
use yuna_types::{OutputId, Rect, SurfaceId, WindowId};
use yuna_wayland::layer_shell::Layer;
use yuna_wayland::xdg_shell::POPUP_ROLE;
use yuna_wayland::{Display, ObjectId};

pub(crate) use self::place::{Adjustments, Along, Place, Positioner, Side, Span};
pub(crate) use self::tree::Popups;
use self::tree::{Popup, Refused};

use crate::output::OutputState;
use crate::seats::SeatData;
use crate::shell::{Toplevel, has_buffer, id_of};
use crate::state::State;
use crate::waits::applied_commit;
use crate::xdg_shell::PopupCommit;

/// A popup that is open, with its surface to draw.
pub(crate) type OpenPopup = Popup<WlSurface>;

/// The deepest chain of popups accepted: menus nest a few levels. A deeper chain is a client's
/// nonsense.
pub const MAX_POPUP_DEPTH: usize = 32;

/// The most popups one window may have, all depths together. Yuna's walks over a window's popups are
/// linear and run at each of its commits and refresh boundaries; a client that opened popups without
/// end would slow every one. Menus and their submenus stay far below.
pub const MAX_POPUPS_PER_WINDOW: usize = 64;

impl State {
    /// A new popup: open, and told its window's scale, or dismissed when its window has too many popups
    /// or it cannot be placed. Its first commit gets its configure. False when it is dismissed.
    pub(crate) fn open_popup(&mut self, popup: &WlSurface) -> bool {
        let opened = self.try_open_popup(popup);
        if let Err(why) = opened {
            tracing::debug!(why, "a popup is dismissed");
            self.tell_popup_done(&id_of(popup));
        }
        opened.is_ok()
    }

    /// Opens `popup`, or says why it cannot.
    fn try_open_popup(&mut self, popup: &WlSurface) -> Result<(), &'static str> {
        let surface = id_of(popup);
        let parent = self.xdg_shell.popup_parent(&surface);
        let parent = parent
            .and_then(|parent| self.wl_surface_of(parent))
            .ok_or("it has no parent")?;
        let on_popup = get_role(&parent) == Some(POPUP_ROLE);
        let root = if on_popup {
            self.root_of_popup(&parent)
        } else {
            Some(parent.clone())
        };
        let root = root.ok_or("its parent is dismissed")?;
        // A popup needs its window's place, and never shows without the menu it opens from: a
        // parent whose first image is not drawn yet shows now.
        if !has_buffer(&parent) {
            self.apply_waiting(&parent);
        }
        if self
            .place_popup(&id_of(&root), &id_of(&parent), &surface)
            .is_none()
        {
            return Err("its window is not mapped, or its positioner has nonsense values");
        }
        self.popups
            .open(surface, popup.clone(), &id_of(&parent), on_popup)
            .map_err(|refused| match refused {
                Refused::ParentClosed => "its parent is dismissed",
                Refused::TooDeep => "it is over too many popups",
                Refused::TooMany => "its window has too many popups",
                Refused::Open => "it is open already",
            })?;
        // So that its first buffer is drawn at its window's scale (`scale.rs`).
        self.tell_surface_preferred_scale(popup, popup);
        // Its surface may wait for a frame callback asked before it was this popup's.
        if self
            .toplevels
            .get(&root.id())
            .is_some_and(Toplevel::is_unseen)
        {
            self.hidden_window_may_wait(&root);
        }
        Ok(())
    }

    /// A commit in the popup whose surface is `popup_surface`, `surfaces` those it applied. Its
    /// initial commit gets its configure; every commit arms what its window's commits arm.
    pub(crate) fn popup_committed(&mut self, popup_surface: &WlSurface, surfaces: &[WlSurface]) {
        let surface = id_of(popup_surface);
        let commit = self.xdg_shell.popup_applied(
            &surface,
            || applied_commit(popup_surface),
            has_buffer(popup_surface),
        );
        if commit == PopupCommit::Unmaps {
            self.popup_gone(&surface);
            return;
        }
        let is_open = self.popups.get(&surface).is_some();
        let opens_again = !is_open && commit == PopupCommit::First;
        // One dismissed is no longer open: its client was told to destroy it.
        if !is_open && !(opens_again && self.open_popup(popup_surface)) {
            return;
        }
        let in_parent = self.xdg_shell.popup_corner(&surface);
        let geometry = self.xdg_shell.geometry(&surface).unwrap_or_default();
        let committed = beside::Committed {
            popup: &surface,
            content: self.committed_content,
        };
        let moves_those_on_it = self.popups.moved(&surface, in_parent, geometry.at);
        if commit == PopupCommit::First {
            self.place_and_configure_popup(&surface);
        }
        if let Some(root) = self.root_of_popup(popup_surface) {
            self.schedule_for_commit(&root, surfaces);
            let root = id_of(&root);
            if moves_those_on_it {
                self.place_reactive_popups_of(&root);
            }
            self.show_popups_beside(&root, Some(committed));
        }
    }

    /// Places the popup `surface`, open, by its positioner, and tells it where; or dismisses it, if it
    /// cannot be placed any more.
    pub(crate) fn place_and_configure_popup(&mut self, surface: &ObjectId) {
        let Some(popup) = self.popups.get(surface) else {
            return;
        };
        let root = self.popups.root_of(surface);
        let place = root.and_then(|root| self.place_popup(root, popup.parent(), surface));
        match place {
            Some(place) => self.tell_popup_place(surface, place),
            None => self.dismiss_popup(surface),
        }
    }

    /// The popups follow the windows, the layer surfaces and the outputs, just arranged: reactive ones are
    /// placed again, and the outputs beside show what is now past an edge. What moves is followed once, to
    /// where it goes: a menu told each step would never catch up.
    pub(crate) fn popups_follow(&mut self) {
        self.popups_follow_of(|_, _| true);
    }

    /// Those of layer surfaces follow alone, before any arrangement: the windows are not in their places yet.
    pub(crate) fn popups_follow_layer_surfaces(&mut self) {
        self.popups_follow_of(|state, root| state.layer_shell.is_layer_surface(root));
    }

    fn popups_follow_of(&mut self, follows: impl Fn(&State, &ObjectId) -> bool) {
        if self.popups.is_empty() {
            return;
        }
        let roots = self.popups.roots().filter(|root| follows(self, root));
        for root in roots.cloned().collect::<Vec<_>>() {
            self.place_reactive_popups_of(&root);
            self.show_popups_beside(&root, None);
        }
    }

    /// Places again the reactive popups of the window or the layer surface `root` whose place changed. None
    /// while it is not shown, nor on its way out of view: they would be placed by nothing, then again as it
    /// shows.
    fn place_reactive_popups_of(&mut self, root: &ObjectId) {
        let is_reactive = |popup: &&OpenPopup| {
            let positioner = self.xdg_shell.popup_positioner(popup.surface());
            positioner.is_some_and(|it| it.is_reactive)
        };
        let mut reactive = self.popups.of(root).iter().filter(is_reactive).peekable();
        if reactive.peek().is_none() {
            return;
        }
        let toplevel = root.raw().and_then(|root| self.toplevels.get(root));
        let goes = toplevel.is_some_and(|toplevel| {
            let place = toplevel.shown_on.zip(toplevel.window);
            place.is_none_or(|(output, window)| self.placed_in_view(output, window).is_none())
        });
        let Some(area) = self.output_area(root).filter(|_| !goes) else {
            return;
        };
        let moved = reactive.filter_map(|popup| {
            let surface = popup.surface();
            let told = self.xdg_shell.popup_told(surface)?;
            let place = self.place_popup_in(Some(area), root, popup.parent(), surface)?;
            (place != told).then(|| (surface.clone(), place))
        });
        for (surface, place) in moved.collect::<Vec<_>>() {
            self.tell_popup_place(&surface, place);
        }
    }

    /// Tells the client of the popup `surface` that it is dismissed, once.
    fn tell_popup_done(&mut self, surface: &ObjectId) {
        if let Some(popup) = self.xdg_shell.popup_dismissed(surface) {
            Display::from_wayland(self.display_handle.clone()).dismiss_popup(popup);
        }
    }

    /// Dismisses the popup whose surface is `surface`, if it is open, with those on it.
    fn dismiss_popup(&mut self, surface: &ObjectId) {
        if let Some(root) = self.popups.root_of(surface).cloned() {
            let closed = self.popups.close(surface);
            self.popups_closed(self.output_of_root(&root), &closed, &closed);
        }
    }

    /// The `xdg_popup` whose surface is `surface` is gone, or that surface, or its client unmapped it: it
    /// closes, untold, and those on it are dismissed.
    pub(crate) fn popup_gone(&mut self, surface: &ObjectId) {
        if let Some(root) = self.popups.root_of(surface).cloned() {
            let closed = self.popups.close(surface);
            let on_it = closed.split_last().map_or(&[][..], |(_, on_it)| on_it);
            self.popups_closed(self.output_of_root(&root), &closed, on_it);
        }
    }

    /// Dismisses every popup of the window or the layer surface `root`, which unmaps or goes, and ends the
    /// grabs they held. They leave `output`, unless they did.
    pub(crate) fn dismiss_popups_of(&mut self, root: &ObjectId, output: Option<OutputId>) {
        let closed = self.popups.close_all(root);
        self.popups_closed(output, &closed, &closed);
    }

    /// Dismisses the popups of the layer surfaces that a fullscreen window hides: nobody sees them, and
    /// one may have the keyboard.
    pub(crate) fn dismiss_popups_under_fullscreen(&mut self) {
        let is_hidden = |root: &&ObjectId| {
            let layers = &self.layer_shell;
            layers.is_layer_surface(root) && layers.shown_at(root).is_none()
        };
        let hidden = self.popups.roots().filter(is_hidden).cloned();
        for root in hidden.collect::<Vec<_>>() {
            let output = self.output_of_root(&root);
            self.dismiss_popups_of(&root, output);
        }
    }

    /// The output that the window or the layer surface `root` is on.
    fn output_of_root(&self, root: &ObjectId) -> Option<OutputId> {
        match root.raw().and_then(|root| self.toplevels.get(root)) {
            Some(toplevel) => toplevel.shown_on,
            None => self.layer_shell.output_of(root),
        }
    }

    /// The popups `closed`, the topmost first, which showed on `output`, are open no more: those of
    /// `dismissed` are told so, none shows there nor has a grab, and it draws again without them.
    fn popups_closed(
        &mut self,
        output: Option<OutputId>,
        closed: &[OpenPopup],
        dismissed: &[OpenPopup],
    ) {
        for popup in dismissed {
            self.tell_popup_done(&id_of(&popup.shown));
        }
        for popup in closed {
            self.leaves_beside(popup, &[]);
        }
        if let Some(output) = output {
            for popup in closed {
                self.tree_leaves(output, &popup.shown);
            }
            // A popup gone is something new to draw, but under the session's lock, where none shows.
            if !self.is_locked() {
                self.schedule_refresh_for_content(output, crate::rest::DrawCause::Popups);
            }
        }
        // The lowest first: its grab ends those of the popups on it, and the keyboard goes back once.
        for popup in closed.iter().rev() {
            self.popup_leaves_seat(&popup.shown);
        }
    }

    /// An explicit grab asked by a popup: granted, or refused by dismissing the popup. See the
    /// module's documentation.
    pub(crate) fn popup_grab_requested(&mut self, popup: &WlSurface, serial: Serial) {
        let surface = id_of(popup);
        // One that its client unmapped opens again by the commit that takes this grab: now, for its grab to
        // be given or refused as a new one's.
        if self.popups.get(&surface).is_none() && !self.xdg_shell.is_popup_dismissed(&surface) {
            self.open_popup(popup);
        }
        // Any other popup that is not open was told `popup_done`, and takes no grab.
        let Some(root) = self.root_of_popup(popup) else {
            tracing::debug!("a grab asked by a popup dismissed already is refused");
            return;
        };
        let focus = self.layer_shell_keyboard_focus();
        if focus.is_some_and(|focus| focus != root) {
            tracing::debug!("a popup grab is refused: a layer surface holds the keyboard");
            self.dismiss_popup(&surface);
            return;
        }
        let parent = self.xdg_shell.popup_parent(&surface);
        let parent = parent.and_then(|parent| self.wl_surface_of(parent));
        let asked = parent.and_then(|parent| {
            let surfaces = (popup, &parent, &root);
            let borrows_keyboard = !self.toplevels.contains_key(&root.id());
            self.ask_popup_grab(surfaces, borrows_keyboard, serial.into())
        });
        match asked {
            Some(Ok(())) => {}
            Some(Err(PopupRefusal::ParentWithoutGrab)) => {
                if let Some(error) = self.xdg_shell.not_the_topmost(&surface) {
                    Display::from_wayland(self.display_handle.clone()).post_error(&error);
                }
            }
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

    /// Where the popup `popup` of `root`, a window or a layer surface, goes, in the window geometry of its
    /// parent, whose surface is `parent`: by its positioner, kept within the output its root is
    /// shown on as its constraint adjustments allow. None when it cannot be placed: nonsense values, a
    /// root that is not shown, or a parent popup that is closed.
    fn place_popup(&self, root: &ObjectId, parent: &ObjectId, popup: &ObjectId) -> Option<Place> {
        let area = self.output_area(root);
        let window = root.raw().and_then(|root| self.toplevels.get(root)?.window);
        // A window shown on no output has nothing to keep its popups within.
        if area.is_none() && window.is_none() {
            return None;
        }
        self.place_popup_in(area, root, parent, popup)
    }

    /// As [`State::place_popup`], kept within `area`, from the root's window geometry, if there is one.
    fn place_popup_in(
        &self,
        mut area: Option<Place>,
        root: &ObjectId,
        parent: &ObjectId,
        popup: &ObjectId,
    ) -> Option<Place> {
        let positioner = self.xdg_shell.popup_positioner(popup)?;
        if !positioner.is_sane() {
            return None;
        }
        // Where the parent's window geometry is, from the root's.
        let (x, y) = if parent == root {
            (0, 0)
        } else {
            self.popups.get(parent)?.at
        };
        if let Some(area) = &mut area {
            area.x.at = area.x.at.saturating_sub(x);
            area.y.at = area.y.at.saturating_sub(y);
        }
        Some(positioner.place(area))
    }

    /// The output that shows the window or the layer surface `root`, from its window geometry's corner; none
    /// while none does.
    fn output_area(&self, root: &ObjectId) -> Option<Place> {
        match root.raw().and_then(|root| self.toplevels.get(root)) {
            Some(toplevel) => self.window_output_area(toplevel.window?, toplevel.shown_on),
            None => self.layer_output_area(root),
        }
    }

    /// The output `window` is shown on, from the window geometry's top-left corner, in whole
    /// logical units, from the last arrangement.
    fn window_output_area(&self, window: WindowId, shown_on: Option<OutputId>) -> Option<Place> {
        let output = &self.outputs[self.output_index(shown_on?)?];
        let placed = self.placed_on(output.id, window)?;
        // `as` saturates: an output far away still gives an area, only a wrong one.
        let span = |at: f64, length: f64| Span::new(at.round() as i32, length.round() as i32);
        Some(Place {
            x: span(output.rect.x - placed.x, output.rect.w),
            y: span(output.rect.y - placed.y, output.rect.h),
        })
    }

    /// Where the last arrangement put `window` on `output`.
    pub(crate) fn placed_on(&self, output: OutputId, window: WindowId) -> Option<Rect> {
        let mut placed = self.outputs[self.output_index(output)?].placed.iter();
        placed.find(|it| it.window == window).map(|it| it.rect)
    }

    /// Where the last arrangement put `window` on `output`, if some of it shows there: none for one that goes
    /// out of view, though it shows until its motion ends.
    pub(crate) fn placed_in_view(&self, output: OutputId, window: WindowId) -> Option<Rect> {
        let shown_on = self.outputs[self.output_index(output)?].rect;
        let placed = self.placed_on(output, window)?;
        placed.overlaps(&shown_on).then_some(placed)
    }

    /// The output that shows the layer surface `root`, from its corner, in logical units; none while it is
    /// not shown.
    fn layer_output_area(&self, root: &ObjectId) -> Option<Place> {
        let (output, (x, y)) = self.layer_shell.shown_at(root)?;
        let output = self.outputs[self.output_index(output)?].rect;
        Some(Place {
            x: Span::new(x.saturating_neg(), output.w.round() as i32),
            y: Span::new(y.saturating_neg(), output.h.round() as i32),
        })
    }

    /// The popups of the layer surfaces of `layers` on `output`, back to front, each with where its layer
    /// surface has its corner, as a window has its rectangle.
    pub(crate) fn popups_of_layers(
        &self,
        output: &OutputState,
        layers: &[Layer],
    ) -> Vec<(Rect, &OpenPopup)> {
        if self.popups.is_empty() {
            return Vec::new();
        }
        let layers = layers.iter();
        let mapped = layers.flat_map(|layer| self.layer_shell.mapped_on(output.id, *layer));
        let popups = mapped.flat_map(|root| {
            let (x, y) = root.position;
            let corner = Rect {
                x: output.rect.x + f64::from(x),
                y: output.rect.y + f64::from(y),
                w: 0.0,
                h: 0.0,
            };
            let popups = self.popups.of(root.surface).iter();
            popups.map(move |popup| (corner, popup))
        });
        popups.collect()
    }

    /// The surface of the window or the layer surface whose popup has the surface `popup`; none if it is no
    /// open popup.
    pub(crate) fn root_of_popup(&self, popup: &WlSurface) -> Option<WlSurface> {
        self.wl_surface_of(self.popups.root_of(&id_of(popup))?)
    }

    /// The surface of the window, or of the layer surface, that the tree of `root` is part of: itself, but
    /// for a popup.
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
            visit(&popup.shown);
        }
    }

    /// Checks Yuna's popups and the keyboard they take, for tests. The popups' own indexes agree
    /// (`popups/tree.rs`); each is on a mapped window or layer surface, its surface and its `xdg_popup` alive. Each popup
    /// that has a grab is open. The keyboard is on a live surface or on none, or, while an arrangement
    /// is pending, on a surface gone since the last one: that arrangement moves it. Says which rule is
    /// broken.
    pub(crate) fn check_popups_and_keyboard(&self) -> Result<(), String> {
        self.popups.check()?;
        for root in self.popups.roots() {
            let window = root.raw().and_then(|root| self.toplevels.get(root));
            let is_mapped = window.is_some_and(|toplevel| toplevel.window.is_some());
            if !is_mapped && self.layer_shell.shown_at(root).is_none() {
                return Err(format!(
                    "popups are open on {root:?}, no mapped window nor layer surface"
                ));
            }
            for popup in self.popups.of(root) {
                let surface = &popup.shown;
                if !surface.is_alive() || !self.xdg_shell.is_popup(&id_of(surface)) {
                    let id = surface.id();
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
