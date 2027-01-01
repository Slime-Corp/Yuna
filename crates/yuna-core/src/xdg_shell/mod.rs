//! `xdg-shell` (version 7), with `xdg-decoration-unstable-v1` and `xdg-dialog-v1`, which add to its
//! windows (`extensions.rs`), and `xdg-foreign-unstable-v2`, which gives one a parent of another
//! program (`foreign.rs`), in the shape of a protocol module
//! ([the shape](../../../../docs/rules/protocol-modules.md)).
//!
//! It keeps what clients say of their windows and popups, tells them their configures, and holds each to
//! the order that the protocol asks: a role, a first commit without a buffer, a configure, its
//! acknowledgement, a buffer. Where windows go is the layout's (`shell.rs`), and which popups are open,
//! `popups/`'s.
//!
//! - **By surface.** A window or a popup is known by its `wl_surface`, as the core knows it. Its requests
//!   come by its role object, which `of_object` leads from.
//! - **An object without its surface is inert**: a client may destroy the `wl_surface` first. What its
//!   objects ask then changes nothing, and is no error.
//! - **A surface unmapped starts again**, as if its role object were new, but for the configures on their
//!   way (`roles.rs`).

mod extensions;
mod foreign;
mod positioner;
mod roles;

use rustc_hash::FxHashMap;
use yuna_surfaces::UpdateNumber;
use yuna_wayland::xdg_shell::{
    PopupConfigure, PopupError, PopupRequest, PositionerRequest, SUSPENDED_SINCE,
    ToplevelConfigure, ToplevelError, ToplevelRequest, ToplevelStates, WmBaseError, WmBaseRequest,
    XdgSurfaceError, XdgSurfaceRequest,
};
use yuna_wayland::{ObjectHandle, ObjectId, ProtocolError, Serial};

use crate::layer_shell::BufferChange;
use crate::popups::{Place, Positioner};
pub(crate) use foreign::Handle;
pub(crate) use roles::Area;
use roles::Role;

/// What this module reads of the core.
pub(crate) trait XdgShellView {
    /// The role that `surface` was given, which it keeps once its role object is gone.
    fn role_of(&self, surface: &ObjectId) -> SurfaceRole;

    /// Whether `surface` has a buffer, committed or only attached.
    fn has_buffer(&self, surface: &ObjectId) -> bool;

    /// Whether a popup is open on the popup `surface`.
    fn has_popup_on(&self, surface: &ObjectId) -> bool;

    /// The number of the next commit of `surface`.
    fn next_commit(&self, surface: &ObjectId) -> UpdateNumber;

    /// A new serial.
    fn next_serial(&self) -> Serial;

    /// A handle that no program guesses; none if the kernel gives nothing random.
    fn new_handle(&self) -> Option<Handle>;
}

/// The role of a surface, as xdg-shell tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SurfaceRole {
    None,
    Toplevel,
    Popup,
    Other,
}

/// What the core is to do, before the request returns.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum XdgShellChange {
    /// End a client for a protocol error.
    PostError(ProtocolError),
    /// `surface` is a window from now on: give it the role.
    ToplevelMade { surface: ObjectId },
    /// `surface` is a popup from now on, to open where its positioner says: give it the role.
    PopupMade { surface: ObjectId },
    /// Send a window its configure.
    ConfigureToplevel(ToplevelConfigure),
    /// The window `surface` acknowledged one of the many configures it was told: tell it what it is owed.
    ConfigureOwed { surface: ObjectId },
    /// The title or the application id of the window `surface` changed.
    TextsChanged { surface: ObjectId },
    /// The parent of the window `surface` changed.
    ParentChanged { surface: ObjectId },
    /// Tell the `zxdg_exported_v2` `object` its `handle`.
    Exported { object: ObjectId, handle: Handle },
    /// Tell the `zxdg_imported_v2` `object` that its window is imported no more.
    ImportEnded { object: ObjectId },
    /// The client of the window `surface` asks one of its states.
    StateAsked {
        surface: ObjectId,
        state: StateAsked,
    },
    /// The popup `surface` asks to be placed again, by its new positioner.
    Reposition { surface: ObjectId },
    /// The popup `surface`, not shown yet, asks an explicit grab with `serial`.
    Grab { surface: ObjectId, serial: Serial },
}

/// A state that a window's client asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StateAsked {
    Fullscreen(bool),
    Maximised(bool),
    Minimised,
}

/// What a commit that applied does to a popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PopupCommit {
    /// Its first: it is to be configured, opened again if it was unmapped.
    First,
    /// It takes its buffer away.
    Unmaps,
    /// Any other.
    Other,
}

