//! Drag and drop of a seat's programs, on Yuna's side: the thin
//! glue between the seat's rules, which carry a Wayland client's drag (`yuna-seat`), the decisions
//! of the drags between X11 and Wayland, which are `drag_session.rs`'s, the data of a drag on
//! Wayland (`selection/drag.rs`) and the seat's X11 manager, which speaks XDND (`yuna-xwm/src/xdnd.rs`): apart, so
//! that each rule is
//! tested alone. The flow of a drag, each way, is `drag_session.rs`'s.
//!
//! What it feeds the decisions: what a drag is over at each motion of the pointer
//! ([`State::drag_is_over`]), the pointer's release, the manager's events, and
//! the Wayland side's answers. What it carries out: the drag's data on a Wayland target (enter,
//! motion, leave, drop), the manager's commands, events to a Wayland source. It never waits, and keeps nothing once a drag ends.
//!
//! **An X11 program's drag** offers its Wayland targets an [`X11DragSource`]: the MIME types its
//! `XdndEnter` gave, and the action its positions propose, with Copy, which XDND lets any target
//! fall back on. What a target answers or reads is noted in it as the clients are
//! dispatched; at the round's end, the answers go to the decisions, and each read to the manager
//! with its pipe, within the bounds ([`may_transfer`]) that the clipboard's transfers count
//! too. From its release to its source's drop or leave, the pointer is on nothing: the source may
//! still look for its target under it.
//!
//! **A Wayland client's drag** is given by the seat's rules ([`State::start_drag`]), which say what
//! Wayland surface it is over ([`State::carry_out_drag`]). What they ask of Yuna there
//! ([`State::drag_pick`]) tells the decisions the X11 window that it is over instead. The manager is
//! told the drag's
//! latest point once per round at most, so that a burst of motions sends one. The source is
//! told only an action it offered, whatever the X11 target answers ([`offered_action`]).

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};

use smithay::utils::{Logical, Point, SERIAL_COUNTER};
use smithay::wayland::compositor::give_role;
use wayland_server::Resource as _;
use wayland_server::protocol::wl_data_device_manager::DndAction;
use wayland_server::protocol::wl_data_offer;
use wayland_server::protocol::wl_surface::WlSurface;
use yuna_seat::{DragId, Event, On};
use yuna_types::{ClientId, SurfaceId};
use yuna_wayland::ObjectId;

use super::drag_session::{DragKey, Effect, HeldPress, Pick, Pressed, SeatDrags};
use crate::clock::Deadline;
use crate::input::Hit;
use crate::locks::lock;
use crate::selection::{
    DragOffer, DragSource, MimeTypesForX11, drag_devices, is_selection, reader_pipe,
};
use crate::state::{State, client_number};
use yuna_xwm::DragAction;
use yuna_xwm::{Command, ManagerEvent};
use yuna_xwm::{Offered, WaylandReader, may_transfer};

/// The role a drag's icon takes.
pub(crate) const DRAG_ICON_ROLE: &str = "dnd_icon";

/// A drag's icon has another role already: a protocol error.
#[derive(Debug)]
pub(crate) struct IconHasRole;

/// What a drag's action is in `wl_data_device`'s terms.
fn dnd_action(action: DragAction) -> DndAction {
    match action {
        DragAction::None => DndAction::empty(),
        DragAction::Copy => DndAction::Copy,
        DragAction::Move => DndAction::Move,
        DragAction::Ask => DndAction::Ask,
    }
}

/// The action `action` names; the first of [`DragAction`]'s order it holds, were it to hold
/// several.
fn drag_action(action: DndAction) -> DragAction {
    offered_actions(action).next().unwrap_or(DragAction::None)
}

/// The actions `offered` holds, in the order Yuna proposes them to X11.
fn offered_actions(offered: DndAction) -> impl Iterator<Item = DragAction> {
    [DragAction::Copy, DragAction::Move, DragAction::Ask]
        .into_iter()
        .filter(move |&action| offered.contains(dnd_action(action)))
}

/// The action a Wayland source's drag proposes to X11: Copy if it offers it, else Move, else
/// Ask; Copy for a source that offers none, as Wayland reads one older than actions.
fn proposed_action(offered: DndAction) -> DragAction {
    offered_actions(offered).next().unwrap_or(DragAction::Copy)
}

/// The action a Wayland source is told its drag takes on X11, its X11 target's being `target`:
/// that one if the source offers it, else Copy if it offers it, else `proposed`, the one Yuna
/// proposed to X11 for it. An X11 target may answer and perform any action; a source told an
/// action it did not offer could lose its data: told Move, a source that offered Copy alone
/// deletes what it meant to copy.
fn offered_action(offered: &[DragAction], proposed: DragAction, target: DragAction) -> DragAction {
    if target != DragAction::None && offered.contains(&target) {
        target
    } else if offered.contains(&DragAction::Copy) {
        DragAction::Copy
    } else {
        proposed
    }
}

/// An X11 program's drag, as a Wayland target is offered it.
#[derive(Debug)]
pub(crate) struct X11DragSource {
    state: Mutex<X11DragState>,
}

#[derive(Debug)]
struct X11DragState {
    mime_types: Vec<String>,
    actions: DndAction,
    /// The type the target last accepted, among those offered.
    accepted: Option<String>,
    /// The action the target last chose.
    action: DndAction,
    /// The reads asked since the round began, as many as [`may_transfer`] lets.
    reads: Vec<DragRead>,
    finished: bool,
    cancelled: bool,
    /// True once the drag ended: a read is then refused, its pipe closed.
    ended: bool,
}

/// A read of an X11 drag that waits for the round's end: what `client`, of its Wayland target, reads
/// into `pipe`.
#[derive(Debug)]
struct DragRead {
    client: ClientId,
    mime_type: String,
    pipe: OwnedFd,
}

/// What a Wayland target of an X11 drag said since the last round.
struct TargetNews {
    reads: Vec<DragRead>,
    /// Whether it accepted a type and an action, and which.
    answer: (bool, DragAction),
    finished: bool,
    cancelled: bool,
}

impl X11DragSource {
    fn new() -> X11DragSource {
        X11DragSource {
            state: Mutex::new(X11DragState {
                mime_types: Vec::new(),
                actions: DndAction::Copy,
                accepted: None,
                action: DndAction::empty(),
                reads: Vec::new(),
                finished: false,
                cancelled: false,
                ended: false,
            }),
        }
    }

