//! The seat's rules, wired to Wayland: what `yuna-seat` asks of the core, and what it has the core
//! tell ([the rules](../../../docs/rules/seat.md)).
//!
//! Every call to a seat's rules goes through [`State::run_seat`], which gives it the core to ask
//! ([`CoreSpace`]) and a stamp, and keeps the events that it answers. [`State::deliver`] then carries
//! them out in order: on the wire through [`SeatProtocol`](crate::seat_protocol::SeatProtocol), to
//! the drags (`xwayland/drags.rs`), to the popups. What it does may call the rules again: their
//! events then wait their turn, so that no client is told a later fact before an earlier one.
//!
//! The selections, the text fields and X11's focus follow the keyboard. Each reads where the keyboard
//! is once the events are carried out, rather than each step of them; but the selection, which a
//! client is told before its keyboard's `enter`, as `wl_data_device` asks.

use std::collections::VecDeque;

use rustc_hash::FxHashMap;
use smithay::utils::{Logical, Point as SmithayPoint, SERIAL_COUNTER};
use smithay::wayland::compositor::give_role;
use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_surface::WlSurface;
use yuna_input::{Input, SeatKeymap};
use yuna_seat::{DragRequest, Event, KeyboardTarget, PopupRequest, Seat, Space, Stamp, Target};
use yuna_types::{ClientId, Point, SurfaceId};
use yuna_wayland::seat::{
    CURSOR_ROLE, CursorShapeRequest, PointerError, PointerRequest, SeatDispatch, SeatRequest,
};
use yuna_wayland::{Display, ObjectHandle, ProtocolError};

use crate::keymap_file::KeymapFile;
use crate::seat_protocol::{Cursor, PointerRight, SeatProtocol};
use crate::state::{ClientState, State, client_number};
use crate::xwayland::DragPick;

/// How many events of the pointer, the fingers, the keys and the drags the seat's clients are sent before they are
/// written them, within a round: few kilobytes, so that a burst never grows a client's buffer, which
/// wayland-rs never shrinks.
const EVENTS_BETWEEN_FLUSHES: u32 = 64;

/// A seat's rules, and the names that they know surfaces by.
pub(crate) struct SeatRules {
    pub input: Input,
    surfaces: SurfaceNames,
}

impl SeatRules {
    pub(crate) fn new(keymap: &SeatKeymap) -> SeatRules {
        SeatRules {
            input: Input::new(keymap),
            surfaces: SurfaceNames::default(),
        }
    }

    pub(crate) fn seat(&self) -> &Seat {
        self.input.seat()
    }

    /// The surface of this name, until it is destroyed.
    pub(crate) fn surface(&self, name: SurfaceId) -> Option<&WlSurface> {
        self.surfaces.named.get(&name)
    }
}

/// The surfaces that a seat's rules were told of, each with its name there, until it is destroyed.
#[derive(Default)]
struct SurfaceNames {
    last: u64,
    named: FxHashMap<SurfaceId, WlSurface>,
    names: FxHashMap<ObjectId, SurfaceId>,
    /// One that is being destroyed: its client is still told that it is left, and nothing goes to
    /// it.
    going: Option<ObjectId>,
}

impl SurfaceNames {
    /// The name of `surface`, given to it now if it has none; none for one that is destroyed.
    fn of(&mut self, surface: &WlSurface) -> Option<SurfaceId> {
        if self.going.as_ref() == Some(&surface.id()) {
            return None;
        }
        if let Some(name) = self.names.get(&surface.id()) {
            return Some(*name);
        }
        if !surface.is_alive() {
            return None;
        }
        self.last += 1;
        let name = SurfaceId(self.last);
        self.named.insert(name, surface.clone());
        self.names.insert(surface.id(), name);
        Some(name)
    }

    fn forget(&mut self, surface: &ObjectId) {
        if let Some(name) = self.names.remove(surface) {
            self.named.remove(&name);
        }
    }
}

/// Gives the calls of one run their stamps: all at one time, each with a serial of its own.
pub(crate) struct Stamps {
    time: std::time::Duration,
}

impl Stamps {
    pub(crate) fn next(&self) -> Stamp {
        Stamp {
            serial: SERIAL_COUNTER.next_serial().into(),
            time: self.time,
        }
    }
}

/// The core, as a seat's rules ask it.
pub(crate) struct CoreSpace<'a> {
    state: &'a State,
    surfaces: &'a mut SurfaceNames,
    /// What the seat's drag was last found over, if it was asked.
    drag_pick: Option<DragPick>,
}