/// What a window was told: its size, and its states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Told {
    size: (i32, i32),
    states: ToplevelStates,
}

/// An `xdg_surface`.
#[derive(Debug)]
struct XdgSurface {
    /// Its `wl_surface`; none once it is destroyed.
    surface: Option<ObjectId>,
    wm_base: ObjectId,
}

/// A window, by its `wl_surface`.
#[derive(Debug)]
struct Toplevel {
    role: Role<Told>,
    version: u32,
    /// The surface of its parent, another of these.
    parent: Option<ObjectId>,
    /// The `zxdg_imported_v2` that gave it, if one did.
    parent_by: Option<ObjectId>,
    title: Option<String>,
    app_id: Option<String>,
    decoration: Option<Decoration>,
    dialog: Option<Dialog>,
}

/// The `zxdg_toplevel_decoration_v1` of a window.
#[derive(Debug)]
struct Decoration {
    object: ObjectId,
    /// Whether the next configure tells it the mode: the first, and the answer to each request.
    is_owed: bool,
}

/// The `xdg_dialog_v1` of a window.
#[derive(Debug)]
struct Dialog {
    object: ObjectId,
    is_modal: bool,
}

/// A popup, by its `wl_surface`.
#[derive(Debug)]
struct Popup {
    role: Role<Place>,
    /// The surface it opens from; none when that is gone.
    parent: Option<ObjectId>,
    /// Whether it was made without a parent, for another protocol to give before its first commit.
    lacks_parent: bool,
    positioner: Positioner,
    /// The serial of the grab that its next commit takes.
    grab: Option<Serial>,
    /// The token of the `reposition` that its next configure answers.
    repositioned: Option<u32>,
    /// Whether it was told `popup_done`: it shows no more.
    is_dismissed: bool,
    /// Whether a commit with a buffer applied.
    is_shown: bool,
}

/// The windows and the popups of every client, as they say of themselves.
#[derive(Debug, Default)]
pub(crate) struct XdgShell {
    /// How many `xdg_surface`s live that each `xdg_wm_base` made; none for 0.
    wm_bases: FxHashMap<ObjectId, usize>,
    positioners: FxHashMap<ObjectId, positioner::Asked>,
    xdg_surfaces: FxHashMap<ObjectId, XdgSurface>,
    /// The `xdg_surface` of each `wl_surface` that has one.
    on_surface: FxHashMap<ObjectId, ObjectId>,
    toplevels: FxHashMap<ObjectId, Toplevel>,
    popups: FxHashMap<ObjectId, Popup>,
    /// The `wl_surface` of each `xdg_toplevel`, `xdg_popup`, decoration and dialog.
    of_object: FxHashMap<ObjectId, ObjectId>,
    foreign: foreign::Foreign,
}

/// The changes of an error alone.
fn error(error: ProtocolError) -> Vec<XdgShellChange> {
    vec![XdgShellChange::PostError(error)]
}

impl XdgShell {
    pub(crate) fn handle_wm_base_request(
        &mut self,
        view: &impl XdgShellView,
        object: &ObjectHandle,
        request: WmBaseRequest,
    ) -> Vec<XdgShellChange> {
        match request {
            WmBaseRequest::Destroy => {
                if self.wm_bases.contains_key(object.id()) {
                    return error(WmBaseError::DefunctSurfaces.on(
                        object.id().clone(),
                        "the xdg_wm_base is destroyed before the xdg_surfaces it made",
                    ));
                }
            }
            WmBaseRequest::CreatePositioner { id } => {
                self.positioners
                    .insert(id.id().clone(), positioner::Asked::default());
            }
            WmBaseRequest::GetXdgSurface { id, surface } => {
                let has_other_role = view.role_of(&surface) == SurfaceRole::Other;
                if has_other_role || self.on_surface.contains_key(&surface) {
                    return error(WmBaseError::Role.on(
                        object.id().clone(),
                        "the surface has another role, or an xdg_surface already",
                    ));
                }
                if view.has_buffer(&surface) {
                    return error(WmBaseError::InvalidSurfaceState.on(
                        object.id().clone(),
                        "the surface has a buffer attached or committed",
                    ));
                }
                *self.wm_bases.entry(object.id().clone()).or_default() += 1;
                self.on_surface.insert(surface.clone(), id.id().clone());
                self.xdg_surfaces.insert(
                    id.id().clone(),
                    XdgSurface {
                        surface: Some(surface),
                        wm_base: object.id().clone(),
                    },
                );
            }
        }
        Vec::new()
    }