    /// Its source's types, as its `XdndEnter` gave them.
    fn offer(&self, mime_types: Vec<String>) {
        lock(&self.state).mime_types = mime_types;
    }

    /// Its source's action changed: offered with Copy, which XDND lets any target fall back on.
    fn propose(&self, action: DragAction) {
        lock(&self.state).actions = dnd_action(action) | DndAction::Copy;
    }

    /// A new target is entered: it has answered nothing yet.
    fn forget_answer(&self) {
        let mut state = lock(&self.state);
        state.accepted = None;
        state.action = DndAction::empty();
    }

    /// What the target said since the last call; `validated` when its offer is
    /// accepted ([`DragOffer::is_accepted`]).
    fn news(&self, validated: bool) -> TargetNews {
        let mut state = lock(&self.state);
        let accepted = validated && state.accepted.is_some();
        let action = match drag_action(state.action) {
            // An offer older than actions is validated without one: Wayland reads it as a copy.
            DragAction::None => DragAction::Copy,
            action => action,
        };
        TargetNews {
            reads: std::mem::take(&mut state.reads),
            answer: (accepted, action),
            finished: std::mem::take(&mut state.finished),
            cancelled: std::mem::take(&mut state.cancelled),
        }
    }

    /// Whether the target accepted a type, once its offer is `validated`: the drop goes.
    fn accepts(&self, validated: bool) -> bool {
        validated && lock(&self.state).accepted.is_some()
    }

    /// The drag ended: reads are refused from now on, and those waiting are dropped, their
    /// pipes closed, so that their readers see them end.
    fn end(&self) {
        let mut state = lock(&self.state);
        state.ended = true;
        state.reads.clear();
    }

    pub(crate) fn is_alive(&self) -> bool {
        !lock(&self.state).ended
    }

    /// Calls `each` with every MIME type offered, in order.
    pub(crate) fn each_mime_type(&self, each: impl FnMut(&str)) {
        let state = lock(&self.state);
        state.mime_types.iter().map(String::as_str).for_each(each);
    }

    pub(crate) fn offers(&self, mime_type: &str) -> bool {
        lock(&self.state).mime_types.iter().any(|m| m == mime_type)
    }

    pub(crate) fn actions(&self) -> DndAction {
        lock(&self.state).actions
    }

    /// The target accepts `mime_type`, if it is offered, or nothing.
    pub(crate) fn accepted(&self, mime_type: Option<String>) {
        let mut state = lock(&self.state);
        let offered = mime_type.filter(|mime_type| state.mime_types.contains(mime_type));
        state.accepted = offered;
    }

    pub(crate) fn action_chosen(&self, action: DndAction) {
        lock(&self.state).action = action;
    }

    /// `client`'s read waits for the round's end; past what [`may_transfer`] lets wait, or once the
    /// drag ended, its pipe closes at once, and its reader sees it end.
    pub(crate) fn send(&self, mime_type: String, pipe: OwnedFd, client: ClientId) {
        let mut state = lock(&self.state);
        let mut waiting = state.reads.iter().map(|read| read.client);
        if !state.ended && may_transfer(&mut waiting, &client) {
            state.reads.push(DragRead {
                client,
                mime_type,
                pipe,
            });
        }
    }

    pub(crate) fn cancelled(&self) {
        lock(&self.state).cancelled = true;
    }

    pub(crate) fn finished(&self) {
        lock(&self.state).finished = true;
    }
}

/// The seat's drags, and what the glue holds for each.
#[derive(Debug, Default)]
pub(crate) struct Drags {
    sessions: SeatDrags<WlSurface>,
    from_x11: HashMap<DragKey, FromX11>,
    from_wayland: HashMap<u64, FromWayland>,
    /// The next Wayland drag's number: numbers increase and are never reused.
    next_wayland: u64,
    /// The Wayland drag that has the seat's pointer by the seat's rules, or that they are asked for.
    running: Option<u64>,
    /// Where the seat's pointer last was during a drag, and what it was over there.
    last: Option<(Point<f64, Logical>, DragPick)>,
    /// Whether the pointer waits, since the release of an X11 program's drag, for its source to
    /// drop or leave.
    is_source_awaited: bool,
}

impl Drags {
    /// Keeps a new Wayland drag of `source`, which started on `origin`.
    fn add_wayland(&mut self, source: DragSource, origin: &WlSurface) -> u64 {
        let mut first_mime_type = None;
        let mut for_x11 = MimeTypesForX11::default();
        source.each_mime_type(|mime_type| {
            first_mime_type.get_or_insert_with(|| mime_type.to_owned());
            for_x11.add(mime_type);
        });
        let actions = source.actions();
        self.next_wayland += 1;
        let glue = FromWayland {
            source,
            origin: origin.clone(),
            first_mime_type,
            mime_types: for_x11.0,
            offered: offered_actions(actions).collect(),
            action: proposed_action(actions),
            started_on: None,
            icon: None,
            pending: None,
            entered: Vec::new(),
            is_taken: false,
        };
        self.from_wayland.insert(self.next_wayland, glue);
        self.next_wayland
    }

    /// The icon of the drag that the pointer leads, and where its corner is from it.
    pub(crate) fn icon(&self) -> Option<(ObjectId, (f64, f64))> {
        self.running()?.icon.clone()
    }

    /// The content of the icon `surface` moved by `offset`.
    pub(crate) fn move_icon(&mut self, surface: &ObjectId, offset: (f64, f64)) {
        let icons = self.from_wayland.values_mut();
        for (icon, corner) in icons.filter_map(|glue| glue.icon.as_mut()) {
            if icon == surface {
                corner.0 += offset.0;
                corner.1 += offset.1;
            }
        }
    }

    fn running(&self) -> Option<&FromWayland> {
        self.from_wayland.get(&self.running?)
    }
}

/// What a drag is over at a place of the pointer's: among the seat's layout windows shown there,
/// never an X11 menu, tooltip or drag icon.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DragPick {
    pick: Pick<WlSurface>,
    /// The origin of the Wayland surface, if it is over one.
    origin: Option<Point<f64, Logical>>,
}

impl DragPick {
    /// The Wayland surface, and its origin.
    pub(crate) fn wayland(&self) -> Option<(WlSurface, Point<f64, Logical>)> {
        match &self.pick {
            Pick::Wayland(surface) => Some((surface.clone(), self.origin?)),
            Pick::X11 { .. } | Pick::Nothing => None,
        }
    }
}