impl CoreSpace<'_> {
    fn target(
        &mut self,
        surface: &WlSurface,
        origin: SmithayPoint<f64, Logical>,
    ) -> Option<Target> {
        Some(Target {
            surface: self.surfaces.of(surface)?,
            client: ClientId(client_number(surface)?),
            origin: Point {
                x: origin.x,
                y: origin.y,
            },
        })
    }
}

impl Space for CoreSpace<'_> {
    fn under(&mut self, place: Point) -> Option<Target> {
        let data = self.state.seat()?;
        if !data.pointer_moved || self.state.awaits_x11_source() {
            return None;
        }
        let hit = self.state.hit_test(on_layout(place), true)?;
        self.target(&hit.surface, hit.origin)
    }

    fn under_finger(&mut self, place: Point) -> Option<Target> {
        let hit = self.state.hit_test(on_layout(place), true)?;
        self.target(&hit.surface, hit.origin)
    }

    fn under_drag(&mut self, place: Point) -> Option<Target> {
        let pick = self.state.drag_pick(on_layout(place));
        let target = pick.wayland().filter(|_| self.state.drag_has_data());
        let target = target.and_then(|(surface, origin)| self.target(&surface, origin));
        self.drag_pick = Some(pick);
        target
    }

    fn origin(&mut self, surface: SurfaceId) -> Option<Point> {
        let origin = self
            .state
            .surface_origin(self.surfaces.named.get(&surface)?)?;
        Some(Point {
            x: origin.x,
            y: origin.y,
        })
    }

    fn window(&mut self, surface: SurfaceId) -> Option<SurfaceId> {
        let window = self
            .state
            .window_of_surface(self.surfaces.named.get(&surface)?)?;
        self.surfaces.of(&window)
    }
}

/// A place of the seat's, which is one of the layout's.
pub(crate) fn on_layout(place: Point) -> SmithayPoint<f64, Logical> {
    (place.x, place.y).into()
}

/// The events that a seat's rules have for the core, and what carrying them out needs.
#[derive(Default)]
pub(crate) struct Deliveries {
    pending: Vec<Event>,
    /// Empty but while events are carried out: kept for its allocation.
    batch: Vec<Event>,
    /// The file of each keymap that `pending` tells, in order; none for one that has no file.
    keymaps: VecDeque<Option<KeymapFile>>,
    is_delivering: bool,
    /// What the seat's drag was last found over, and where, until the drags are told.
    drag_pick: Option<(SmithayPoint<f64, Logical>, DragPick)>,
    /// The surface that the pointer was on after the last delivery: its client's cursor stands while
    /// it stays there.
    pointer_on: Option<SurfaceId>,
    /// The surface that the keyboard was on after the last delivery, which what follows the keyboard
    /// was told.
    keyboard_on: Option<SurfaceId>,
    /// How many events that come in bursts were sent since the clients were written to for them.
    unwritten: u32,
}