    pub(crate) fn handle_positioner_request(
        &mut self,
        object: &ObjectHandle,
        request: PositionerRequest,
    ) -> Vec<XdgShellChange> {
        let Some(asked) = self.positioners.get_mut(object.id()) else {
            return Vec::new();
        };
        match asked.take(object.id(), request) {
            Ok(()) => Vec::new(),
            Err(refused) => error(refused),
        }
    }

    pub(crate) fn handle_xdg_surface_request(
        &mut self,
        view: &impl XdgShellView,
        object: &ObjectHandle,
        request: XdgSurfaceRequest,
    ) -> Vec<XdgShellChange> {
        let object = object.id();
        let Some(XdgSurface { surface, wm_base }) = self.xdg_surfaces.get(object) else {
            return Vec::new();
        };
        let Some(surface) = surface.clone() else {
            return Vec::new();
        };
        let has_role_object =
            self.toplevels.contains_key(&surface) || self.popups.contains_key(&surface);
        let makes_a_role = |role: SurfaceRole| {
            if has_role_object {
                return Err(XdgSurfaceError::AlreadyConstructed
                    .on(object.clone(), "the xdg_surface has a role object already"));
            }
            let given = view.role_of(&surface);
            if given != SurfaceRole::None && given != role {
                return Err(
                    WmBaseError::Role.on(wm_base.clone(), "the surface has another role already")
                );
            }
            Ok(())
        };
        match request {
            XdgSurfaceRequest::Destroy => {
                if has_role_object {
                    return error(XdgSurfaceError::DefunctRoleObject.on(
                        object.clone(),
                        "the xdg_surface is destroyed before its role object",
                    ));
                }
                Vec::new()
            }
            XdgSurfaceRequest::GetToplevel { id } => {
                if let Err(refused) = makes_a_role(SurfaceRole::Toplevel) {
                    return error(refused);
                }
                let toplevel = Toplevel {
                    role: Role::new(id.id().clone(), object.clone(), view.has_buffer(&surface)),
                    version: id.version(),
                    parent: None,
                    parent_by: None,
                    title: None,
                    app_id: None,
                    decoration: None,
                    dialog: None,
                };
                self.of_object.insert(id.id().clone(), surface.clone());
                self.toplevels.insert(surface.clone(), toplevel);
                vec![XdgShellChange::ToplevelMade { surface }]
            }
            XdgSurfaceRequest::GetPopup {
                id,
                parent,
                positioner,
            } => {
                if let Err(refused) = makes_a_role(SurfaceRole::Popup) {
                    return error(refused);
                }
                let positioner = match self.complete_positioner(&positioner, wm_base) {
                    Ok(positioner) => positioner,
                    Err(refused) => return error(refused),
                };
                let lacks_parent = parent.is_none();
                let parent = parent.and_then(|parent| self.xdg_surfaces.get(&parent));
                let popup = Popup {
                    role: Role::new(id.id().clone(), object.clone(), view.has_buffer(&surface)),
                    parent: parent.and_then(|parent| parent.surface.clone()),
                    lacks_parent,
                    positioner,
                    grab: None,
                    repositioned: None,
                    is_dismissed: false,
                    is_shown: false,
                };
                self.of_object.insert(id.id().clone(), surface.clone());
                self.popups.insert(surface.clone(), popup);
                vec![XdgShellChange::PopupMade { surface }]
            }
            // Its role object is gone, not its last configures: its client may answer one still.
            XdgSurfaceRequest::SetWindowGeometry { .. }
            | XdgSurfaceRequest::AckConfigure { .. }
                if !has_role_object =>
            {
                if view.role_of(&surface) != SurfaceRole::None {
                    return Vec::new();
                }
                error(
                    XdgSurfaceError::NotConstructed
                        .on(object.clone(), "the xdg_surface has no role object"),
                )
            }
            XdgSurfaceRequest::SetWindowGeometry {
                x,
                y,
                width,
                height,
            } => {
                if width <= 0 || height <= 0 {
                    return error(
                        XdgSurfaceError::InvalidSize
                            .on(object.clone(), "the window geometry has no area"),
                    );
                }
                let geometry = Some(Area {
                    at: (x, y),
                    size: (width, height),
                });
                let commit = view.next_commit(&surface);
                if let Some(toplevel) = self.toplevels.get_mut(&surface) {
                    toplevel
                        .role
                        .write(commit, |state| state.geometry = geometry);
                } else if let Some(popup) = self.popups.get_mut(&surface) {
                    popup.role.write(commit, |state| state.geometry = geometry);
                }
                Vec::new()
            }
            XdgSurfaceRequest::AckConfigure { serial } => {
                let (is_known, owed) = self.acknowledge(&surface, serial);
                if !is_known {
                    return error(XdgSurfaceError::InvalidSerial.on(
                        object.clone(),
                        "the serial is of no configure that waits to be acknowledged",
                    ));
                }
                owed.into_iter().collect()
            }
        }
    }

