use std::cell::Cell;
use std::collections::HashMap;

use yuna_wayland::NewObject;
use yuna_wayland::xdg_decoration::{self, DecorationRequest};
use yuna_wayland::xdg_dialog::{self, DialogRequest};
use yuna_wayland::xdg_foreign::{ExporterRequest, ForeignError, ImportedRequest, ImporterRequest};
use yuna_wayland::xdg_shell::PositionerError;

use super::*;
use crate::popups::Span;

/// A core whose surfaces have what a test gives them.
#[derive(Default)]
struct FakeView {
    roles: HashMap<ObjectId, SurfaceRole>,
    with_buffer: Vec<ObjectId>,
    with_popup: Vec<ObjectId>,
    commit: Cell<u64>,
    serial: Cell<u32>,
}

impl XdgShellView for FakeView {
    fn role_of(&self, surface: &ObjectId) -> SurfaceRole {
        self.roles
            .get(surface)
            .copied()
            .unwrap_or(SurfaceRole::None)
    }

    fn has_buffer(&self, surface: &ObjectId) -> bool {
        self.with_buffer.contains(surface)
    }

    fn has_popup_on(&self, surface: &ObjectId) -> bool {
        self.with_popup.contains(surface)
    }

    fn next_commit(&self, _: &ObjectId) -> UpdateNumber {
        UpdateNumber(self.commit.get() + 1)
    }

    fn next_serial(&self) -> Serial {
        self.serial.set(self.serial.get() + 1);
        Serial(self.serial.get())
    }

    fn new_handle(&self) -> Option<Handle> {
        Some(Handle(self.next_serial().0.into()))
    }
}

/// A client's `xdg_wm_base`; the other objects are numbered by their surface.
const WM_BASE: u32 = 1;
const POSITIONER: u32 = 2;

fn object(id: u32) -> ObjectHandle {
    ObjectHandle::synthetic(1, id, 7)
}

fn id(id: u32) -> ObjectId {
    ObjectId::synthetic(1, id)
}

/// The `xdg_surface` of `surface`, its role object, its decoration, its dialog.
fn xdg_surface(surface: u32) -> u32 {
    surface + 1
}

fn role(surface: u32) -> u32 {
    surface + 2
}

fn decoration(surface: u32) -> u32 {
    surface + 3
}

fn dialog(surface: u32) -> u32 {
    surface + 4
}

#[derive(Default)]
struct Client {
    module: XdgShell,
    view: FakeView,
}

impl Client {
    fn get_xdg_surface(&mut self, surface: u32) -> Vec<XdgShellChange> {
        let request = WmBaseRequest::GetXdgSurface {
            id: NewObject::new(object(xdg_surface(surface))),
            surface: id(surface),
        };
        self.module
            .handle_wm_base_request(&self.view, &object(WM_BASE), request)
    }

    fn on_xdg_surface(&mut self, surface: u32, request: XdgSurfaceRequest) -> Vec<XdgShellChange> {
        let object = object(xdg_surface(surface));
        self.module
            .handle_xdg_surface_request(&self.view, &object, request)
    }

    fn get_toplevel(&mut self, surface: u32) -> Vec<XdgShellChange> {
        let id = NewObject::new(object(role(surface)));
        let changes = self.on_xdg_surface(surface, XdgSurfaceRequest::GetToplevel { id });
        self.give(surface, SurfaceRole::Toplevel, &changes);
        changes
    }

    fn get_popup(&mut self, surface: u32, parent: u32) -> Vec<XdgShellChange> {
        let request = XdgSurfaceRequest::GetPopup {
            id: NewObject::new(object(role(surface))),
            parent: Some(id(xdg_surface(parent))),
            positioner: id(POSITIONER),
        };
        let changes = self.on_xdg_surface(surface, request);
        self.give(surface, SurfaceRole::Popup, &changes);
        changes
    }

    fn give(&mut self, surface: u32, role: SurfaceRole, changes: &[XdgShellChange]) {
        if error_of(changes).is_none() {
            self.view.roles.insert(id(surface), role);
        }
    }

    /// A window, its first configure not told yet.
    fn window(&mut self, surface: u32) {
        assert_eq!(self.get_xdg_surface(surface), []);
        let changes = self.get_toplevel(surface);
        let surface = id(surface);
        assert_eq!(changes, [XdgShellChange::ToplevelMade { surface }]);
    }

    fn positioner(&mut self, requests: impl IntoIterator<Item = PositionerRequest>) {
        let id = NewObject::new(object(POSITIONER));
        let request = WmBaseRequest::CreatePositioner { id };
        self.module
            .handle_wm_base_request(&self.view, &object(WM_BASE), request);
        for request in requests {
            assert_eq!(self.on_positioner(request), []);
        }
    }

    fn on_positioner(&mut self, request: PositionerRequest) -> Vec<XdgShellChange> {
        self.module
            .handle_positioner_request(&object(POSITIONER), request)
    }