impl State {
    /// Has the seat's rules do `call`, and keeps what they answer until [`State::deliver`]. None once
    /// the seat closed.
    pub(crate) fn run_seat<R>(
        &mut self,
        call: impl FnOnce(&mut Input, &mut CoreSpace<'_>, &Stamps, &mut Vec<Event>) -> R,
    ) -> Option<R> {
        let time = self.clock.now();
        let data = self.seat_mut()?;
        // Out while they ask the core, which reads the seat's other data. No call is made within one.
        let mut rules = data.rules.take()?;
        let mut events = std::mem::take(&mut data.deliveries.pending);
        let already = events.len();
        let mut space = CoreSpace {
            state: self,
            surfaces: &mut rules.surfaces,
            drag_pick: None,
        };
        let done = call(&mut rules.input, &mut space, &Stamps { time }, &mut events);
        let pick = space.drag_pick;
        let place = on_layout(rules.seat().place());

        let mut keymaps = Vec::new();
        for event in &events[already..] {
            if let Event::Keymap(keymap) = event {
                // Its text is there until the rules' next call.
                keymaps.push(keymap_file(rules.input.keymap_text(*keymap)));
            }
        }
        if let Some(data) = self.seat_mut() {
            data.rules = Some(rules);
            data.deliveries.pending = events;
            if !keymaps.is_empty() {
                data.deliveries.keymaps.extend(keymaps);
            }
            if let Some(pick) = pick {
                data.deliveries.drag_pick = Some((place, pick));
            }
        }
        Some(done)
    }

    /// [`State::run_seat`], then [`State::deliver`].
    pub(crate) fn with_seat<R>(
        &mut self,
        call: impl FnOnce(&mut Input, &mut CoreSpace<'_>, &Stamps, &mut Vec<Event>) -> R,
    ) -> Option<R> {
        let done = self.run_seat(call)?;
        self.deliver();
        Some(done)
    }

    /// Carries out the events that the seat's rules answered since the last time, and those that this
    /// makes them answer.
    pub(crate) fn deliver(&mut self) {
        let Some(data) = self.seat_mut() else {
            return;
        };
        if data.deliveries.is_delivering {
            return;
        }
        data.deliveries.is_delivering = true;
        let mut batch = std::mem::take(&mut data.deliveries.batch);
        let mut out = Display::from_wayland(self.display_handle.clone());
        loop {
            let over = self
                .seat_mut()
                .and_then(|data| data.deliveries.drag_pick.take());
            if let Some((place, pick)) = over {
                self.drag_is_over(place, pick);
            }
            // Before the keyboard's own events: a text field is left first.
            if self.keyboard_has_moved() {
                self.leave_text_fields();
            }
            if let Some(data) = self.seat_mut() {
                std::mem::swap(&mut data.deliveries.pending, &mut batch);
            }
            if batch.is_empty() {
                if !self.keyboard_has_moved() {
                    break;
                }
                self.follow_keyboard();
                continue;
            }
            for event in &batch {
                self.carry_out(event, &mut out);
            }
            batch.clear();
        }
        if let Some(data) = self.seat_mut() {
            data.deliveries.batch = batch;
            data.deliveries.is_delivering = false;
            let on = data
                .rules
                .as_ref()
                .and_then(|rules| rules.seat().pointer_on());
            let on = on.map(|on| on.surface);
            if std::mem::replace(&mut data.deliveries.pointer_on, on) != on {
                data.protocol.forget_cursor();
            }
        }
    }

    fn carry_out(&mut self, event: &Event, out: &mut Display) {
        match event {
            Event::Keymap(_) => {
                if let Some(data) = self.seat_mut()
                    && let Some(Some(keymap)) = data.deliveries.keymaps.pop_front()
                {
                    data.protocol.keymap_changed(keymap, out);
                }
            }
            Event::DismissPopups(popups) => self.dismiss_seats_popups(popups),
            Event::DragEnter { .. }
            | Event::DragMotion { .. }
            | Event::DragLeave { .. }
            | Event::DragDrop { .. }
            | Event::DragEnded { .. } => {
                self.carry_out_drag(event);
                self.write_a_burst();
            }
            Event::KeyboardEnter { surface, .. } => {
                if let Some(surface) = self.surface_named(*surface) {
                    self.give_selections_to(Some(&surface));
                }
                self.tell_client_of_seat(event, Some(*surface), out);
            }
            Event::PointerEnter { surface, .. }
            | Event::PointerLeave { surface, .. }
            | Event::KeyboardLeave { surface, .. }
            | Event::TouchDown { surface, .. } => {
                self.tell_client_of_seat(event, Some(*surface), out);
            }
            Event::PointerFrame { .. } | Event::Key { .. } | Event::TouchFrame { .. } => {
                self.tell_client_of_seat(event, None, out);
                self.write_a_burst();
            }
            Event::PointerMotion { .. }
            | Event::PointerButton { .. }
            | Event::PointerScroll { .. }
            | Event::Modifiers { .. }
            | Event::TouchMotion { .. }
            | Event::TouchUp { .. }
            | Event::TouchCancel { .. } => self.tell_client_of_seat(event, None, out),
        }
    }

    /// Writes `event` on its client's objects; `surface` is the one that it names, if it names any.
    fn tell_client_of_seat(
        &mut self,
        event: &Event,
        surface: Option<SurfaceId>,
        out: &mut Display,
    ) {
        let mut tell = |state: &mut State| {
            let Some(data) = state.seat_mut() else {
                return Ok(());
            };
            let named = surface.and_then(|name| data.rules.as_ref()?.surface(name));
            let named = named.map(|surface| yuna_wayland::ObjectId::from_raw(surface.id()));
            data.protocol.tell(event, named, out)
        };
        if let Err(refused) = tell(self)
            && self.write_keymaps_to(refused.0)
        {
            let told = tell(self);
            debug_assert_eq!(told, Ok(()), "all that waited is written");
        }
    }

    /// An event that comes in bursts was sent: the clients are written what they were sent, once in
    /// [`EVENTS_BETWEEN_FLUSHES`] of them.
    pub(crate) fn write_a_burst(&mut self) {
        let Some(data) = self.seat_mut() else {
            return;
        };
        data.deliveries.unwritten += 1;
        if data.deliveries.unwritten >= EVENTS_BETWEEN_FLUSHES {
            data.deliveries.unwritten = 0;
            self.flush_clients();
        }
    }

    /// Whether the keyboard is elsewhere than where what follows it was told.
    fn keyboard_has_moved(&self) -> bool {
        self.seat().is_some_and(|data| {
            let rules = data.rules.as_ref();
            let on = rules.and_then(|rules| rules.seat().keyboard_on());
            data.deliveries.keyboard_on != on.map(|on| on.surface)
        })
    }

    /// Once the keyboard's events are carried out: the text fields of the surface that it is on are
    /// entered, and X11's focus follows. On none, the selections are no one's.
    fn follow_keyboard(&mut self) {
        let on = self.keyboard_surface();
        if let Some(data) = self.seat_mut() {
            let rules = data.rules.as_ref();
            let name = rules.and_then(|rules| rules.seat().keyboard_on());
            data.deliveries.keyboard_on = name.map(|on| on.surface);
        }
        if on.is_none() {
            self.give_selections_to(None);
        }
        self.focus_x11(on.as_ref());
        self.enter_text_fields(on);
    }

    pub(crate) fn surface_named(&self, name: SurfaceId) -> Option<WlSurface> {
        self.seat()?.rules.as_ref()?.surface(name).cloned()
    }

    /// The surface that the seat's keyboard is on.
    pub(crate) fn keyboard_surface(&self) -> Option<WlSurface> {
        let on = self.seat()?.rules.as_ref()?.seat().keyboard_on()?;
        self.surface_named(on.surface)
    }

    /// The surface that the seat's pointer is on.
    pub(crate) fn pointer_surface(&self) -> Option<WlSurface> {
        let on = self.seat()?.rules.as_ref()?.seat().pointer_on()?;
        self.surface_named(on.surface)
    }

    /// Whether a request of `surface`'s client that names `serial` answers the user
    /// ([`Seat::answers_the_user`]).
    pub(crate) fn answers_the_user(&self, serial: u32, surface: &WlSurface) -> bool {
        let Some(rules) = self.seat().and_then(|data| data.rules.as_ref()) else {
            return false;
        };
        let name = |surface: &WlSurface| rules.surfaces.names.get(&surface.id()).copied();
        let Some(named) = name(surface) else {
            // The seat never met it; its window may have been clicked, on another surface.
            let window = self.window_of_surface(surface).as_ref().and_then(name);
            return window.is_some_and(|it| rules.seat().answers_the_user(serial, it, Some(it)));
        };
        let window = self.window_of_surface(surface).as_ref().and_then(name);
        rules.seat().answers_the_user(serial, named, window)
    }

    /// The seat's pointer looks again at what is under it, which may have changed.
    pub(crate) fn look_again(&mut self) {
        self.x11_drag_looks_again();
        self.with_seat(|input, space, stamps, out| {
            input.seat_mut().look_again(stamps.next(), space, out);
        });
    }

    /// Asks that the seat's keyboard be on `surface`, or on nothing: `Seat::set_keyboard`.
    pub(crate) fn set_keyboard(&mut self, surface: Option<&WlSurface>) {
        self.with_seat(|input, space, stamps, out| {
            let wanted = surface.and_then(|surface| {
                Some(KeyboardTarget {
                    surface: space.surfaces.of(surface)?,
                    client: ClientId(client_number(surface)?),
                })
            });
            let seat = input.seat_mut();
            seat.set_keyboard(wanted, stamps.next(), space, out);
        });
    }

    /// The session is locked: the seat lets go of the menus, the drag, the buttons and the fingers that held it,
    /// `Seat::end_grabs`, before it looks at what shows now.
    pub(crate) fn seat_lets_go(&mut self) {
        self.with_seat(|input, space, stamps, out| {
            input.seat_mut().end_grabs(stamps.next(), space, out);
        });
    }

    /// `surface` is destroyed: the seat's rules let it go, and forget its name.
    pub(crate) fn surface_leaves_seat(&mut self, surface: &WlSurface) {
        let is_known = self
            .seat()
            .and_then(|data| data.rules.as_ref())
            .is_some_and(|rules| rules.surfaces.names.contains_key(&surface.id()));
        if !is_known {
            return;
        }
        if let Some(data) = self.seat_mut() {
            let gone = yuna_wayland::ObjectId::from_raw(surface.id());
            data.protocol.surface_gone(&gone);
        }
        self.with_seat(|input, space, stamps, out| {
            space.surfaces.going = Some(surface.id());
            if let Some(name) = space.surfaces.names.get(&surface.id()).copied() {
                let seat = input.seat_mut();
                seat.surface_gone(name, stamps.next(), space, out);
            }
        });
        if let Some(data) = self.seat_mut() {
            // Once it is out of its window's tree, what was under it is found.
            data.looks_again |= data.pointer_moved;
            if let Some(rules) = &mut data.rules {
                rules.surfaces.going = None;
                rules.surfaces.forget(&surface.id());
            }
        }
    }

    /// Asks the seat's rules to give `popup`, of `parent` in the window or the layer surface of `root`, the grab
    /// that its client asks with `serial`; with the keyboard, wherever that is, if it `borrows_keyboard`. None
    /// when one of them is destroyed.
    pub(crate) fn ask_popup_grab(
        &mut self,
        (popup, parent, root): (&WlSurface, &WlSurface, &WlSurface),
        borrows_keyboard: bool,
        serial: u32,
    ) -> Option<Result<(), yuna_seat::PopupRefusal>> {
        self.with_seat(|input, space, stamps, out| {
            let request = PopupRequest {
                popup: space.surfaces.of(popup)?,
                parent: space.surfaces.of(parent)?,
                root: space.surfaces.of(root)?,
                borrows_keyboard,
                client: ClientId(client_number(popup)?),
                serial,
            };
            let seat = input.seat_mut();
            Some(seat.grab_for_popup(request, stamps.next(), space, out))
        })?
    }

    /// `popup` is closed or dismissed: its grab goes, with those of the popups on it.
    pub(crate) fn popup_leaves_seat(&mut self, popup: &WlSurface) {
        let rules = self.seat().and_then(|data| data.rules.as_ref());
        let name = rules.and_then(|rules| {
            let name = rules.surfaces.names.get(&popup.id())?;
            rules.seat().popups().contains(name).then_some(*name)
        });
        if let Some(name) = name {
            self.with_seat(|input, space, stamps, out| {
                let seat = input.seat_mut();
                seat.popup_closed(name, stamps.next(), space, out);
            });
        }
    }

    /// Has the seat's rules start `drag`, which the client of `origin` asks naming `serial`. What they
    /// answer waits for [`State::deliver`].
    pub(crate) fn ask_drag(
        &mut self,
        drag: yuna_seat::DragId,
        origin: &WlSurface,
        serial: u32,
    ) -> bool {
        let started = self.run_seat(|input, space, stamps, out| {
            let client = ClientId(client_number(origin)?);
            let request = DragRequest {
                drag,
                client,
                serial,
            };
            let seat = input.seat_mut();
            seat.start_drag(request, stamps.next(), space, out).ok()
        });
        started.flatten().is_some()
    }

    /// The client of an object of the seat's: its number, and how many of its units a logical unit
    /// is.
    pub(crate) fn client_of(&self, object: &ObjectHandle) -> Option<(ClientId, f64)> {
        let backend = self.display_handle.backend_handle();
        let data = backend
            .get_client_data(object.client().raw()?.clone())
            .ok()?;
        let data = data.downcast_ref::<ClientState>()?;
        Some((ClientId(data.rest_number), data.compositor.client_scale()))
    }

    /// What `client` has of the seat's pointer, when it asks for a cursor.
    fn pointer_right(&self, client: ClientId) -> PointerRight {
        let Some(rules) = self.seat().and_then(|data| data.rules.as_ref()) else {
            return PointerRight::None;
        };
        if self.drag_is_of(client) {
            return PointerRight::Holds;
        }
        let is_on = rules
            .seat()
            .pointer_on()
            .is_some_and(|on| on.client == client);
        match (is_on, rules.seat().buttons().next()) {
            (false, _) => PointerRight::None,
            (true, None) => PointerRight::IsOn,
            (true, Some(_)) => PointerRight::Holds,
        }
    }

    pub(crate) fn post(&self, error: &ProtocolError) {
        Display::from_wayland(self.display_handle.clone()).post_error(error);
    }

    /// Runs `ask` with the protocol of the seat served, and where it writes.
    fn with_protocol<R>(
        &mut self,
        ask: impl FnOnce(&mut SeatProtocol, &mut Display) -> R,
    ) -> Option<R> {
        let mut out = Display::from_wayland(self.display_handle.clone());
        let data = self.serving.seat.as_mut()?;
        Some(ask(&mut data.protocol, &mut out))
    }
}

/// The file that clients read a keymap from; none when it cannot be made, and they keep the last.
fn keymap_file(text: Option<&str>) -> Option<KeymapFile> {
    let made = KeymapFile::new(text?);
    made.inspect_err(|error| tracing::error!(%error, "the clients keep an older keymap: no file"))
        .ok()
}

impl SeatDispatch for State {
    fn seat_bound(&mut self, object: &ObjectHandle) {
        self.with_protocol(|protocol, out| protocol.bound(object, out));
    }

    fn seat_request(&mut self, object: &ObjectHandle, request: SeatRequest) {
        let Some((client, scale)) = self.client_of(object) else {
            return;
        };
        let made = match request {
            SeatRequest::GetPointer { id } => self.with_protocol(|protocol, out| {
                protocol.pointer_made(client, scale, object, id.handle(), out)
            }),
            SeatRequest::GetKeyboard { id } => {
                let may_give = self.with_protocol(|protocol, _| protocol.may_give_keymap(client));
                if may_give == Some(false) && !self.write_keymaps_to(client) {
                    return;
                }
                let rules = self.seat().and_then(|data| data.rules.as_ref());
                let (keys, modifiers) = rules
                    .map(|rules| (rules.seat().keys().collect(), rules.seat().modifiers()))
                    .unwrap_or_default();
                let keys: Vec<u32> = keys;
                self.with_protocol(|protocol, out| {
                    let held = (keys.as_slice(), modifiers);
                    protocol.keyboard_made(client, scale, object, id.handle(), held, out)
                })
            }
            SeatRequest::GetTouch { id } => self.with_protocol(|protocol, _| {
                protocol.touch_made(client, scale, object, id.handle())
            }),
        };
        if let Some(Err(error)) = made {
            self.post(&error);
        }
    }

    fn pointer_request(&mut self, object: &ObjectHandle, request: PointerRequest) {
        let PointerRequest::SetCursor {
            serial,
            surface,
            hotspot,
        } = request;
        let Some((client, scale)) = self.client_of(object) else {
            return;
        };
        let right = self.pointer_right(client);
        let may = self.with_protocol(|protocol, _| protocol.may_set_cursor(client, serial, right));
        // With an old serial it asks nothing: not even a role for its surface.
        if may != Some(true) {
            return;
        }
        if let Some(surface) = surface.as_ref().and_then(|id| self.wl_surface_of(id))
            && give_role(&surface, CURSOR_ROLE).is_err()
        {
            let error = PointerError::Role;
            self.post(&error.on(object.id().clone(), "Given wl_surface has another role."));
            return;
        }
        self.with_protocol(|protocol, _| {
            let hotspot = (f64::from(hotspot.0) / scale, f64::from(hotspot.1) / scale);
            protocol.set_cursor(surface.map_or(Cursor::Hidden, |surface| Cursor::Surface {
                surface,
                hotspot,
            }));
        });
    }

    fn cursor_shape_request(&mut self, object: &ObjectHandle, request: CursorShapeRequest) {
        let CursorShapeRequest::SetShape { serial, shape } = request;
        let cursor = match SeatProtocol::cursor_of_shape(object, shape) {
            Ok(cursor) => cursor,
            Err(error) => {
                self.post(&error);
                return;
            }
        };
        let Some((client, _)) = self.client_of(object) else {
            return;
        };
        let right = self.pointer_right(client);
        self.with_protocol(|protocol, _| {
            if protocol.may_set_cursor(client, serial, right) {
                protocol.set_cursor(cursor);
            }
        });
    }

    fn pointer_destroyed(&mut self, object: &yuna_wayland::ObjectId) {
        self.with_protocol(|protocol, _| protocol.pointer_destroyed(object));
    }

    fn keyboard_destroyed(&mut self, object: &yuna_wayland::ObjectId) {
        self.with_protocol(|protocol, _| protocol.keyboard_destroyed(object));
    }

    fn touch_destroyed(&mut self, object: &yuna_wayland::ObjectId) {
        self.with_protocol(|protocol, _| protocol.touch_destroyed(object));
    }
}

yuna_wayland::delegate_seat!(State);