    /// The client of `surface` acknowledges `serial`: whether a configure waits by that name, and what is
    /// to be told now, if something was owed.
    fn acknowledge(
        &mut self,
        surface: &ObjectId,
        serial: Serial,
    ) -> (bool, Option<XdgShellChange>) {
        let surface = surface.clone();
        if let Some(toplevel) = self.toplevels.get_mut(&surface) {
            let configures = &mut toplevel.role.configures;
            let is_known = configures.acknowledge(serial);
            let owed = is_known && configures.take_owed();
            return (
                is_known,
                owed.then_some(XdgShellChange::ConfigureOwed { surface }),
            );
        }
        let Some(popup) = self.popups.get_mut(&surface) else {
            return (true, None);
        };
        let is_known = popup.role.configures.acknowledge(serial);
        let owed = is_known && popup.role.configures.take_owed();
        (
            is_known,
            owed.then_some(XdgShellChange::Reposition { surface }),
        )
    }

    /// The rules of `positioner`, whose use without all of them is an error on `wm_base`.
    fn complete_positioner(
        &self,
        positioner: &ObjectId,
        wm_base: &ObjectId,
    ) -> Result<Positioner, ProtocolError> {
        let asked = self.positioners.get(positioner);
        asked.and_then(positioner::Asked::complete).ok_or_else(|| {
            WmBaseError::InvalidPositioner.on(
                wm_base.clone(),
                "the positioner has no size or no anchor rectangle",
            )
        })
    }

    pub(crate) fn handle_toplevel_request(
        &mut self,
        view: &impl XdgShellView,
        object: &ObjectHandle,
        request: ToplevelRequest,
    ) -> Vec<XdgShellChange> {
        let object = object.id();
        let Some(surface) = self.of_object.get(object).cloned() else {
            return Vec::new();
        };
        if let ToplevelRequest::SetParent { parent } = &request {
            let parent = parent.as_ref().and_then(|it| self.of_object.get(it));
            let parent = parent.cloned();
            if let Some(parent) = &parent
                && let Some(by_another) = self.closes_a_circle(parent, &surface)
            {
                // Its client cannot know what another's import closes: the window has no parent then.
                if by_another {
                    return self.set_parent(&surface, None, None);
                }
                return error(ToplevelError::InvalidParent.on(
                    object.clone(),
                    "the parent is the window itself, or one that has it above",
                ));
            }
            return self.set_parent(&surface, parent, None);
        }
        let Some(toplevel) = self.toplevels.get_mut(&surface) else {
            return Vec::new();
        };
        let asks = |state| {
            vec![XdgShellChange::StateAsked {
                surface: surface.clone(),
                state,
            }]
        };
        let changes_texts = |text: &mut Option<String>, to: String| {
            if text.as_ref() == Some(&to) {
                return Vec::new();
            }
            *text = Some(to);
            vec![XdgShellChange::TextsChanged {
                surface: surface.clone(),
            }]
        };
        match request {
            ToplevelRequest::Destroy => {
                let Some(decoration) = &toplevel.decoration else {
                    return Vec::new();
                };
                error(extensions::orphaned(decoration))
            }
            ToplevelRequest::SetParent { .. } => Vec::new(),
            ToplevelRequest::SetTitle { title } => changes_texts(&mut toplevel.title, title),
            ToplevelRequest::SetAppId { app_id } => changes_texts(&mut toplevel.app_id, app_id),
            ToplevelRequest::Resize { edges } => {
                // None, an edge, or a corner: two edges that meet.
                if matches!(edges, 0 | 1 | 2 | 4 | 5 | 6 | 8 | 9 | 10) {
                    return Vec::new();
                }
                error(
                    ToplevelError::InvalidResizeEdge
                        .on(object.clone(), "the edge is none of the protocol's"),
                )
            }
            ToplevelRequest::SetMaxSize { width, height }
            | ToplevelRequest::SetMinSize { width, height }
                if width < 0 || height < 0 =>
            {
                error(ToplevelError::InvalidSize.on(object.clone(), "the size is negative"))
            }
            ToplevelRequest::SetMaxSize { width, height } => {
                let commit = view.next_commit(&surface);
                toplevel
                    .role
                    .write(commit, |state| state.max_size = (width, height));
                Vec::new()
            }
            ToplevelRequest::SetMinSize { width, height } => {
                let commit = view.next_commit(&surface);
                toplevel
                    .role
                    .write(commit, |state| state.min_size = (width, height));
                Vec::new()
            }
            ToplevelRequest::SetMaximised(is_so) => asks(StateAsked::Maximised(is_so)),
            ToplevelRequest::SetFullscreen(is_so) => asks(StateAsked::Fullscreen(is_so)),
            ToplevelRequest::SetMinimised => asks(StateAsked::Minimised),
        }
    }