    fn on_toplevel(&mut self, surface: u32, request: ToplevelRequest) -> Vec<XdgShellChange> {
        self.module
            .handle_toplevel_request(&self.view, &object(role(surface)), request)
    }

    fn on_popup(&mut self, surface: u32, request: PopupRequest) -> Vec<XdgShellChange> {
        self.module
            .handle_popup_request(&self.view, &object(role(surface)), request)
    }

    fn configure(&mut self, surface: u32, size: (i32, i32)) -> Option<ToplevelConfigure> {
        let states = ToplevelStates::default();
        self.module
            .configure_toplevel(&self.view, &id(surface), Some(size), states, false)
    }

    fn configure_popup(&mut self, surface: u32, x: i32) -> Option<PopupConfigure> {
        let place = Place {
            x: Span { at: x, length: 100 },
            y: Span { at: 0, length: 50 },
        };
        self.module.configure_popup(&self.view, &id(surface), place)
    }

    fn acknowledge(&mut self, surface: u32, serial: Serial) -> Vec<XdgShellChange> {
        self.on_xdg_surface(surface, XdgSurfaceRequest::AckConfigure { serial })
    }

    /// A commit that does `buffer`, asked, then applied if it is no error.
    fn commit(&mut self, surface: u32, buffer: BufferChange) -> Vec<XdgShellChange> {
        let changes = self.ask_commit(surface, buffer);
        if error_of(&changes).is_none() {
            let number = UpdateNumber(self.view.commit.get());
            self.module.toplevel_applied(&id(surface), || number);
        }
        changes
    }

    fn ask_commit(&mut self, surface: u32, buffer: BufferChange) -> Vec<XdgShellChange> {
        let changes = self.module.pre_commit(&self.view, &id(surface), buffer);
        self.view.commit.set(self.view.commit.get() + 1);
        changes
    }

    fn popup_applied(&mut self, surface: u32, has_buffer: bool) -> PopupCommit {
        let number = UpdateNumber(self.view.commit.get());
        self.module
            .popup_applied(&id(surface), || number, has_buffer)
    }

    /// A window told `size`, which its client acknowledged, with a buffer.
    fn mapped_window(&mut self, surface: u32, size: (i32, i32)) {
        self.window(surface);
        let configure = self.configure(surface, size).expect("a first configure");
        assert_eq!(self.acknowledge(surface, configure.serial), []);
        assert_eq!(self.commit(surface, BufferChange::Attached), []);
    }

    fn get_decoration(&mut self, surface: u32, version: u32) -> Vec<XdgShellChange> {
        let request = xdg_decoration::ManagerRequest::GetToplevelDecoration {
            id: NewObject::new(object(decoration(surface))),
            toplevel: id(role(surface)),
        };
        let manager = ObjectHandle::synthetic(1, 3, version);
        self.module
            .handle_decoration_manager_request(&self.view, &manager, request)
    }
}

impl Client {
    /// Exports the window `surface` as `exported`: its handle.
    fn export(&mut self, surface: u32, exported: u32) -> String {
        let request = ExporterRequest::ExportToplevel {
            id: NewObject::new(object(exported)),
            surface: id(surface),
        };
        let exporter = object(5);
        let changes = self
            .module
            .handle_exporter_request(&self.view, &exporter, request);
        let [XdgShellChange::Exported { object, handle }] = &changes[..] else {
            panic!("not exported: {changes:?}");
        };
        assert_eq!(*object, id(exported));
        handle.to_string()
    }

    fn import(&mut self, handle: &str, imported: u32) -> Vec<XdgShellChange> {
        self.module
            .handle_importer_request(ImporterRequest::ImportToplevel {
                id: NewObject::new(object(imported)),
                handle: handle.to_owned(),
            })
    }

    fn set_parent_of(&mut self, imported: u32, surface: u32) -> Vec<XdgShellChange> {
        let surface = id(surface);
        let request = ImportedRequest::SetParentOf { surface };
        self.module
            .handle_imported_request(&object(imported), request)
    }
}

/// The object and the code of the error that `changes` end their client for.
fn error_of(changes: &[XdgShellChange]) -> Option<(ObjectId, u32)> {
    changes.iter().find_map(|change| match change {
        XdgShellChange::PostError(error) => Some((error.object.clone(), error.code)),
        _ => None,
    })
}

const SIZE: PositionerRequest = PositionerRequest::SetSize {
    width: 100,
    height: 50,
};

fn anchor(width: i32, height: i32) -> PositionerRequest {
    PositionerRequest::SetAnchorRect {
        x: 10,
        y: 20,
        width,
        height,
    }
}

const WINDOW: u32 = 10;
const OTHER: u32 = 20;
const THIRD: u32 = 30;