/// A Wayland drag's latest point for an Xwayland's manager: the X11 window it is over and the
/// root point, or none.
#[derive(Debug, Clone, Copy)]
struct Pending {
    server: u64,
    over: Option<(u32, (i16, i16))>,
}

/// What the glue holds for an X11 program's drag.
#[derive(Debug)]
struct FromX11 {
    source: Arc<X11DragSource>,
    /// The offer given to the Wayland target entered.
    offer: Option<DragOffer>,
    /// The Wayland target that the drag is over, while its client reads nothing and is owed where the
    /// drag is: that it entered, when it was given no offer yet, or that it moved.
    owed: Option<WlSurface>,
}

/// What the glue holds for a Wayland client's drag.
#[derive(Debug)]
struct FromWayland {
    source: DragSource,
    /// The surface it started on.
    origin: WlSurface,
    /// Its MIME types as X11 is offered them, and the first it offers, which an X11 target's
    /// acceptance names.
    mime_types: Vec<String>,
    first_mime_type: Option<String>,
    /// The actions its source offers, and the one proposed to X11 ([`proposed_action`]).
    offered: Vec<DragAction>,
    action: DragAction,
    /// The Xwayland whose manager was told of it.
    started_on: Option<u64>,
    /// The surface drawn at the pointer for it, if its program gave one, and where its top-left corner
    /// is from the pointer, in logical units.
    icon: Option<(ObjectId, (f64, f64))>,
    /// The latest point to tell.
    pending: Option<Pending>,
    /// What it entered and was not told to leave yet: the surface that it is over, and those whose
    /// programs read nothing since it left them, one for each program at most.
    entered: Vec<Entered>,
    /// Whether it was dropped on a target that takes it.
    is_taken: bool,
}

/// A Wayland surface that a Wayland client's drag entered.
#[derive(Debug)]
struct Entered {
    client: ClientId,
    surface: SurfaceId,
    target: WlSurface,
    /// What its client was given: none for one that is not told of the drag.
    offer: Option<DragOffer>,
}

impl Entered {
    /// The drag leaves it: its offer is withdrawn, unless the drag was dropped there and taken.
    fn leave(self) {
        if let Some(offer) = self.offer {
            offer.tell_leave(&self.target);
            offer.withdraw();
        }
    }
}

impl FromWayland {
    /// What it entered of `client`.
    fn entered_of(&mut self, client: ClientId) -> Option<&mut Entered> {
        self.entered.iter_mut().find(|it| it.client == client)
    }

    /// What it entered of `on`, which it is over: none until its program is told, which waits while that
    /// one reads nothing.
    fn entered_on(&self, on: On) -> Option<&Entered> {
        let mut entered = self.entered.iter();
        entered.find(|it| it.client == on.client && it.surface == on.surface)
    }

    /// Whether the drag is over each surface that it entered: `over`, a program's, or none of them.
    fn set_over(&self, over: Option<(ClientId, SurfaceId)>) {
        let told = |it: &Entered| over == Some((it.client, it.surface));
        // The one left first: the source is told last of the one that the drag is over.
        for is_over in [false, true] {
            let those = self.entered.iter().filter(|it| told(it) == is_over);
            for offer in those.filter_map(|it| it.offer.as_ref()) {
                offer.set_over(is_over);
            }
        }
    }
}

impl State {
    /// A client of the seat starts a drag of `source` from `origin`, naming the press of `serial`. The
    /// seat's rules give it the pointer until the button is released, or refuse it, which its source
    /// is told. Its icon shows at the pointer in the captures that ask it (`at_pointer.rs`).
    pub(crate) fn start_drag(
        &mut self,
        source: DragSource,
        origin: &WlSurface,
        icon: Option<&WlSurface>,
        serial: u32,
    ) -> Result<(), IconHasRole> {
        let has_data = matches!(source, DragSource::Client(_));
        let drags = &mut self.x11.drags;
        let running = drags.running;
        let drag = drags.add_wayland(source, origin);
        drags.running = Some(drag);
        if !self.ask_drag(DragId(drag), origin, serial) {
            tracing::debug!("a drag is refused: its client holds no button of its serial");
            self.x11.drags.running = running;
            if let Some(refused) = self.x11.drags.from_wayland.remove(&drag) {
                self.refuse_drag_source(&refused.source);
            }
            return Ok(());
        }
        // What was over the last drag is no news of this one.
        self.x11.drags.last = None;
        let effects = self.x11.drags.sessions.wayland_started(drag, has_data);
        self.apply_drag_effects(effects);
        self.deliver();
        let Some(icon) = icon else {
            return Ok(());
        };
        if give_role(icon, DRAG_ICON_ROLE).is_err() {
            return Err(IconHasRole);
        }
        if let Some(glue) = self.x11.drags.from_wayland.get_mut(&drag) {
            glue.icon = Some((ObjectId::from_raw(icon.id()), (0.0, 0.0)));
        }
        Ok(())
    }

    /// Tells `source` that its drag is refused, unless it serves already, for another drag or as a
    /// selection: that one goes on.
    fn refuse_drag_source(&self, source: &DragSource) {
        let mut drags = self.x11.drags.from_wayland.values();
        if let DragSource::Client(asked) = source
            && !is_selection(self, asked)
            && !drags.any(|glue| matches!(&glue.source, DragSource::Client(it) if it == asked))
        {
            source.cancelled();
        }
    }

    /// What a drag is over at `location` on the seat: nothing while the session is locked, whose
    /// locker is given nothing of a program behind it.
    pub(crate) fn drag_pick(&self, location: Point<f64, Logical>) -> DragPick {
        let is_locked = self.is_locked();
        match (!is_locked)
            .then(|| self.hit_test(location, false))
            .flatten()
        {
            None => DragPick {
                pick: Pick::Nothing,
                origin: None,
            },
            Some(Hit {
                x11: Some(x11),
                origin,
                ..
            }) => {
                let point =
                    self.x11
                        .root_point_in(&x11, (location.x, location.y), (origin.x, origin.y));
                let pick = Pick::X11 {
                    server: x11.server,
                    window: x11.window,
                    point,
                };
                DragPick { pick, origin: None }
            }
            Some(Hit {
                surface,
                origin,
                x11: None,
            }) => DragPick {
                pick: Pick::Wayland(surface),
                origin: Some(origin),
            },
        }
    }