    /// Gives the window `surface` the parent `parent`, or none, `by` a `zxdg_imported_v2` or by its own client.
    fn set_parent(
        &mut self,
        surface: &ObjectId,
        parent: Option<ObjectId>,
        by: Option<ObjectId>,
    ) -> Vec<XdgShellChange> {
        self.forget_import_of(surface);
        let Some(toplevel) = self.toplevels.get_mut(surface) else {
            return Vec::new();
        };
        toplevel.parent_by = by;
        if toplevel.parent == parent {
            return Vec::new();
        }
        toplevel.parent = parent;
        let surface = surface.clone();
        vec![XdgShellChange::ParentChanged { surface }]
    }

    /// Whether the window `surface` with the parent `parent` would be above itself; then, whether a parent
    /// that an import gave is among those between.
    fn closes_a_circle(&self, parent: &ObjectId, surface: &ObjectId) -> Option<bool> {
        let mut by_an_import = false;
        let mut at = parent;
        // It ends: no window is above itself, since this very check refused it.
        while at != surface {
            let toplevel = self.toplevels.get(at)?;
            by_an_import |= toplevel.parent_by.is_some();
            at = toplevel.parent.as_ref()?;
        }
        Some(by_an_import)
    }

    /// The windows whose parent is the window `surface`.
    pub(crate) fn children(&self, surface: &ObjectId) -> impl Iterator<Item = &ObjectId> {
        let all = self.toplevels.iter();
        let children = all.filter(move |(_, it)| it.parent.as_ref() == Some(surface));
        children.map(|(child, _)| child)
    }

    pub(crate) fn handle_popup_request(
        &mut self,
        view: &impl XdgShellView,
        object: &ObjectHandle,
        request: PopupRequest,
    ) -> Vec<XdgShellChange> {
        let Some(surface) = self.of_object.get(object.id()).cloned() else {
            return Vec::new();
        };
        match request {
            PopupRequest::Destroy => {
                if !view.has_popup_on(&surface) {
                    return Vec::new();
                }
                let refused = self.not_the_topmost(&surface);
                refused.map_or_else(Vec::new, error)
            }
            PopupRequest::Grab { serial } => {
                let Some(popup) = self.popups.get_mut(&surface) else {
                    return Vec::new();
                };
                if popup.role.has_buffer {
                    return error(PopupError::InvalidGrab.on(
                        object.id().clone(),
                        "the popup asks a grab once it has a buffer",
                    ));
                }
                popup.grab = Some(serial);
                Vec::new()
            }
            PopupRequest::Reposition { positioner, token } => {
                let Some(wm_base) = self.wm_base_of(&surface) else {
                    return Vec::new();
                };
                let positioner = match self.complete_positioner(&positioner, wm_base) {
                    Ok(positioner) => positioner,
                    Err(refused) => return error(refused),
                };
                let Some(popup) = self.popups.get_mut(&surface) else {
                    return Vec::new();
                };
                popup.positioner = positioner;
                popup.repositioned = Some(token);
                // Before its first configure, that one answers.
                if popup.is_dismissed || popup.role.configures.told().is_none() {
                    return Vec::new();
                }
                vec![XdgShellChange::Reposition { surface }]
            }
        }
    }

    /// The error of the client of the popup `surface`, which is not the topmost one.
    pub(crate) fn not_the_topmost(&self, surface: &ObjectId) -> Option<ProtocolError> {
        let wm_base = self.wm_base_of(surface)?.clone();
        Some(WmBaseError::NotTheTopmostPopup.on(wm_base, "the popup is not the topmost one"))
    }

    fn wm_base_of(&self, surface: &ObjectId) -> Option<&ObjectId> {
        let xdg_surface = self.xdg_surfaces.get(self.on_surface.get(surface)?)?;
        Some(&xdg_surface.wm_base)
    }