#[test]
fn a_surface_has_one_role_and_one_role_object() {
    let mut client = Client::default();
    client.view.roles.insert(id(OTHER), SurfaceRole::Other);
    assert_eq!(
        error_of(&client.get_xdg_surface(OTHER)),
        Some((id(WM_BASE), WmBaseError::Role as u32))
    );

    client.window(WINDOW);
    assert_eq!(
        error_of(&client.get_xdg_surface(WINDOW)),
        Some((id(WM_BASE), WmBaseError::Role as u32))
    );
    assert_eq!(
        error_of(&client.get_toplevel(WINDOW)),
        Some((
            id(xdg_surface(WINDOW)),
            XdgSurfaceError::AlreadyConstructed as u32
        ))
    );

    // Once its role object is gone, the same role alone may be given again.
    client.module.role_destroyed(&id(role(WINDOW)));
    client.positioner([SIZE, anchor(1, 1)]);
    assert_eq!(
        error_of(&client.get_popup(WINDOW, OTHER)),
        Some((id(WM_BASE), WmBaseError::Role as u32))
    );
    assert_eq!(error_of(&client.get_toplevel(WINDOW)), None);
}

#[test]
fn objects_are_destroyed_from_the_role_down() {
    let mut client = Client::default();
    client.window(WINDOW);
    let destroyed = client.on_xdg_surface(WINDOW, XdgSurfaceRequest::Destroy);
    let defunct = XdgSurfaceError::DefunctRoleObject as u32;
    assert_eq!(
        error_of(&destroyed),
        Some((id(xdg_surface(WINDOW)), defunct))
    );
    client.module.role_destroyed(&id(role(WINDOW)));
    assert_eq!(
        client.on_xdg_surface(WINDOW, XdgSurfaceRequest::Destroy),
        []
    );

    let destroy_base = |client: &mut Client| {
        let base = object(WM_BASE);
        let changes =
            client
                .module
                .handle_wm_base_request(&client.view, &base, WmBaseRequest::Destroy);
        error_of(&changes)
    };
    let defunct = WmBaseError::DefunctSurfaces as u32;
    assert_eq!(destroy_base(&mut client), Some((id(WM_BASE), defunct)));
    client
        .module
        .xdg_surface_destroyed(&id(xdg_surface(WINDOW)));
    assert_eq!(destroy_base(&mut client), None);
}

#[test]
fn a_buffer_waits_for_the_first_acknowledgement() {
    let unconfigured = |surface| {
        Some((
            id(xdg_surface(surface)),
            XdgSurfaceError::UnconfiguredBuffer as u32,
        ))
    };
    let mut client = Client::default();
    client.window(WINDOW);
    assert_eq!(client.commit(WINDOW, BufferChange::Kept), []);
    client.configure(WINDOW, (800, 600)).expect("told");
    let committed = client.ask_commit(WINDOW, BufferChange::Attached);
    assert_eq!(error_of(&committed), unconfigured(WINDOW));

    // One kept from the role object before counts as well.
    let mut client = Client::default();
    client.mapped_window(WINDOW, (800, 600));
    client.module.role_destroyed(&id(role(WINDOW)));
    client.view.with_buffer.push(id(WINDOW));
    client.get_toplevel(WINDOW);
    let committed = client.ask_commit(WINDOW, BufferChange::Kept);
    assert_eq!(error_of(&committed), unconfigured(WINDOW));

    // So does one on an `xdg_surface` that has no role object yet.
    let mut client = Client::default();
    client.get_xdg_surface(OTHER);
    let committed = client.ask_commit(OTHER, BufferChange::Attached);
    assert_eq!(error_of(&committed), unconfigured(OTHER));
}

#[test]
fn a_commit_answers_the_configure_acknowledged_before_it() {
    let mut client = Client::default();
    client.mapped_window(WINDOW, (800, 600));
    let first = client.module.acknowledged(&id(WINDOW));
    assert_eq!(first, Some((Serial(1), (800, 600))));

    let second = client.configure(WINDOW, (640, 480)).expect("told").serial;
    let third = client.configure(WINDOW, (320, 200)).expect("told").serial;
    assert_eq!(client.acknowledge(WINDOW, second), []);
    assert_eq!(client.module.acknowledged(&id(WINDOW)), first);
    // The next commit applies only later: it says what was acknowledged as it was asked.
    client.ask_commit(WINDOW, BufferChange::Attached);
    let number = UpdateNumber(client.view.commit.get());
    client.acknowledge(WINDOW, third);
    client.module.toplevel_applied(&id(WINDOW), || number);
    assert_eq!(
        client.module.acknowledged(&id(WINDOW)),
        Some((second, (640, 480)))
    );

    // A serial is good once.
    let error = error_of(&client.acknowledge(WINDOW, second));
    let invalid = XdgSurfaceError::InvalidSerial as u32;
    assert_eq!(error, Some((id(xdg_surface(WINDOW)), invalid)));
}