    /// The seat's pointer is at `location`, where a drag is over `pick`: its decisions are told, if
    /// that is news.
    pub(crate) fn drag_is_over(&mut self, location: Point<f64, Logical>, pick: DragPick) {
        let drags = &mut self.x11.drags;
        let is_news = |(at, over): &(_, DragPick)| *at != location || *over != pick;
        if drags.sessions.follows_motion() && drags.last.as_ref().is_none_or(is_news) {
            let effects = drags.sessions.moved(pick.pick.clone());
            drags.last = Some((location, pick));
            self.apply_drag_effects(effects);
        }
        // After an X11 window that it leaves, whose answer no longer counts.
        self.wayland_drag_is_over();
    }

    /// The Wayland drag that has the pointer, if any, is over what the seat's rules say: what the
    /// programs that it left without their knowing answer no longer reaches its source.
    fn wayland_drag_is_over(&self) {
        let rules = self.seat().and_then(|data| data.rules.as_ref());
        let Some((glue, rules)) = self.x11.drags.running().zip(rules) else {
            return;
        };
        if rules.seat().drag().is_some() {
            let over = rules.seat().drag_over();
            glue.set_over(over.map(|on| (on.client, on.surface)));
        }
    }

    /// The seat's pointer moves to `location`: an X11 program's drag is told what it is over. The
    /// seat's rules ask it for a Wayland client's.
    pub(crate) fn x11_drag_moves(&mut self, location: Point<f64, Logical>) {
        let drags = &self.x11.drags;
        if drags.running.is_none() && drags.sessions.follows_motion() {
            let pick = self.drag_pick(location);
            self.drag_is_over(location, pick);
        }
    }

    /// The seat's pointer looks again at what is under it: so does an X11 program's drag.
    pub(crate) fn x11_drag_looks_again(&mut self) {
        if let Some(place) = self.pointer_place() {
            self.x11_drag_moves(place);
        }
    }

    /// Whether the pointer waits for the source of an X11 program's drag, which may still look for
    /// its target under it.
    pub(crate) fn awaits_x11_source(&self) -> bool {
        self.x11.drags.sessions.awaits_x11_source()
    }

    /// Whether the Wayland drag that has the pointer has something for a target: one that offers no
    /// type yet does not.
    pub(crate) fn drag_has_data(&self) -> bool {
        let source = self.x11.drags.running().map(|glue| &glue.source);
        source.is_some_and(|source| {
            let mut has_data = matches!(source, DragSource::Local(_));
            source.each_mime_type(|_| has_data = true);
            has_data
        })
    }

    /// Whether a drag that `client` started has the pointer.
    pub(crate) fn drag_is_of(&self, client: ClientId) -> bool {
        let running = self.x11.drags.running();
        running.is_some_and(|glue| client_number(&glue.origin) == Some(client.0))
    }

    /// Ends the drag that has the seat's pointer, if any, without a drop.
    pub(crate) fn cancel_drag(&mut self) {
        self.with_seat(|input, space, stamps, out| {
            if let Some(drag) = input.seat().drag() {
                input
                    .seat_mut()
                    .cancel_drag(drag, stamps.next(), space, out);
            }
        });
    }

    /// Carries out an event of a Wayland client's drag, on the client that it is over and on its
    /// source.
    pub(crate) fn carry_out_drag(&mut self, event: &Event) {
        match event {
            Event::DragEnter {
                drag,
                client,
                surface,
                serial,
                at,
            } => {
                let target = self.surface_named(*surface);
                let glue = self.x11.drags.from_wayland.get(&drag.0);
                let Some((target, source)) = target.zip(glue.map(|glue| glue.source.clone()))
                else {
                    return;
                };
                let offer = self.drag_enters(&source, &target, (at.x, at.y), *serial);
                if let Some(glue) = self.x11.drags.from_wayland.get_mut(&drag.0) {
                    glue.entered.push(Entered {
                        client: *client,
                        surface: *surface,
                        target,
                        offer,
                    });
                }
                // An offer on each device, of some kilobytes each: written without waiting for a burst.
                self.write_to(*client);
            }
            Event::DragMotion {
                drag,
                client,
                time,
                at,
            } => {
                let glue = self.x11.drags.from_wayland.get_mut(&drag.0);
                let Some(entered) = glue.and_then(|glue| glue.entered_of(*client)) else {
                    return;
                };
                let millis = time.as_millis() as u32;
                if let Some(offer) = &mut entered.offer {
                    offer.tell_motion(&entered.target, (at.x, at.y), millis);
                }
            }
            Event::DragDrop { drag, client, .. } => {
                let Some(glue) = self.x11.drags.from_wayland.get_mut(&drag.0) else {
                    return;
                };
                let entered = glue.entered_of(*client);
                let Some((target, offer)) =
                    entered.and_then(|it| Some((&it.target, it.offer.as_ref()?)))
                else {
                    return;
                };
                offer.tell_drop(target);
                if offer.is_accepted() {
                    offer.mark_dropped();
                    glue.source.dropped();
                    glue.is_taken = true;
                }
            }
            Event::DragLeave {
                drag,
                client,
                surface,
            } => {
                let glue = self.x11.drags.from_wayland.get_mut(&drag.0);
                let is_that = |it: &mut Entered| it.client == *client && it.surface == *surface;
                let left = glue.and_then(|glue| glue.entered.extract_if(.., is_that).next());
                if let Some(left) = left {
                    left.leave();
                }
            }
            Event::DragEnded { drag, released } => {
                let drags = &mut self.x11.drags;
                drags.running.take_if(|running| *running == drag.0);
                let glue = drags.from_wayland.get(&drag.0);
                let is_taken = glue.is_some_and(|glue| glue.is_taken);
                let effects = if *released {
                    drags.sessions.wayland_dropped(drag.0, is_taken)
                } else {
                    drags.sessions.wayland_cancelled(drag.0)
                };
                self.apply_drag_effects(effects);
            }
            _ => {}
        }
    }

    /// The seat's pointer holds no button any more: an X11 program's drag waits for its source
    /// until the deadline armed here.
    pub(crate) fn drag_released(&mut self) {
        let now = self.clock.now();
        let drags = &mut self.x11.drags;
        if drags.sessions.is_empty() {
            return;
        }
        drags.sessions.released(now);
        drags.is_source_awaited = drags.sessions.awaits_x11_source();
        self.arm_drags_deadline();
    }