    /// The client of `surface` asks for a commit that does `buffer`, which nothing took yet.
    pub(crate) fn pre_commit(
        &mut self,
        view: &impl XdgShellView,
        surface: &ObjectId,
        buffer: BufferChange,
    ) -> Vec<XdgShellChange> {
        let commit = || view.next_commit(surface);
        if let Some(toplevel) = self.toplevels.get_mut(surface) {
            match toplevel.role.pre_commit(buffer, commit) {
                Ok(false) => {}
                Ok(true) => {
                    (toplevel.title, toplevel.app_id) = (None, None);
                    if let Some(decoration) = &mut toplevel.decoration {
                        decoration.is_owed = true;
                    }
                    let parent = toplevel.parent.take();
                    self.forget_import_of(surface);
                    self.give_children(surface, parent.as_ref());
                }
                Err(refused) => return error(refused),
            }
            return Vec::new();
        }
        let Some(popup) = self.popups.get_mut(surface) else {
            // One that had a role object may show what its client still draws: nothing of it is seen.
            if buffer == BufferChange::Attached
                && let Some(xdg_surface) = self.on_surface.get(surface)
                && view.role_of(surface) == SurfaceRole::None
            {
                return error(XdgSurfaceError::UnconfiguredBuffer.on(
                    xdg_surface.clone(),
                    "the surface has a buffer before it has a role object",
                ));
            }
            return Vec::new();
        };
        if popup.lacks_parent {
            return error(XdgSurfaceError::NotConstructed.on(
                popup.role.xdg_surface.clone(),
                "the popup is committed without a parent",
            ));
        }
        if let Err(refused) = popup.role.pre_commit(buffer, commit) {
            return error(refused);
        }
        let grab = popup.grab.take().map(|serial| XdgShellChange::Grab {
            surface: surface.clone(),
            serial,
        });
        grab.into_iter().collect()
    }

    /// A commit of the window `surface` applied, whose number `commit` gives.
    pub(crate) fn toplevel_applied(
        &mut self,
        surface: &ObjectId,
        commit: impl FnOnce() -> UpdateNumber,
    ) {
        if let Some(toplevel) = self.toplevels.get_mut(surface) {
            toplevel.role.applied(commit);
        }
    }

    /// A commit of the popup `surface` applied, whose number `commit` gives, and which `has_buffer`.
    pub(crate) fn popup_applied(
        &mut self,
        surface: &ObjectId,
        commit: impl FnOnce() -> UpdateNumber,
        has_buffer: bool,
    ) -> PopupCommit {
        let Some(popup) = self.popups.get_mut(surface) else {
            return PopupCommit::Other;
        };
        popup.role.applied(commit);
        let was_shown = std::mem::replace(&mut popup.is_shown, has_buffer);
        let is_configured = popup.role.configures.told().is_some();
        if was_shown && !has_buffer {
            PopupCommit::Unmaps
        } else if !has_buffer && !is_configured && !popup.is_dismissed {
            PopupCommit::First
        } else {
            PopupCommit::Other
        }
    }

    /// Tells the window `surface` its `size`, the last one if that is none, and its `states`, if one is
    /// news, or if it `is_owed` an answer. None when nothing is told.
    pub(crate) fn configure_toplevel(
        &mut self,
        view: &impl XdgShellView,
        surface: &ObjectId,
        size: Option<(i32, i32)>,
        mut states: ToplevelStates,
        is_owed: bool,
    ) -> Option<ToplevelConfigure> {
        let toplevel = self.toplevels.get_mut(surface)?;
        states.suspended &= toplevel.version >= SUSPENDED_SINCE;
        let last = toplevel.role.configures.told();
        let size = size.or(last.map(|last| last.size)).unwrap_or_default();
        let told = Told { size, states };
        if last == Some(told) && !is_owed {
            return None;
        }
        toplevel.configure(view, told)
    }

    /// Tells the window `surface` again what it was told last; none before its first configure.
    pub(crate) fn configure_again(
        &mut self,
        view: &impl XdgShellView,
        surface: &ObjectId,
    ) -> Option<ToplevelConfigure> {
        let toplevel = self.toplevels.get_mut(surface)?;
        let told = toplevel.role.configures.told()?;
        toplevel.configure(view, told)
    }

    /// Tells the popup `surface` its `place`, in answer to the last `reposition`, if any. None when too
    /// many configures wait: it is told once its client answers one.
    pub(crate) fn configure_popup(
        &mut self,
        view: &impl XdgShellView,
        surface: &ObjectId,
        place: Place,
    ) -> Option<PopupConfigure> {
        let popup = self.popups.get_mut(surface)?;
        let configures = &mut popup.role.configures;
        let serial = configures.tell(place, || view.next_serial())?;
        Some(PopupConfigure {
            popup: popup.role.object.clone(),
            xdg_surface: popup.role.xdg_surface.clone(),
            repositioned: popup.repositioned.take(),
            serial,
            at: (place.x.at, place.y.at),
            size: (place.x.length, place.y.length),
        })
    }