#[test]
fn a_window_is_told_what_is_news() {
    let mut client = Client::default();
    client.window(WINDOW);
    let first = client.configure(WINDOW, (800, 600)).expect("told");
    assert!(first.is_first);
    assert!(client.configure(WINDOW, (800, 600)).is_none());
    let second = client.configure(WINDOW, (801, 600)).expect("told");
    assert!(!second.is_first);

    // Before version 6, `suspended` is no state: it is no news either.
    let suspended = ToplevelStates {
        suspended: true,
        ..ToplevelStates::default()
    };
    let old = NewObject::new(ObjectHandle::synthetic(1, role(OTHER), SUSPENDED_SINCE - 1));
    client.get_xdg_surface(OTHER);
    client.on_xdg_surface(OTHER, XdgSurfaceRequest::GetToplevel { id: old });
    client.configure(OTHER, (800, 600)).expect("told");
    let module = &mut client.module;
    for (surface, is_told) in [(WINDOW, true), (OTHER, false)] {
        let configure =
            module.configure_toplevel(&client.view, &id(surface), None, suspended, false);
        assert_eq!(configure.is_some(), is_told);
    }
}

#[test]
fn the_configures_that_wait_are_bounded() {
    let mut client = Client::default();
    client.mapped_window(WINDOW, (800, 600));
    let mut told = Vec::new();
    for width in 1..1000 {
        told.extend(client.configure(WINDOW, (width, 600)));
    }
    assert_eq!(told.len(), 64);
    // Once one is acknowledged, the last is owed.
    let surface = id(WINDOW);
    assert_eq!(
        client.acknowledge(WINDOW, told[0].serial),
        [XdgShellChange::ConfigureOwed { surface }]
    );
    let last = client.configure(WINDOW, (999, 600)).expect("told");
    assert_eq!(last.size, (999, 600));
    assert_eq!(client.acknowledge(WINDOW, told[1].serial), []);

    // The first of a window unmapped is told, however many are on their way; the next is owed again.
    client.configure(WINDOW, (1, 600)).expect("told");
    client.commit(WINDOW, BufferChange::Removed);
    assert!(client.configure(WINDOW, (2, 600)).expect("told").is_first);
    assert!(client.configure(WINDOW, (3, 600)).is_none());
}

#[test]
fn an_unmapped_window_starts_again() {
    let mut client = Client::default();
    client.mapped_window(WINDOW, (800, 600));
    let title = || "a title".to_owned();
    let titled = client.on_toplevel(WINDOW, ToplevelRequest::SetTitle { title: title() });
    let surface = id(WINDOW);
    assert_eq!(titled, [XdgShellChange::TextsChanged { surface }]);
    // The same again is no news.
    let titled = client.on_toplevel(WINDOW, ToplevelRequest::SetTitle { title: title() });
    assert_eq!(titled, []);
    client.on_toplevel(
        WINDOW,
        ToplevelRequest::SetMinSize {
            width: 100,
            height: 90,
        },
    );
    client.commit(WINDOW, BufferChange::Kept);
    assert_eq!(client.module.size_limits(&id(WINDOW)).0, (100, 90));

    let on_its_way = client.configure(WINDOW, (640, 480)).expect("told").serial;
    client.commit(WINDOW, BufferChange::Removed);
    assert_eq!(client.module.texts(&id(WINDOW)), (None, None));
    assert_eq!(client.module.size_limits(&id(WINDOW)).0, (0, 0));
    assert!(!client.module.is_configured(&id(WINDOW)));
    assert_eq!(client.module.acknowledged(&id(WINDOW)), None);
    // It may still answer what was on its way.
    assert_eq!(client.acknowledge(WINDOW, on_its_way), []);
    let again = client.configure(WINDOW, (640, 480)).expect("told again");
    assert!(again.is_first);
}

#[test]
fn a_window_is_never_above_itself() {
    let mut client = Client::default();
    for surface in [WINDOW, OTHER, THIRD] {
        client.mapped_window(surface, (800, 600));
    }
    let set_parent = |client: &mut Client, surface, parent: Option<u32>| {
        let parent = parent.map(|parent| id(role(parent)));
        error_of(&client.on_toplevel(surface, ToplevelRequest::SetParent { parent }))
    };
    let refused = |surface| Some((id(role(surface)), ToplevelError::InvalidParent as u32));
    assert_eq!(
        set_parent(&mut client, WINDOW, Some(WINDOW)),
        refused(WINDOW)
    );
    assert_eq!(set_parent(&mut client, OTHER, Some(WINDOW)), None);
    assert_eq!(set_parent(&mut client, THIRD, Some(OTHER)), None);
    assert_eq!(
        set_parent(&mut client, WINDOW, Some(THIRD)),
        refused(WINDOW)
    );

    // The parent of a window that is unmapped takes its children, whose place it leaves.
    client.commit(OTHER, BufferChange::Removed);
    assert_eq!(client.module.parent(&id(THIRD)), Some(&id(WINDOW)));
    client.module.role_destroyed(&id(role(WINDOW)));
    assert_eq!(client.module.parent(&id(THIRD)), None);
}

