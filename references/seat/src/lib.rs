//! Smithay's seat, driven as Yuna drives it, over surfaces that only write down what they are told,
//! in the words of `yuna-seat`: its [`Event`]s.
//!
//! What Yuna does around Smithay's seat today is done here too: it looks again at what is under the
//! pointer when surfaces change, and gives a drag its first target at once.
//!
//! Smithay's seat has one keyboard, which starts anew at each change of its keymap, where Yuna's
//! have a state for each (`docs/rules/keyboards.md`). So that Smithay may judge each state, a device
//! that brings its keymap has here a keyboard of Smithay's for it alone, on a seat of its own, and
//! only the one in use is on the surface.

mod surface;

use std::collections::BTreeMap;
use std::sync::Arc;

use smithay::backend::input::KeyState;
use smithay::backend::input::{Axis, AxisRelativeDirection, AxisSource, ButtonState, InputTime};
use smithay::input::dnd::{DnDGrab, DndGrabHandler, DndTarget};
use smithay::input::keyboard::{FilterResult, KeyboardHandle, KeyboardSource, XkbConfig};
use smithay::input::pointer::{
    AxisFrame, ButtonEvent, Focus, GrabStartData, MotionEvent, PointerHandle,
};
use smithay::input::{Seat, SeatHandler, SeatState};
use smithay::utils::{Logical, Point as Place, Serial};
use yuna_seat::{Device, DragId, Event, KeymapId, Modifiers, Scroll, ScrollSource, Stamp, Target};
use yuna_types::{ClientId, Point, SurfaceId};

pub use surface::Surface;
use surface::{Life, Offered};

/// What Smithay calls back: it writes down what the surfaces are told.
struct State {
    seats: SeatState<State>,
    said: Vec<Event>,
    drag: Option<DragId>,
    /// The surface that the pointer is on and its place there, as its client was told.
    told: Option<(SurfaceId, Point)>,
    /// The modifiers that a client was told last.
    modifiers_told: Modifiers,
}

impl SeatHandler for State {
    type KeyboardFocus = Surface;
    type PointerFocus = Surface;
    type TouchFocus = Surface;

    fn seat_state(&mut self) -> &mut SeatState<State> {
        &mut self.seats
    }
}

impl DndGrabHandler for State {
    fn dropped(
        &mut self,
        _target: Option<DndTarget<'_, State>>,
        _validated: bool,
        _seat: Seat<State>,
        _location: Place<f64, Logical>,
    ) {
        self.drag_ended(true);
    }

    fn cancelled(&mut self, _seat: Seat<State>, _location: Place<f64, Logical>) {
        self.drag_ended(false);
    }
}

impl State {
    fn drag_ended(&mut self, released: bool) {
        if let Some(drag) = self.drag {
            self.said.push(Event::DragEnded { drag, released });
        }
    }
}

/// The layouts of the keymaps compared, each named by its place here.
pub const LAYOUTS: [&str; 3] = ["us", "fr", "us,ru"];

/// A keyboard of Smithay's.
struct Keyboard {
    /// The device that brought its keymap. None for the seat's own.
    of: Option<Device>,
    /// Its keymap's place in [`LAYOUTS`].
    layout: usize,
    handle: KeyboardHandle<State>,
    /// What holds the keyboard.
    _seat: Seat<State>,
}

/// Smithay's seat, with a pointer and a keyboard.
pub struct Smithay {
    state: State,
    seat: Seat<State>,
    pointer: PointerHandle<State>,
    /// The seat's own first, always.
    keyboards: Vec<Keyboard>,
    /// The keyboard in use, by its device.
    in_use: Option<Device>,
    /// The layout that the clients have.
    layout_told: usize,
    /// The surface that the keyboard is on.
    focus: Option<Surface>,
    lives: BTreeMap<SurfaceId, Arc<Life>>,
    /// What the pointer, or the drag, was last given: the surface, and where its corner is.
    under: Option<(SurfaceId, Point)>,
}

impl Smithay {
    /// A seat on nothing, with a keyboard of the first of [`LAYOUTS`].
    ///
    /// # Panics
    ///
    /// When xkbcommon does not find that layout, which the development shell has.
    pub fn new() -> Smithay {
        let mut state = State {
            seats: SeatState::new(),
            said: Vec::new(),
            drag: None,
            told: None,
            modifiers_told: Modifiers::default(),
        };
        let mut seat = state.seats.new_seat("compared");
        let pointer = seat.add_pointer();
        let own = keyboard(&mut state, None, 0);
        Smithay {
            state,
            seat,
            pointer,
            keyboards: vec![own],
            in_use: None,
            layout_told: 0,
            focus: None,
            lives: BTreeMap::new(),
            under: None,
        }
    }