    /// The popup `surface` is dismissed: the `xdg_popup` to tell, once.
    pub(crate) fn popup_dismissed(&mut self, surface: &ObjectId) -> Option<&ObjectId> {
        let popup = self.popups.get_mut(surface)?;
        if std::mem::replace(&mut popup.is_dismissed, true) {
            return None;
        }
        Some(&popup.role.object)
    }

    /// Whether the popup `surface` was told `popup_done`.
    pub(crate) fn is_popup_dismissed(&self, surface: &ObjectId) -> bool {
        self.popups.get(surface).is_some_and(|it| it.is_dismissed)
    }

    pub(crate) fn positioner_destroyed(&mut self, object: &ObjectId) {
        self.positioners.remove(object);
    }

    pub(crate) fn xdg_surface_destroyed(&mut self, object: &ObjectId) {
        let Some(gone) = self.xdg_surfaces.remove(object) else {
            return;
        };
        if let Some(surface) = &gone.surface
            && self.on_surface.get(surface) == Some(object)
        {
            self.on_surface.remove(surface);
        }
        if let Some(made) = self.wm_bases.get_mut(&gone.wm_base) {
            *made -= 1;
            if *made == 0 {
                self.wm_bases.remove(&gone.wm_base);
            }
        }
    }

    /// The surface of the `xdg_toplevel` or the `xdg_popup` `object`, unless it is gone.
    pub(crate) fn surface_of(&self, object: &ObjectId) -> Option<&ObjectId> {
        self.of_object.get(object)
    }

    /// The `xdg_toplevel` or the `xdg_popup` `object` was destroyed.
    pub(crate) fn role_destroyed(&mut self, object: &ObjectId) -> Vec<XdgShellChange> {
        let surface = self.of_object.get(object).cloned();
        surface.map_or_else(Vec::new, |surface| self.forget_role(&surface))
    }

    /// Forgets the window or the popup `surface`, with the objects that name it.
    fn forget_role(&mut self, surface: &ObjectId) -> Vec<XdgShellChange> {
        self.forget_import_of(surface);
        let changes = self.end_exports_of(surface);
        let toplevel = self.toplevels.remove(surface);
        if let Some(toplevel) = &toplevel {
            self.give_children(surface, toplevel.parent.as_ref());
        }
        let popup = self.popups.remove(surface);
        let of_toplevel = toplevel.as_ref().map(|it| {
            let decoration = it.decoration.as_ref().map(|it| &it.object);
            let dialog = it.dialog.as_ref().map(|it| &it.object);
            [Some(&it.role.object), decoration, dialog]
        });
        let objects = of_toplevel.into_iter().flatten().flatten();
        for object in objects.chain(popup.as_ref().map(|it| &it.role.object)) {
            self.of_object.remove(object);
        }
        changes
    }

    /// The windows whose parent is `surface`, unmapped or gone, have `parent` from now on, its own.
    fn give_children(&mut self, surface: &ObjectId, parent: Option<&ObjectId>) {
        for child in self.toplevels.values_mut() {
            if child.parent.as_ref() == Some(surface) {
                child.parent = parent.cloned();
            }
        }
    }

    /// The `wl_surface` `surface` was destroyed: what is left of its objects is inert.
    pub(crate) fn surface_destroyed(&mut self, surface: &ObjectId) -> Vec<XdgShellChange> {
        if let Some(xdg_surface) = self.on_surface.remove(surface)
            && let Some(xdg_surface) = self.xdg_surfaces.get_mut(&xdg_surface)
        {
            xdg_surface.surface = None;
        }
        self.forget_role(surface)
    }

    /// Whether `surface` has an `xdg_toplevel`.
    pub(crate) fn is_toplevel(&self, surface: &ObjectId) -> bool {
        self.toplevels.contains_key(surface)
    }

    /// Whether `surface` has an `xdg_popup`.
    pub(crate) fn is_popup(&self, surface: &ObjectId) -> bool {
        self.popups.contains_key(surface)
    }

    /// Whether the window `surface` was told its first configure since it was made or unmapped.
    pub(crate) fn is_configured(&self, surface: &ObjectId) -> bool {
        let toplevel = self.toplevels.get(surface);
        toplevel.is_some_and(|it| it.role.configures.told().is_some())
    }