#[test]
fn a_positioner_needs_a_size_and_an_anchor() {
    let mut client = Client::default();
    client.window(WINDOW);
    client.get_xdg_surface(OTHER);
    for incomplete in [vec![], vec![SIZE], vec![anchor(1, 1)]] {
        client.positioner(incomplete);
        let invalid = WmBaseError::InvalidPositioner as u32;
        assert_eq!(
            error_of(&client.get_popup(OTHER, WINDOW)),
            Some((id(WM_BASE), invalid))
        );
    }
    // An anchor without area is a point.
    client.positioner([SIZE, anchor(0, 0)]);
    assert_eq!(error_of(&client.get_popup(OTHER, WINDOW)), None);

    let invalid = Some((id(POSITIONER), PositionerError::InvalidInput as u32));
    for request in [
        anchor(-1, 1),
        PositionerRequest::SetSize {
            width: 0,
            height: 1,
        },
        PositionerRequest::SetAnchor { anchor: 9 },
        PositionerRequest::SetGravity { gravity: 9 },
    ] {
        assert_eq!(error_of(&client.on_positioner(request)), invalid);
    }
}

#[test]
fn a_popup_shows_again_once_unmapped() {
    let mut client = Client::default();
    client.window(WINDOW);
    client.positioner([SIZE, anchor(1, 1)]);
    client.get_xdg_surface(OTHER);
    let surface = id(OTHER);
    assert_eq!(
        client.get_popup(OTHER, WINDOW),
        [XdgShellChange::PopupMade { surface }]
    );
    for _ in 0..2 {
        assert_eq!(client.ask_commit(OTHER, BufferChange::Kept), []);
        assert_eq!(client.popup_applied(OTHER, false), PopupCommit::First);
        let configure = client.configure_popup(OTHER, 30).expect("told");
        client.acknowledge(OTHER, configure.serial);
        assert_eq!(client.ask_commit(OTHER, BufferChange::Attached), []);
        assert_eq!(client.popup_applied(OTHER, true), PopupCommit::Other);
        assert_eq!(client.module.popup_corner(&id(OTHER)), (30, 0));
        assert_eq!(client.ask_commit(OTHER, BufferChange::Removed), []);
        assert_eq!(client.popup_applied(OTHER, false), PopupCommit::Unmaps);
    }
    // Dismissed, it is told so once, and shows no more.
    assert!(client.module.popup_dismissed(&id(OTHER)).is_some());
    assert!(client.module.popup_dismissed(&id(OTHER)).is_none());
    client.ask_commit(OTHER, BufferChange::Kept);
    assert_eq!(client.popup_applied(OTHER, false), PopupCommit::Other);
}

#[test]
fn a_reposition_is_answered_by_its_token() {
    let mut client = Client::default();
    client.window(WINDOW);
    client.positioner([SIZE, anchor(1, 1)]);
    client.get_xdg_surface(OTHER);
    client.get_popup(OTHER, WINDOW);
    let reposition = |client: &mut Client, token| {
        let positioner = id(POSITIONER);
        client.on_popup(OTHER, PopupRequest::Reposition { positioner, token })
    };
    // The first configure answers what is asked before it.
    assert_eq!(reposition(&mut client, 5), []);
    let configure = client.configure_popup(OTHER, 0).expect("told");
    assert_eq!(configure.repositioned, Some(5));
    let surface = id(OTHER);
    assert_eq!(
        reposition(&mut client, 6),
        [XdgShellChange::Reposition { surface }]
    );
    let configure = client.configure_popup(OTHER, 0).expect("told");
    assert_eq!(configure.repositioned, Some(6));
    let configure = client.configure_popup(OTHER, 1).expect("told");
    assert_eq!(configure.repositioned, None);
}

#[test]
fn a_grab_is_asked_before_the_popup_shows() {
    let mut client = Client::default();
    client.window(WINDOW);
    client.positioner([SIZE, anchor(1, 1)]);
    client.get_xdg_surface(OTHER);
    client.get_popup(OTHER, WINDOW);
    let serial = Serial(9);
    assert_eq!(client.on_popup(OTHER, PopupRequest::Grab { serial }), []);
    let surface = id(OTHER);
    assert_eq!(
        client.ask_commit(OTHER, BufferChange::Kept),
        [XdgShellChange::Grab { surface, serial }]
    );
    let configure = client.configure_popup(OTHER, 0).expect("told");
    client.acknowledge(OTHER, configure.serial);
    client.ask_commit(OTHER, BufferChange::Attached);
    let refused = client.on_popup(OTHER, PopupRequest::Grab { serial });
    let invalid = PopupError::InvalidGrab as u32;
    assert_eq!(error_of(&refused), Some((id(role(OTHER)), invalid)));
}