    /// What a program does with the seat's press of `button`, as far as Yuna knows; none when the
    /// pointer does not hold `button` on a window, or when no drag can start: from a Wayland client
    /// without a data device.
    pub(crate) fn held_press(&self, button: u32) -> Option<HeldPress> {
        let rules = self.seat()?.rules.as_ref()?.seat();
        if !rules.buttons().any(|held| held == button) {
            return None;
        }
        let drags = &self.x11.drags;
        let running = drags.running();
        let surface = match running {
            Some(glue) => glue.origin.clone(),
            None => self.pointer_surface()?,
        };
        if self.x11_window_of_surface(&surface).is_none() {
            drag_devices(self, &surface).next()?;
        }
        let not_accepted = running
            .filter(|glue| glue.source.is_alive())
            .zip(rules.drag_over())
            .is_some_and(|(glue, on)| self.may_still_accept(glue, on));
        Some(if not_accepted {
            HeldPress::Unsettled
        } else {
            drags.sessions.held_press()
        })
    }

    /// Whether the surface under a Wayland client's drag may accept it later: its program did not yet, or
    /// is still to be told of it and must answer, as from version 3 (`State::drag_enters`).
    fn may_still_accept(&self, glue: &FromWayland, on: On) -> bool {
        if let Some(entered) = glue.entered_on(on) {
            let offer = entered.offer.as_ref();
            return offer.is_some_and(|offer| offer.offers_something() && !offer.is_accepted());
        }
        let target = self.surface_named(on.surface);
        let must_answer = |target| {
            let mut devices = drag_devices(self, &target);
            devices.any(|it| it.version() >= wl_data_offer::REQ_SET_ACTIONS_SINCE)
        };
        matches!(glue.source, DragSource::Client(_)) && target.is_some_and(must_answer)
    }

    /// The X11 window the seat's pointer holds a button on, if it holds one on an X11 window: the
    /// surface that the press keeps it on, paired with a window of an Xwayland.
    fn pressed_x11(&self) -> Option<Pressed> {
        self.seat()?.rules.as_ref()?.seat().buttons().next()?;
        let surface = self.pointer_surface()?;
        let (server, window) = self.x11_window_of_surface(&surface)?;
        let client = self.x11.servers.get(&server)?.windows.get(&window)?.client;
        Some(Pressed { server, client })
    }

    /// What Xwayland `server`'s manager posted of a drag.
    pub(super) fn x11_drag_event(&mut self, server: u64, event: ManagerEvent) {
        if !self.x11.servers.contains_key(&server) {
            return;
        }
        let effects = match event {
            ManagerEvent::X11DragOffered { drag, client } => {
                self.x11_drag_offered(server, drag, client)
            }
            ManagerEvent::X11DragEntered {
                drag,
                mime_types,
                action,
            } => {
                let key = DragKey::FromX11 { server, drag };
                if let Some(glue) = self.x11.drags.from_x11.get(&key) {
                    glue.source.propose(action);
                    glue.source.offer(mime_types);
                }
                self.x11.drags.sessions.x11_entered(server, drag)
            }
            ManagerEvent::X11DragLeft(drag) => self.x11.drags.sessions.x11_left(server, drag),
            ManagerEvent::X11DragDropped(drag) => {
                let key = DragKey::FromX11 { server, drag };
                let validated = self.x11.drags.from_x11.get(&key).is_some_and(|glue| {
                    let validated = glue.offer.as_ref().is_some_and(DragOffer::is_accepted);
                    glue.source.accepts(validated)
                });
                self.x11.drags.sessions.x11_dropped(server, drag, validated)
            }
            ManagerEvent::X11DragAction { drag, action } => {
                let key = DragKey::FromX11 { server, drag };
                if let Some(glue) = self.x11.drags.from_x11.get(&key) {
                    glue.source.propose(action);
                }
                Vec::new()
            }
            ManagerEvent::X11DragEnded(drag) => self.x11.drags.sessions.x11_ended(server, drag),
            ManagerEvent::DragProxyMapped(drag) => {
                self.x11.drags.sessions.proxy_mapped(server, drag)
            }
            ManagerEvent::DragProxyUnmapped(drag) => {
                self.x11.drags.sessions.proxy_unmapped(server, drag)
            }
            ManagerEvent::WaylandDragStatus {
                drag,
                accepted,
                action,
            } => self
                .x11
                .drags
                .sessions
                .wayland_status(server, drag, accepted, action),
            ManagerEvent::ReadWaylandDrag {
                drag,
                mime_type,
                transfer,
            } => {
                let source = self.read_wayland_drag(drag, &mime_type);
                self.x11
                    .send(server, Command::WaylandData { transfer, source });
                Vec::new()
            }
            ManagerEvent::WaylandDragEnded { drag, performed } => self
                .x11
                .drags
                .sessions
                .wayland_ended(server, drag, performed),
            _ => Vec::new(),
        };
        self.apply_drag_effects(effects);
    }

    /// An X11 client of Xwayland `server` took `XdndSelection`, its `drag`-th taking: a drag
    /// starts if the seat's pointer holds a button on a window of that client.
    fn x11_drag_offered(&mut self, server: u64, drag: u64, client: u32) -> Vec<Effect<WlSurface>> {
        let pressed = self.pressed_x11();
        let Some(location) = self.pointer_place() else {
            return Vec::new();
        };
        let over = self.drag_pick(location);
        let pick = over.pick.clone();
        let drags = &mut self.x11.drags;
        let offered = drags
            .sessions
            .x11_offered(server, drag, client, pressed, pick);
        let Some(effects) = offered else {
            return Vec::new();
        };
        drags.last = Some((location, over));
        self.x11.drags.from_x11.insert(
            DragKey::FromX11 { server, drag },
            FromX11 {
                source: Arc::new(X11DragSource::new()),
                offer: None,
                owed: None,
            },
        );
        effects
    }

    /// The read end of a pipe Wayland drag `drag`'s source writes `mime_type` into, for its X11
    /// target; none when the drag or its source is gone, or it lacks the type.
    fn read_wayland_drag(&self, drag: u64, mime_type: &str) -> Option<OwnedFd> {
        let glue = self.x11.drags.from_wayland.get(&drag)?;
        if !glue.source.is_alive() || !glue.source.offers(mime_type) {
            return None;
        }
        let (read, write) = reader_pipe()?;
        glue.source.send(mime_type.to_owned(), write, None);
        Some(read)
    }