    /// The `xdg_toplevel` of the window `surface`.
    pub(crate) fn toplevel_of(&self, surface: &ObjectId) -> Option<&ObjectId> {
        Some(&self.toplevels.get(surface)?.role.object)
    }

    /// The surface of the parent of the window `surface`.
    pub(crate) fn parent(&self, surface: &ObjectId) -> Option<&ObjectId> {
        self.toplevels.get(surface)?.parent.as_ref()
    }

    /// The application id of the window `surface`, then its title.
    pub(crate) fn texts(&self, surface: &ObjectId) -> (Option<&str>, Option<&str>) {
        let toplevel = self.toplevels.get(surface);
        toplevel.map_or((None, None), |it| {
            (it.app_id.as_deref(), it.title.as_deref())
        })
    }

    /// The window geometry that the client of `surface`, a window or a popup, set, as last applied.
    pub(crate) fn geometry(&self, surface: &ObjectId) -> Option<Area> {
        if let Some(toplevel) = self.toplevels.get(surface) {
            return toplevel.role.current().geometry;
        }
        self.popups.get(surface)?.role.current().geometry
    }

    /// The smallest and the largest sizes of the window `surface`, as last applied; 0 on an axis for none.
    pub(crate) fn size_limits(&self, surface: &ObjectId) -> ((i32, i32), (i32, i32)) {
        let toplevel = self.toplevels.get(surface);
        toplevel.map_or(((0, 0), (0, 0)), |it| {
            let state = it.role.current();
            (state.min_size, state.max_size)
        })
    }

    /// The configure that the client of the window `surface` had acknowledged as of its commit applied
    /// last: its serial, and the size it said.
    pub(crate) fn acknowledged(&self, surface: &ObjectId) -> Option<(Serial, (i32, i32))> {
        let (serial, told) = self.toplevels.get(surface)?.role.current().acknowledged?;
        Some((serial, told.size))
    }

    /// The `xdg_popup` `object` opens from `parent`, another protocol's surface; from none when that is gone.
    /// Its surface, unless it had a parent, which it keeps.
    pub(crate) fn give_popup_parent(
        &mut self,
        object: &ObjectId,
        parent: Option<ObjectId>,
    ) -> Option<ObjectId> {
        let surface = self.of_object.get(object)?;
        let popup = self.popups.get_mut(surface)?;
        if !std::mem::take(&mut popup.lacks_parent) {
            return None;
        }
        popup.parent = parent;
        Some(surface.clone())
    }

    /// Whether the popup `surface` waits for another protocol to give it a parent.
    pub(crate) fn popup_lacks_parent(&self, surface: &ObjectId) -> bool {
        self.popups.get(surface).is_some_and(|it| it.lacks_parent)
    }

    /// The surface that the popup `surface` opens from.
    pub(crate) fn popup_parent(&self, surface: &ObjectId) -> Option<&ObjectId> {
        self.popups.get(surface)?.parent.as_ref()
    }

    /// The positioner of the popup `surface`.
    pub(crate) fn popup_positioner(&self, surface: &ObjectId) -> Option<Positioner> {
        Some(self.popups.get(surface)?.positioner)
    }

    /// Where the client of the popup `surface` was told last to show it; none before its first configure.
    pub(crate) fn popup_told(&self, surface: &ObjectId) -> Option<Place> {
        self.popups.get(surface)?.role.configures.told()
    }

    /// Where the popup `surface` shows, from its parent's window geometry: as its configure said that its
    /// client had acknowledged as of its commit applied last.
    pub(crate) fn popup_corner(&self, surface: &ObjectId) -> (i32, i32) {
        let popup = self.popups.get(surface);
        let acknowledged = popup.and_then(|it| it.role.current().acknowledged);
        acknowledged.map_or((0, 0), |(_, place)| (place.x.at, place.y.at))
    }
}

impl Toplevel {
    /// Tells it `told`. None when too many configures wait: its core tells it once its client answers one.
    fn configure(&mut self, view: &impl XdgShellView, told: Told) -> Option<ToplevelConfigure> {
        let is_first = self.role.configures.told().is_none();
        let serial = self.role.configures.tell(told, || view.next_serial())?;
        let decoration = self.decoration.as_mut();
        let decoration =
            decoration.and_then(|it| std::mem::take(&mut it.is_owed).then(|| it.object.clone()));
        Some(ToplevelConfigure {
            toplevel: self.role.object.clone(),
            xdg_surface: self.role.xdg_surface.clone(),
            decoration,
            is_first,
            serial,
            size: told.size,
            states: told.states,
        })
    }
}

#[cfg(test)]
mod tests;