#[test]
fn a_popup_without_a_parent_is_an_error_but_not_one_whose_parent_is_gone() {
    let mut client = Client::default();
    client.window(WINDOW);
    client.positioner([SIZE, anchor(1, 1)]);
    client.module.surface_destroyed(&id(WINDOW));
    client.get_xdg_surface(OTHER);
    client.get_popup(OTHER, WINDOW);
    assert_eq!(client.module.popup_parent(&id(OTHER)), None);
    assert_eq!(client.ask_commit(OTHER, BufferChange::Kept), []);

    client.get_xdg_surface(THIRD);
    let request = XdgSurfaceRequest::GetPopup {
        id: NewObject::new(object(role(THIRD))),
        parent: None,
        positioner: id(POSITIONER),
    };
    assert_eq!(error_of(&client.on_xdg_surface(THIRD, request)), None);
    let committed = client.ask_commit(THIRD, BufferChange::Kept);
    let not_constructed = XdgSurfaceError::NotConstructed as u32;
    let expected = Some((id(xdg_surface(THIRD)), not_constructed));
    assert_eq!(error_of(&committed), expected);
}

#[test]
fn what_needs_a_role_or_an_edge_is_refused_without() {
    let mut client = Client::default();
    client.get_xdg_surface(WINDOW);
    let not_constructed = XdgSurfaceError::NotConstructed as u32;
    let expected = Some((id(xdg_surface(WINDOW)), not_constructed));
    let refused = client.acknowledge(WINDOW, Serial(1));
    assert_eq!(error_of(&refused), expected);
    let geometry = XdgSurfaceRequest::SetWindowGeometry {
        x: 0,
        y: 0,
        width: 10,
        height: 10,
    };
    let refused = client.on_xdg_surface(WINDOW, geometry);
    assert_eq!(error_of(&refused), expected);

    client.get_toplevel(WINDOW);
    let resize = |client: &mut Client, edges| {
        error_of(&client.on_toplevel(WINDOW, ToplevelRequest::Resize { edges }))
    };
    // The bottom and the right meet; the top and the bottom do not.
    assert_eq!(resize(&mut client, 10), None);
    let invalid = ToplevelError::InvalidResizeEdge as u32;
    assert_eq!(resize(&mut client, 3), Some((id(role(WINDOW)), invalid)));
}

#[test]
fn a_popup_under_another_is_not_destroyed_first() {
    let mut client = Client::default();
    client.window(WINDOW);
    client.positioner([SIZE, anchor(1, 1)]);
    client.get_xdg_surface(OTHER);
    client.get_popup(OTHER, WINDOW);
    assert_eq!(client.on_popup(OTHER, PopupRequest::Destroy), []);
    client.view.with_popup.push(id(OTHER));
    let refused = client.on_popup(OTHER, PopupRequest::Destroy);
    let not_topmost = WmBaseError::NotTheTopmostPopup as u32;
    assert_eq!(error_of(&refused), Some((id(WM_BASE), not_topmost)));
}

#[test]
fn a_decoration_is_told_the_mode_at_each_request() {
    let mut client = Client::default();
    client.window(WINDOW);
    // Before the first configure, that one tells it.
    assert_eq!(client.get_decoration(WINDOW, 2), []);
    let on_decoration = |client: &mut Client, request| {
        let object = object(decoration(WINDOW));
        client
            .module
            .handle_decoration_request(&client.view, &object, request)
    };
    let set = DecorationRequest::SetMode { mode: 1 };
    assert_eq!(on_decoration(&mut client, set), []);
    let first = client.configure(WINDOW, (800, 600)).expect("told");
    assert_eq!(first.decoration, Some(id(decoration(WINDOW))));
    let second = client.configure(WINDOW, (801, 600)).expect("told");
    assert_eq!(second.decoration, None);
    let changes = on_decoration(&mut client, DecorationRequest::UnsetMode);
    let [XdgShellChange::ConfigureToplevel(third)] = &changes[..] else {
        panic!("no configure: {changes:?}");
    };
    assert_eq!(third.decoration, Some(id(decoration(WINDOW))));
    assert_eq!(third.size, (801, 600));

    let wrong = on_decoration(&mut client, DecorationRequest::SetMode { mode: 3 });
    let invalid = xdg_decoration::DecorationError::InvalidMode as u32;
    assert_eq!(error_of(&wrong), Some((id(decoration(WINDOW)), invalid)));
    let twice = client.get_decoration(WINDOW, 2);
    let already = xdg_decoration::DecorationError::AlreadyConstructed as u32;
    assert_eq!(error_of(&twice), Some((id(3), already)));
    let orphaned = client.on_toplevel(WINDOW, ToplevelRequest::Destroy);
    let code = xdg_decoration::DecorationError::Orphaned as u32;
    assert_eq!(error_of(&orphaned), Some((id(decoration(WINDOW)), code)));
}