    /// At the round's end: what the Wayland targets of X11 drags answered and asked goes to the
    /// decisions and the managers, and each Wayland drag's latest point to its manager.
    pub(super) fn x11_drag_commands(&mut self) {
        let keys: Vec<DragKey> = self.x11.drags.from_x11.keys().copied().collect();
        for key in keys {
            let Some(glue) = self.x11.drags.from_x11.get(&key) else {
                continue;
            };
            let validated = glue.offer.as_ref().is_some_and(DragOffer::is_accepted);
            let news = glue.source.news(validated);
            for read in news.reads {
                self.x11_send_drag(key, read);
            }
            let drags = &mut self.x11.drags.sessions;
            let (accepted, action) = news.answer;
            let mut effects = drags.target_answered(key, accepted, action);
            if news.finished {
                effects.extend(drags.target_finished(key, action));
            } else if news.cancelled {
                effects.extend(drags.target_cancelled(key));
            }
            self.apply_drag_effects(effects);
        }
        let pending: Vec<u64> = self
            .x11
            .drags
            .from_wayland
            .iter()
            .filter(|(_, glue)| glue.pending.is_some())
            .map(|(&drag, _)| drag)
            .collect();
        for drag in pending {
            self.flush_drag_point(drag);
        }
    }

    /// `client` left: the Wayland drags forget what they entered of it. The seat's rules tell nothing of
    /// one that read nothing until its end.
    pub(crate) fn client_leaves_drags(&mut self, client: ClientId) {
        for glue in self.x11.drags.from_wayland.values_mut() {
            for left in glue.entered.extract_if(.., |it| it.client == client) {
                left.leave();
            }
        }
    }

    /// At the round's end: tells the sources of Wayland drags what their targets answer now. One whose
    /// client reads nothing is told once it reads again, at the drop or at the end: however long that
    /// lasts, one answer waits for it.
    pub(crate) fn tell_drag_sources(&self) {
        for glue in self.x11.drags.from_wayland.values() {
            debug_assert!(
                glue.entered.iter().all(|it| self.serves(it.client)),
                "a client that left is forgotten"
            );
            let client = glue.source.client();
            if !client.is_some_and(|number| self.serving.stuck.has(number)) {
                glue.source.tell_answers();
            }
        }
    }

    /// At the round's end: ends the Wayland drags whose source was destroyed, by its client or with
    /// it, which tells nothing: they are found here.
    pub(crate) fn end_drags_without_source(&mut self) {
        let drags = self.x11.drags.from_wayland.iter();
        let gone: Vec<u64> = drags
            .filter(|(_, glue)| !glue.source.is_alive())
            .map(|(&drag, _)| drag)
            .collect();
        for drag in gone {
            if self.x11.drags.running == Some(drag) {
                self.cancel_drag();
            }
            let effects = self.x11.drags.sessions.wayland_source_gone(drag);
            self.apply_drag_effects(effects);
        }
    }

    /// A Wayland target reads X11 drag `key`, as `read` says: its pipe goes to its manager, unless
    /// its Xwayland is gone or too many run already ([`may_transfer`]); then it closes, and the
    /// reader sees it end.
    fn x11_send_drag(&mut self, key: DragKey, read: DragRead) {
        let DragKey::FromX11 { server, drag } = key else {
            return;
        };
        let Some(record) = self.x11.servers.get_mut(&server) else {
            return;
        };
        let running = record.transfers_to_wayland.iter().copied();
        if !may_transfer(running, &Some(read.client)) {
            tracing::debug!(
                seat = record.seat.0,
                "a Wayland target's read of an X11 drag is refused: too many transfers run"
            );
            return;
        }
        record.transfers_to_wayland.push(Some(read.client));
        self.x11.send(
            server,
            Command::SendX11Drag {
                drag,
                mime_type: read.mime_type,
                reader: Box::new(WaylandReader::of_client(read.client, read.pipe)),
            },
        );
    }

    /// Tells Wayland drag `drag`'s manager its latest point, if one waits: its MIME types first,
    /// the first time.
    fn flush_drag_point(&mut self, drag: u64) {
        let Some(glue) = self.x11.drags.from_wayland.get_mut(&drag) else {
            return;
        };
        let Some(Pending { server, over }) = glue.pending.take() else {
            return;
        };
        if glue.started_on != Some(server) {
            // Leaving an X11 window its manager never heard of says nothing.
            if over.is_none() {
                return;
            }
            glue.started_on = Some(server);
            let start = Command::StartWaylandDrag {
                drag,
                offered: Box::new(Offered {
                    client: glue.source.client().map(ClientId),
                    mime_types: glue.mime_types.clone(),
                }),
                action: glue.action,
            };
            self.x11.send(server, start);
        }
        self.x11
            .send(server, Command::WaylandDragOver { drag, over });
    }

    /// Carries out `effects`, decided for the seat's drags, in order; then arms the clock for the first
    /// drag that waits on it. Once no source is awaited, the pointer goes to what is under it.
    fn apply_drag_effects(&mut self, effects: Vec<Effect<WlSurface>>) {
        for effect in effects {
            self.apply_drag_effect(effect);
        }
        self.arm_drags_deadline();
        let drags = &mut self.x11.drags;
        if drags.sessions.is_empty() {
            drags.last = None;
        }
        if drags.is_source_awaited && !drags.sessions.awaits_x11_source() {
            drags.is_source_awaited = false;
            self.look_again();
        }
    }

    fn apply_drag_effect(&mut self, effect: Effect<WlSurface>) {
        match effect {
            Effect::ShowProxy {
                server,
                drag,
                shown,
            } => self
                .x11
                .send(server, Command::ShowDragProxy { drag, shown }),
            Effect::Answer {
                server,
                drag,
                accepted,
                action,
            } => self.x11.send(
                server,
                Command::AnswerX11Drag {
                    drag,
                    accepted,
                    action,
                },
            ),
            Effect::Finish {
                server,
                drag,
                accepted,
                action,
            } => self.x11.send(
                server,
                Command::FinishX11Drag {
                    drag,
                    accepted,
                    action,
                },
            ),
            Effect::Forget { server, drag } => {
                self.x11.send(server, Command::ForgetX11Drag(drag));
            }
            Effect::Enter { key, target } => self.enter_drag_target(key, &target),
            Effect::Motion { key, target } => self.move_over_drag_target(key, &target),
            Effect::Leave { key, target } => self.leave_drag_target(key, &target),
            Effect::Drop { key, target } => self.drop_on_drag_target(key, &target),
            Effect::RepeatMotion => {
                if let Some(place) = self.pointer_place() {
                    self.move_pointer(place);
                }
            }
            Effect::Over { drag, server, over } => {
                if let Some(glue) = self.x11.drags.from_wayland.get_mut(&drag) {
                    glue.pending = Some(Pending { server, over });
                }
            }
            Effect::DropOnX11 { drag, server } => {
                self.flush_drag_point(drag);
                self.x11.send(server, Command::DropWaylandDrag(drag));
            }
            Effect::CancelX11 { drag, server } => {
                if let Some(glue) = self.x11.drags.from_wayland.get_mut(&drag) {
                    glue.pending = None;
                    if glue.started_on.take() == Some(server) {
                        self.x11.send(server, Command::CancelWaylandDrag(drag));
                    }
                }
            }
            Effect::Status {
                drag,
                accepted,
                action,
            } => self.tell_wayland_source(drag, accepted, action),
            Effect::Cancel { drag } => {
                if let Some(glue) = self.x11.drags.from_wayland.get(&drag) {
                    glue.source.cancelled();
                }
            }
            Effect::Performed { drag, action } => {
                if let Some(glue) = self.x11.drags.from_wayland.get(&drag) {
                    let action = offered_action(&glue.offered, glue.action, action);
                    glue.source.action_chosen(dnd_action(action));
                    glue.source.dropped();
                    glue.source.finished();
                }
            }
            Effect::Ended(key) => self.forget_drag(key),
        }
    }