    /// What the clients were told since the last call.
    pub fn said(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.state.said)
    }

    fn surface(&mut self, surface: SurfaceId, client: ClientId) -> Surface {
        let life = self.lives.entry(surface).or_default();
        Surface {
            id: surface,
            client,
            life: Arc::clone(life),
        }
    }

    /// The pointer is moved to `place`, over `target`.
    pub fn motion(&mut self, place: Point, target: Option<Target>, stamp: Stamp) {
        self.under = target.map(|target| (target.surface, target.origin));
        let focus = target.map(|target| {
            let surface = self.surface(target.surface, target.client);
            (surface, Place::from((target.origin.x, target.origin.y)))
        });
        let event = MotionEvent {
            location: (place.x, place.y).into(),
            serial: Serial::from(stamp.serial),
            time: time(stamp),
        };
        self.pointer.motion(&mut self.state, focus, &event);
        self.pointer.frame(&mut self.state);
    }

    /// The surfaces changed under a pointer at rest: it is told of `target` if that is new, as
    /// Yuna's `refresh_pointer_focus` does.
    pub fn look_again(&mut self, target: Option<Target>, stamp: Stamp) {
        let place = self.pointer.current_location();
        let changed = if self.has_drag() {
            self.under != target.map(|target| (target.surface, target.origin))
        } else {
            self.state.told
                != target.map(|target| {
                    let at = Point {
                        x: place.x - target.origin.x,
                        y: place.y - target.origin.y,
                    };
                    (target.surface, at)
                })
        };
        if changed {
            let place = Point {
                x: place.x,
                y: place.y,
            };
            self.motion(place, target, stamp);
        }
    }

    /// The surfaces changed while a held button keeps the pointer: Smithay is given `target` for the
    /// time when it lets it go. It repeats to its client the place that it knows, which is unsaid.
    ///
    /// # Panics
    ///
    /// When the client is told more than that.
    pub fn look_while_held(&mut self, target: Option<Target>, stamp: Stamp) {
        let (said, told) = (self.state.said.len(), self.state.told);
        let place = self.pointer.current_location();
        let place = Point {
            x: place.x,
            y: place.y,
        };
        self.motion(place, target, stamp);
        assert_eq!(self.state.told, told);
        self.state.said.truncate(said);
    }

    /// A button is pressed or released.
    pub fn button(&mut self, button: u32, pressed: bool, stamp: Stamp) {
        let state = if pressed {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        };
        let event = ButtonEvent {
            serial: Serial::from(stamp.serial),
            time: time(stamp),
            button,
            state,
        };
        self.pointer.button(&mut self.state, &event);
        self.pointer.frame(&mut self.state);
        if !self.pointer.is_grabbed() {
            self.state.drag = None;
        }
    }

    /// The pointer scrolls.
    pub fn scroll(&mut self, scroll: Scroll, stamp: Stamp) {
        let mut frame = AxisFrame::new(time(stamp));
        if let Some(source) = scroll.source {
            frame = frame.source(match source {
                ScrollSource::Wheel => AxisSource::Wheel,
                ScrollSource::Finger => AxisSource::Finger,
                ScrollSource::Continuous => AxisSource::Continuous,
                ScrollSource::WheelTilt => AxisSource::WheelTilt,
            });
        }
        for (axis, along) in [
            (Axis::Horizontal, scroll.horizontal),
            (Axis::Vertical, scroll.vertical),
        ] {
            let direction = if along.inverted {
                AxisRelativeDirection::Inverted
            } else {
                AxisRelativeDirection::Identical
            };
            frame = frame
                .value(axis, along.value)
                .relative_direction(axis, direction);
            if along.steps_120 != 0 {
                frame = frame.v120(axis, along.steps_120);
            }
            if along.stop {
                frame = frame.stop(axis);
            }
        }
        self.pointer.axis(&mut self.state, frame);
        self.pointer.frame(&mut self.state);
    }

    /// Starts a drag from a button pressed on the surface and the client `from`, over `target`;
    /// `at_once` says that it enters it before the next motion.
    pub fn start_drag(
        &mut self,
        drag: DragId,
        from: (SurfaceId, ClientId),
        target: Option<Target>,
        at_once: bool,
        stamp: Stamp,
    ) {
        let at = self.pointer.current_location();
        let start = GrabStartData {
            focus: Some((self.surface(from.0, from.1), at)),
            button: 0,
            location: at,
        };
        let grab = DnDGrab::new_pointer(start, Offered, self.seat.clone());
        self.state.drag = Some(drag);
        let serial = Serial::from(stamp.serial);
        self.pointer
            .set_grab(&mut self.state, grab, serial, Focus::Clear);
        if at_once {
            self.motion(Point { x: at.x, y: at.y }, target, stamp);
        }
    }

    /// Ends the drag without a drop.
    pub fn cancel_drag(&mut self, stamp: Stamp) {
        let serial = Serial::from(stamp.serial);
        self.pointer
            .unset_grab(&mut self.state, serial, time(stamp));
        self.pointer.frame(&mut self.state);
        self.state.drag = None;
    }

    /// Whether the press of `serial` holds the pointer, so that a drag may name it.
    pub fn is_held_by(&self, serial: u32) -> bool {
        self.pointer.has_grab(Serial::from(serial))
    }

    /// Whether a drag has the pointer.
    pub fn has_drag(&self) -> bool {
        self.state.drag.is_some()
    }

    fn keyboard(&self, of: Option<Device>) -> &Keyboard {
        let found = self.keyboards.iter().find(|keyboard| keyboard.of == of);
        found.expect("a keyboard that it has")
    }

    fn handle(&self, of: Option<Device>) -> KeyboardHandle<State> {
        self.keyboard(of).handle.clone()
    }

    /// A key of `device` is pressed or released, as Linux numbers it, on its keyboard `of`. A press
    /// puts that one in use.
    pub fn key(&mut self, of: Option<Device>, device: u64, key: u32, pressed: bool, stamp: Stamp) {
        let state = if pressed {
            self.put_in_use(of, stamp);
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        self.handle(of).input_from_source::<(), _>(
            KeyboardSource::Auxiliary(device),
            &mut self.state,
            (key + 8).into(),
            state,
            Serial::from(stamp.serial),
            time(stamp),
            |_, _, _| FilterResult::Forward,
        );
    }

    /// The device whose keyboard is in use. None for the seat's own.
    pub fn in_use(&self) -> Option<Device> {
        self.in_use
    }

    /// Whether keys are held on the keyboard `of`.
    pub fn holds_keys(&self, of: Option<Device>) -> bool {
        !self.handle(of).pressed_keys().is_empty()
    }

    /// The modifiers in effect.
    pub fn modifiers(&self) -> Modifiers {
        modifiers(self.handle(self.in_use).modifier_state())
    }

    /// Puts these modifiers in effect on the keyboard `of`, which they put in use unless there are
    /// none.
    pub fn set_modifiers(&mut self, of: Option<Device>, to: Modifiers, stamp: Stamp) {
        self.leave_modifiers(of, to, stamp);
        let now = modifiers(self.handle(of).modifier_state());
        if now.depressed | now.latched | now.locked != 0 {
            self.put_in_use(of, stamp);
        }
    }

    /// Puts these modifiers in effect on the keyboard `of`, in use or not.
    pub fn leave_modifiers(&mut self, of: Option<Device>, to: Modifiers, stamp: Stamp) {
        let said = self.state.said.len();
        self.handle(of)
            .with_xkb_state(&mut self.state, |mut context| {
                context.set_modifier_mask(to.depressed, to.latched, to.locked, to.group);
            });
        // Smithay takes a serial of its own.
        for event in &mut self.state.said[said..] {
            if let Event::Modifiers { serial, .. } = event {
                *serial = stamp.serial;
            }
        }
    }

    /// Gives the keyboard `of` another keymap, where its keys stay held, or makes it.
    ///
    /// # Panics
    ///
    /// When the layout does not compile.
    pub fn set_layout(&mut self, of: Option<Device>, layout: usize, stamp: Stamp) {
        if self.keyboards.iter().all(|keyboard| keyboard.of != of) {
            let made = keyboard(&mut self.state, of, layout);
            self.keyboards.push(made);
            return;
        }
        let change = |smithay: &mut Smithay| {
            let handle = smithay.handle(of);
            let done = handle.set_xkb_config(&mut smithay.state, config(layout));
            done.expect("a layout that compiles");
            for keyboard in &mut smithay.keyboards {
                if keyboard.of == of {
                    keyboard.layout = layout;
                }
            }
        };
        if self.in_use == of {
            self.change_keyboard(change, stamp);
        } else {
            change(self);
        }
    }

    /// Removes the keyboard that `device` brought.
    pub fn remove_keyboard(&mut self, device: Device, stamp: Stamp) {
        if self.in_use == Some(device) {
            self.put_in_use(None, stamp);
        }
        self.keyboards
            .retain(|keyboard| keyboard.of != Some(device));
    }

    fn put_in_use(&mut self, of: Option<Device>, stamp: Stamp) {
        if self.in_use != of {
            self.change_keyboard(|smithay| smithay.in_use = of, stamp);
        }
    }

    /// Changes the keyboard in use as `change` does, while no surface has it. With no key held
    /// before or after, its client is told the keymap and the modifiers alone, as Smithay tells a
    /// change of keymap.
    fn change_keyboard(&mut self, change: impl FnOnce(&mut Smithay), stamp: Stamp) {
        let serial = Serial::from(stamp.serial);
        let told = self.state.modifiers_told;
        let mut has_keys = !self.keys().is_empty();
        let mut said = std::mem::take(&mut self.state.said);
        let before = self.handle(self.in_use);
        before.set_focus(&mut self.state, None, serial);
        change(self);
        has_keys |= !self.keys().is_empty();
        let layout = self.keyboard(self.in_use).layout;
        let is_new = std::mem::replace(&mut self.layout_told, layout) != layout;
        if is_new {
            let keymap = Event::Keymap(KeymapId(layout as u64));
            self.state.said.push(keymap);
        }
        let after = self.handle(self.in_use);
        after.set_focus(&mut self.state, self.focus.clone(), serial);
        for event in std::mem::take(&mut self.state.said) {
            let is_kept = match &event {
                Event::KeyboardLeave { .. } | Event::KeyboardEnter { .. } => has_keys,
                Event::Modifiers { modifiers, .. } => has_keys || is_new || *modifiers != told,
                _ => true,
            };
            if is_kept {
                said.push(event);
            }
        }
        self.state.said = said;
    }

    /// Puts the keyboard on a surface.
    pub fn set_keyboard(&mut self, target: Option<(SurfaceId, ClientId)>, stamp: Stamp) {
        self.focus = target.map(|(surface, client)| self.surface(surface, client));
        let serial = Serial::from(stamp.serial);
        self.handle(self.in_use)
            .set_focus(&mut self.state, self.focus.clone(), serial);
    }

    /// Lets go of a grab whose surface is gone, as Smithay does at the pointer's next event.
    pub fn notice_the_gone(&mut self) {
        self.pointer.frame(&mut self.state);
        if !self.pointer.is_grabbed() {
            self.state.drag = None;
        }
    }

    /// A surface is destroyed, its client gone with it or not: it is told nothing more.
    pub fn surface_gone(&mut self, surface: SurfaceId, client_too: bool) {
        if let Some(life) = self.lives.get(&surface) {
            life.end(client_too);
        }
    }

    /// The surface that the pointer is on, if it still exists.
    pub fn pointer_on(&self) -> Option<SurfaceId> {
        let focus = self.pointer.current_focus()?;
        focus.life.is_alive().then_some(focus.id)
    }

    /// The surface that the keyboard is on.
    pub fn keyboard_on(&self) -> Option<SurfaceId> {
        Some(self.handle(self.in_use).current_focus()?.id)
    }

    /// The keys held on the keyboard in use, as Linux numbers them, sorted.
    pub fn keys(&self) -> Vec<u32> {
        let keys = self.handle(self.in_use).pressed_keys();
        let mut keys: Vec<u32> = keys.into_iter().map(|key| key.raw() - 8).collect();
        keys.sort_unstable();
        keys
    }
}

impl Default for Smithay {
    fn default() -> Smithay {
        Smithay::new()
    }
}

fn config(layout: usize) -> XkbConfig<'static> {
    XkbConfig {
        layout: LAYOUTS[layout],
        ..XkbConfig::default()
    }
}

fn keyboard(state: &mut State, of: Option<Device>, layout: usize) -> Keyboard {
    let mut seat = state.seats.new_seat("a keyboard");
    let handle = seat
        .add_keyboard(config(layout), 600, 25)
        .expect("a layout that compiles");
    Keyboard {
        of,
        layout,
        handle,
        _seat: seat,
    }
}

fn time(stamp: Stamp) -> InputTime {
    InputTime::from_micros(stamp.time.as_micros() as u64)
}

fn modifiers(state: smithay::input::keyboard::ModifiersState) -> Modifiers {
    Modifiers {
        depressed: state.serialized.depressed,
        latched: state.serialized.latched,
        locked: state.serialized.locked,
        group: state.serialized.layout_effective,
    }
}