#[test]
fn a_decoration_comes_after_a_buffer_from_version_2() {
    for (version, is_refused) in [(1, true), (2, false)] {
        let mut client = Client::default();
        client.mapped_window(WINDOW, (800, 600));
        client.view.with_buffer.push(id(WINDOW));
        let changes = client.get_decoration(WINDOW, version);
        assert_eq!(error_of(&changes).is_some(), is_refused, "{version}");
    }
}

#[test]
fn a_dialog_is_modal_until_its_object_goes() {
    let mut client = Client::default();
    client.window(WINDOW);
    let get = |client: &mut Client| {
        let request = xdg_dialog::ManagerRequest::GetXdgDialog {
            id: NewObject::new(object(dialog(WINDOW))),
            toplevel: id(role(WINDOW)),
        };
        client
            .module
            .handle_dialog_manager_request(&object(4), request)
    };
    assert_eq!(get(&mut client), []);
    let already = xdg_dialog::ManagerError::AlreadyUsed as u32;
    assert_eq!(error_of(&get(&mut client)), Some((id(4), already)));
    let modal = DialogRequest::SetModal(true);
    let object = object(dialog(WINDOW));
    client.module.handle_dialog_request(&object, modal);
    assert!(client.module.is_modal(&id(WINDOW)));
    client.module.dialog_destroyed(&id(dialog(WINDOW)));
    assert!(!client.module.is_modal(&id(WINDOW)));
}

const EXPORTED: u32 = 100;
const IMPORTED: u32 = 101;

#[test]
fn an_import_gives_a_parent_while_both_ends_live() {
    let parent_changed = |surface| XdgShellChange::ParentChanged {
        surface: id(surface),
    };
    let ended = XdgShellChange::ImportEnded {
        object: id(IMPORTED),
    };
    let named = || {
        let mut client = Client::default();
        client.mapped_window(WINDOW, (800, 600));
        client.mapped_window(OTHER, (800, 600));
        let handle = client.export(WINDOW, EXPORTED);
        assert_eq!(client.import(&handle, IMPORTED), []);
        assert_eq!(
            client.set_parent_of(IMPORTED, OTHER),
            [parent_changed(OTHER)]
        );
        assert_eq!(client.module.parent(&id(OTHER)), Some(&id(WINDOW)));
        client
    };

    let mut client = named();
    let changes = client.module.imported_destroyed(&id(IMPORTED));
    assert_eq!(changes, [parent_changed(OTHER)]);
    assert_eq!(client.module.parent(&id(OTHER)), None);

    let mut client = named();
    let changes = client.module.exported_destroyed(&id(EXPORTED));
    assert_eq!(changes, [parent_changed(OTHER), ended.clone()]);

    let mut client = named();
    let changes = client.module.surface_destroyed(&id(WINDOW));
    assert_eq!(changes, [parent_changed(OTHER), ended]);
    assert_eq!(client.module.parent(&id(OTHER)), None);

    // A parent that the child's own client named since is not the import's to take back.
    let mut client = named();
    client.mapped_window(THIRD, (800, 600));
    let parent = Some(id(role(THIRD)));
    client.on_toplevel(OTHER, ToplevelRequest::SetParent { parent });
    assert_eq!(client.module.imported_destroyed(&id(IMPORTED)), []);
    assert_eq!(client.module.parent(&id(OTHER)), Some(&id(THIRD)));
}

#[test]
fn an_import_is_of_a_window_and_by_its_very_handle() {
    let mut client = Client::default();
    client.mapped_window(WINDOW, (800, 600));
    client.get_xdg_surface(OTHER);
    let handle = client.export(WINDOW, EXPORTED);
    let short = handle.trim_start_matches('0').to_owned();
    for wrong in ["", "nonsense", &short, &format!("+{}", &handle[1..])] {
        let object = id(IMPORTED);
        let ended = [XdgShellChange::ImportEnded { object }];
        assert_eq!(client.import(wrong, IMPORTED), ended, "{wrong}");
        assert_eq!(client.set_parent_of(IMPORTED, WINDOW), []);
    }

    client.import(&handle, IMPORTED);
    let invalid = ForeignError::InvalidSurface as u32;
    let refused = client.set_parent_of(IMPORTED, OTHER);
    assert_eq!(error_of(&refused), Some((id(IMPORTED), invalid)));
    // No window goes above itself, by another's name either.
    assert_eq!(client.set_parent_of(IMPORTED, WINDOW), []);
    assert_eq!(client.module.parent(&id(WINDOW)), None);
    let request = ExporterRequest::ExportToplevel {
        id: NewObject::new(object(EXPORTED + 5)),
        surface: id(OTHER),
    };
    let exporter = object(5);
    let refused = client
        .module
        .handle_exporter_request(&client.view, &exporter, request);
    assert_eq!(error_of(&refused), Some((id(5), invalid)));
}