    /// The X11 target's answer to Wayland drag `drag` goes to its source: `target` names the
    /// first type it offers, or none, and `action` the target's, if the source offers it
    /// ([`offered_action`]).
    fn tell_wayland_source(&self, drag: u64, accepted: bool, action: DragAction) {
        let Some(glue) = self.x11.drags.from_wayland.get(&drag) else {
            return;
        };
        let mime_type = glue.first_mime_type.clone().filter(|_| accepted);
        glue.source.accepted(mime_type);
        let action = if accepted {
            offered_action(&glue.offered, glue.action, action)
        } else {
            DragAction::None
        };
        glue.source.action_chosen(dnd_action(action));
    }

    /// The glue forgets drag `key`, ended: an X11 drag's offer refuses reads from now on, and a
    /// Wayland drag that still had the pointer loses it.
    fn forget_drag(&mut self, key: DragKey) {
        match key {
            DragKey::FromX11 { .. } => {
                if let Some(glue) = self.x11.drags.from_x11.remove(&key) {
                    glue.source.end();
                }
            }
            DragKey::FromWayland(drag) => {
                let running = &mut self.x11.drags.running;
                if running.take_if(|running| *running == drag).is_some() {
                    self.cancel_drag();
                }
                // Those that read nothing are told here that it left: this once for a drag.
                let glue = self.x11.drags.from_wayland.remove(&drag);
                for entered in glue.into_iter().flat_map(|glue| glue.entered) {
                    entered.leave();
                }
            }
        }
    }

    /// Where the drag is in the surface `target`: the pointer's last place less the origin of the
    /// surface under it then.
    fn drag_point_in_target(&self) -> (f64, f64) {
        let point = self.x11.drags.last.as_ref().map(|(location, over)| {
            let origin = over.origin.unwrap_or_default();
            *location - origin
        });
        point.map_or((0.0, 0.0), |point| (point.x, point.y))
    }

    fn enter_drag_target(&mut self, key: DragKey, target: &WlSurface) {
        let Some(source) = self.x11.drags.from_x11.get(&key).map(|g| g.source.clone()) else {
            return;
        };
        source.forget_answer();
        if self.is_drag_owed(key, target) {
            return;
        }
        let point = self.drag_point_in_target();
        let serial = SERIAL_COUNTER.next_serial();
        let offer = self.drag_enters(&DragSource::X11(source), target, point, serial.into());
        if let Some(glue) = self.x11.drags.from_x11.get_mut(&key) {
            glue.offer = offer;
        }
        if let Some(client) = client_number(target) {
            self.write_to(ClientId(client));
        }
    }

    /// Whether `target`, which X11 drag `key` enters or moves over, is told so later, for its client
    /// reads nothing: however long that lasts, one state waits for it, not every motion.
    fn is_drag_owed(&mut self, key: DragKey, target: &WlSurface) -> bool {
        let stuck = &self.serving.stuck;
        let is_owed = client_number(target).is_some_and(|number| stuck.has(number));
        if is_owed && let Some(glue) = self.x11.drags.from_x11.get_mut(&key) {
            glue.owed = Some(target.clone());
        }
        is_owed
    }

    /// Client `number` reads again: it is told where the X11 drag over it is.
    pub(crate) fn x11_drag_catches_up(&mut self, number: u64) {
        let is_its = |target: &mut WlSurface| client_number(target) == Some(number);
        let drags = self.x11.drags.from_x11.iter_mut();
        let owed = drags.filter_map(|(key, glue)| Some((*key, glue.owed.take_if(is_its)?)));
        for (key, target) in owed.collect::<Vec<_>>() {
            self.tell_owed_drag(key, &target);
        }
    }

    /// Tells `target` what it is owed of X11 drag `key`.
    fn tell_owed_drag(&mut self, key: DragKey, target: &WlSurface) {
        let glue = self.x11.drags.from_x11.get(&key);
        if glue.is_some_and(|glue| glue.offer.is_some()) {
            self.move_over_drag_target(key, target);
        } else {
            self.enter_drag_target(key, target);
        }
    }

    fn move_over_drag_target(&mut self, key: DragKey, target: &WlSurface) {
        if !self.is_drag_owed(key, target) {
            self.tell_drag_motion(key, target);
            self.write_a_burst();
        }
    }

    fn tell_drag_motion(&mut self, key: DragKey, target: &WlSurface) {
        let mut offer = self.take_drag_offer(key);
        let point = self.drag_point_in_target();
        let time = self.input_time();
        if let Some(offer) = &mut offer {
            offer.tell_motion(target, point, time.millis());
        }
        if let Some(glue) = self.x11.drags.from_x11.get_mut(&key) {
            glue.offer = offer;
        }
    }

    /// The offer X11 drag `key` gave the target entered, if any, taken out.
    fn take_drag_offer(&mut self, key: DragKey) -> Option<DragOffer> {
        self.x11.drags.from_x11.get_mut(&key)?.offer.take()
    }

    /// Leaves `target`, its offer withdrawn.
    fn leave_drag_target(&mut self, key: DragKey, target: &WlSurface) {
        if let Some(offer) = self.take_drag_offer(key) {
            offer.tell_leave(target);
            offer.withdraw();
        }
        if let Some(glue) = self.x11.drags.from_x11.get_mut(&key) {
            glue.owed = None;
            glue.source.forget_answer();
        }
    }