/// A circle that another client's import takes part in is no error of the client that closes it: it cannot
/// know of it.
#[test]
fn a_circle_through_an_import_is_refused_without_an_error() {
    let mut client = Client::default();
    let windows = [(WINDOW, EXPORTED), (OTHER, EXPORTED + 2)];
    for (surface, exported) in windows {
        client.mapped_window(surface, (800, 600));
        let handle = client.export(surface, exported);
        client.import(&handle, exported + 1);
    }
    assert_eq!(client.set_parent_of(EXPORTED + 1, OTHER).len(), 1);
    assert_eq!(client.set_parent_of(EXPORTED + 3, WINDOW), []);
    let parent = Some(id(role(OTHER)));
    let request = ToplevelRequest::SetParent { parent };
    assert_eq!(client.on_toplevel(WINDOW, request), []);
    assert_eq!(client.module.parent(&id(WINDOW)), None);
    assert_eq!(client.module.parent(&id(OTHER)), Some(&id(WINDOW)));

    // The parent that it had is not kept for the one that it asked.
    client.mapped_window(THIRD, (800, 600));
    let parent = Some(id(role(THIRD)));
    client.on_toplevel(WINDOW, ToplevelRequest::SetParent { parent });
    assert_eq!(client.set_parent_of(EXPORTED + 3, WINDOW).len(), 1);
    assert_eq!(client.module.parent(&id(WINDOW)), None);
}

#[test]
fn a_window_unmapped_leaves_its_exports_and_its_import() {
    let mut client = Client::default();
    for surface in [WINDOW, OTHER, THIRD] {
        client.mapped_window(surface, (800, 600));
    }
    let parent = Some(id(role(WINDOW)));
    client.on_toplevel(OTHER, ToplevelRequest::SetParent { parent });
    let handle = client.export(OTHER, EXPORTED);
    client.import(&handle, IMPORTED);
    client.set_parent_of(IMPORTED, THIRD);

    // The parent goes, still exported: its own takes the child, until the import ends.
    client.commit(OTHER, BufferChange::Removed);
    assert_eq!(client.module.parent(&id(THIRD)), Some(&id(WINDOW)));
    assert_eq!(client.import(&handle, IMPORTED + 1), []);
    assert_eq!(client.module.imported_destroyed(&id(IMPORTED)).len(), 1);
    assert_eq!(client.module.parent(&id(THIRD)), None);

    // The child goes: its parent is forgotten, and the import has nothing to take back.
    client.set_parent_of(IMPORTED + 1, THIRD);
    client.commit(THIRD, BufferChange::Removed);
    assert_eq!(client.module.parent(&id(THIRD)), None);
    assert_eq!(client.module.imported_destroyed(&id(IMPORTED + 1)), []);
}

#[test]
fn nothing_is_left_of_what_is_gone() {
    let mut client = Client::default();
    client.positioner([SIZE, anchor(1, 1)]);
    client.mapped_window(WINDOW, (800, 600));
    client.get_decoration(WINDOW, 2);
    client.get_xdg_surface(OTHER);
    client.get_popup(OTHER, WINDOW);
    client.mapped_window(THIRD, (800, 600));
    for (surface, exported) in [(WINDOW, EXPORTED), (THIRD, EXPORTED + 2)] {
        let handle = client.export(surface, exported);
        client.import(&handle, exported + 1);
        client.set_parent_of(exported + 1, WINDOW);
        client.set_parent_of(exported + 1, THIRD);
    }

    // The `wl_surface` first, for one.
    client.module.surface_destroyed(&id(WINDOW));
    let title = String::new();
    let request = ToplevelRequest::SetTitle { title };
    assert_eq!(client.on_toplevel(WINDOW, request), []);
    let serial = Serial(1000);
    assert_eq!(client.acknowledge(WINDOW, serial), []);
    for surface in [WINDOW, OTHER, THIRD] {
        client.module.decoration_destroyed(&id(decoration(surface)));
        client.module.role_destroyed(&id(role(surface)));
        client
            .module
            .xdg_surface_destroyed(&id(xdg_surface(surface)));
        client.module.surface_destroyed(&id(surface));
    }
    client.module.positioner_destroyed(&id(POSITIONER));
    for exported in [EXPORTED, EXPORTED + 2] {
        client.module.exported_destroyed(&id(exported));
        client.module.imported_destroyed(&id(exported + 1));
    }

    assert!(client.module.has_nothing_foreign());
    let XdgShell {
        wm_bases,
        positioners,
        xdg_surfaces,
        on_surface,
        toplevels,
        popups,
        of_object,
        foreign: _,
    } = &client.module;
    assert!(wm_bases.is_empty() && positioners.is_empty() && xdg_surfaces.is_empty());
    assert!(on_surface.is_empty() && toplevels.is_empty() && popups.is_empty());
    assert!(of_object.is_empty(), "{of_object:?}");
}