    /// Drops on `target`, its offer marked dropped, then leaves it: the target reads, then finishes.
    fn drop_on_drag_target(&mut self, key: DragKey, target: &WlSurface) {
        let glue = self.x11.drags.from_x11.get_mut(&key);
        if glue.is_some_and(|glue| glue.owed.take().is_some()) {
            // Where it is dropped.
            self.tell_drag_motion(key, target);
        }
        if let Some(offer) = self.take_drag_offer(key) {
            offer.tell_drop(target);
            offer.mark_dropped();
            offer.tell_leave(target);
        }
    }

    /// When the first drag released waits on Yuna's clock no more.
    fn arm_drags_deadline(&mut self) {
        let next = self.x11.drags.sessions.next_deadline();
        self.clock.disarm(Deadline::Drags);
        if let Some(at) = next {
            self.clock.arm(Deadline::Drags, at);
        }
    }

    /// The clock reached the first drag's deadline: those overdue end.
    pub(crate) fn drags_due(&mut self) {
        let effects = self.x11.drags.sessions.timed_out(self.clock.now());
        self.apply_drag_effects(effects);
    }

    /// Xwayland `server` is gone: its drags end.
    pub(super) fn x11_drags_gone(&mut self, server: u64) {
        let effects = self.x11.drags.sessions.x11_gone(server);
        self.apply_drag_effects(effects);
    }

    /// The session locks: the X11 programs' drags end, whose source the pointer waits for. The X11
    /// program may hold X11's pointer still, by a grab of its own; the seat's goes to the locker.
    pub(crate) fn x11_drags_end(&mut self) {
        let effects = self.x11.drags.sessions.end_awaiting_x11_source();
        self.apply_drag_effects(effects);
    }

    /// The seat closes: its drags end, refused.
    pub(crate) fn drags_seat_closed(&mut self) {
        let effects = self.x11.drags.sessions.close();
        self.apply_drag_effects(effects);
    }
}

#[cfg(test)]
mod tests {
    use yuna_xwm::MAX_X11_TRANSFERS_PER_CLIENT;

    use super::*;

    /// The Wayland client that reads.
    const READER: ClientId = ClientId(1);

    /// R13: a Wayland drag proposes Copy if offered, else Move, else Ask; Copy with none.
    #[test]
    fn a_wayland_drag_proposes_copy_first() {
        assert_eq!(
            proposed_action(DndAction::Move | DndAction::Copy),
            DragAction::Copy
        );
        assert_eq!(
            proposed_action(DndAction::Ask | DndAction::Move),
            DragAction::Move
        );
        assert_eq!(proposed_action(DndAction::Ask), DragAction::Ask);
        assert_eq!(proposed_action(DndAction::empty()), DragAction::Copy);
    }

    /// A Wayland source is told the X11 target's action only if it offers it; else Copy if it
    /// offers it; else the action proposed for it. Never an action it did not offer.
    #[test]
    fn a_wayland_source_is_told_only_an_action_it_offered() {
        use DragAction::{Ask, Copy, Move};
        assert_eq!(offered_action(&[Copy], Copy, Move), Copy, "Copy alone");
        assert_eq!(offered_action(&[Copy, Move], Copy, Move), Move);
        assert_eq!(offered_action(&[Move, Copy], Copy, Ask), Copy);
        assert_eq!(offered_action(&[Move], Move, Copy), Move, "Move alone");
        assert_eq!(offered_action(&[Ask], Ask, Move), Ask, "Ask alone");
        assert_eq!(
            offered_action(&[Copy], Copy, DragAction::None),
            Copy,
            "no action named"
        );
        assert_eq!(
            offered_action(&[], Copy, Move),
            Copy,
            "a source older than actions"
        );
    }

    /// An X11 drag's offer proposes its source's action with Copy, and a target's answer counts
    /// only once its offer is accepted and the type was offered.
    #[test]
    fn an_x11_drags_offer_proposes_its_action_with_copy() {
        let source = X11DragSource::new();
        assert_eq!(source.actions(), DndAction::Copy);
        source.propose(DragAction::Move);
        assert_eq!(source.actions(), DndAction::Move | DndAction::Copy);
        source.offer(vec!["text/plain".to_owned()]);
        source.accepted(Some("image/png".to_owned()));
        assert!(!source.accepts(true), "a type not offered");
        source.accepted(Some("text/plain".to_owned()));
        assert!(!source.accepts(false), "not validated");
        assert!(source.accepts(true));
        source.action_chosen(DndAction::Move);
        assert_eq!(source.news(true).answer, (true, DragAction::Move));
        source.end();
        assert!(!source.is_alive(), "ended, it is read no more");
    }

    /// M2: the reads waiting when the drag ends are dropped, their pipes closed: their readers
    /// see them end; a read asked after the end is closed at once.
    #[test]
    fn an_ended_x11_drag_closes_the_pipes_of_its_waiting_reads() {
        let source = X11DragSource::new();
        let Some((read, write)) = reader_pipe() else {
            panic!("a pipe");
        };
        source.send("text/plain".to_owned(), write, READER);
        source.end();
        let mut byte = [0; 1];
        assert_eq!(
            rustix::io::read(&read, &mut byte),
            Ok(0),
            "the reader sees its pipe end"
        );
        let Some((late_read, late_write)) = reader_pipe() else {
            panic!("a pipe");
        };
        source.send("text/plain".to_owned(), late_write, READER);
        assert_eq!(
            rustix::io::read(&late_read, &mut byte),
            Ok(0),
            "a read after the end is closed at once"
        );
        assert!(source.news(false).reads.is_empty());
    }

    /// R20: reads wait for the round's end, [`MAX_X11_TRANSFERS_PER_CLIENT`] of a client at most.
    #[test]
    fn an_x11_drags_offer_keeps_a_bounded_number_of_reads() {
        let source = X11DragSource::new();
        for _ in 0..MAX_X11_TRANSFERS_PER_CLIENT + 3 {
            let Some((_, write)) = reader_pipe() else {
                panic!("a pipe");
            };
            source.send("text/plain".to_owned(), write, READER);
        }
        let Some((_, write)) = reader_pipe() else {
            panic!("a pipe");
        };
        source.send("text/plain".to_owned(), write, ClientId(READER.0 + 1));
        assert_eq!(
            source.news(false).reads.len(),
            MAX_X11_TRANSFERS_PER_CLIENT + 1,
            "another client's waits beside them"
        );
        assert!(source.news(false).reads.is_empty(), "taken once");
    }
}
