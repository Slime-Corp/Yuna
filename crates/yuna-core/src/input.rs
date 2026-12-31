//! Pointer and keyboard input on an agent's seat, its fingers apart (`touch.rs`)
//! ([ADR-0095](../../../docs/adr/0095-an-agents-seat-through-mcp-its-tools-input-keyboard-layouts-and-closing.md)).
//!
//! Input reaches a seat only through these calls, which the MCP server makes for the seat an
//! agent names, and a client's virtual devices (`virtual_input/`); the owner's seat takes none. Each
//! goes to the seat's rules, whose events are then carried out (`seat_events.rs`).
//!
//! A pointer moves in logical units of one of its
//! seat's outputs; what is under it is found among the windows that output draws at the event's
//! time, or at the time its last frame sampled if that is later (`frames.rs`), where the motion
//! draws them, top to bottom, each window's popups before it: the surface whose input region
//! holds the point. While windows move under a still pointer, its focus waits: a button or a
//! scroll first puts it on what is drawn under it then, and the refresh where the motion ends
//! puts it there once ([ADR-0054](../../../docs/adr/0054-motion-sampled-at-presentation-drawn-apart-from-told.md)).
//! A button press focuses the window under it, which takes the seat's keyboard at the next
//! refresh (`frames.rs`). A drag's target is picked among the layout's windows alone, never
//! an X11 menu (`xwayland/drags.rs`). Every focus of a seat is on its own clients' surfaces: no event
//! of one seat reaches another's client.
//!
//! Keys are pressed by their XKB keycode, a key named by a keysym it types. Text is typed through
//! the seat's keymap, `us` unless its agent changed it (`yuna-input`): each character by its key,
//! Shift, AltGr or level 5's key held where its level needs it, in its group, which the keymap's
//! own switch locks first and locks back at the end. A text with a character the keymap's keys do
//! not type is committed to the text field enabled where the keyboard is, through `text-input-v3`
//! (`text_input.rs`), Return, Tab and BackSpace alone still by their keys; with no field, that
//! character is typed on a keyboard whose keymap Yuna makes for it, which gives the focused client
//! that keymap, then the seat's back. Events carry Yuna's clock's time.
//!
//! A seat holds [`MAX_HELD_KEYS`] keys and [`MAX_HELD_BUTTONS`] buttons at most, from every
//! source together: a press past them, or of a keycode the device's keymap names no key for, is
//! refused, and a virtual device's is dropped
//! ([ADR-0131](../../../docs/adr/0131-bounds-on-what-a-client-or-an-agent-may-ask.md)).

use std::collections::HashSet;

use smithay::backend::input::InputTime;
use smithay::backend::renderer::utils::with_renderer_surface_state;
use smithay::desktop::WindowSurfaceType;
use smithay::desktop::utils::under_from_surface_tree;
use smithay::utils::{Logical, Point};
use smithay::wayland::compositor::{get_parent, get_role};
use wayland_server::Resource;
use wayland_server::protocol::wl_surface::WlSurface;
use yuna_input::{Act, Chord, GivenKeymap, InputRefusal, KeyPlanner, Keycode, Keysym, SeatKeymap};
use yuna_motion::Change;
use yuna_seat::{AxisScroll, Device, Modifiers, Origin, Refusal, Scroll, ScrollSource};
use yuna_types::{OutputId, Rect, WindowId};
use yuna_wayland::layer_shell::Layer;
use yuna_wayland::xdg_shell::POPUP_ROLE;

pub use yuna_seat::{MAX_FINGERS, MAX_HELD_BUTTONS, MAX_HELD_KEYS};

use crate::Error;
use crate::command::refusal;
use crate::drawing::render;
use crate::frame_record::{InputDevice, InputKind};
use crate::output::OutputState;
use crate::popups::Popup;
use crate::seat_events::on_layout;
use crate::seat_protocol::Cursor;
use crate::shell::Toplevel;
use crate::state::{OWNER_SEAT, State, tree_root};
use crate::xwayland::X11Toplevel;

/// The seat's own pointer, keyboard and touchscreen, which its agent drives.
pub(crate) const AGENTS_DEVICE: Device = Device {
    origin: Origin::Agent,
    number: 0,
};

/// The keyboard on which Yuna types, for its agent, characters that no key of the seat's types.
const TYPING_DEVICE: Device = Device {
    origin: Origin::Agent,
    number: 1,
};

/// The number of a key in XKB is that of Linux and this much.
const XKB_KEYCODES_FROM: u32 = 8;

/// The most characters one `type_text` types: a paragraph, so that one call cannot keep Yuna
/// busy for long.
pub const MAX_TYPED: usize = 4_096;

/// The characters typed by their keys between two flushes of the clients: a character is a few
/// key and modifier events, under 200 bytes, so that 16 stay under the 4,096 bytes a client's
/// buffer starts at. wayland-rs grows a buffer rather than flush it when it is full, and never
/// shrinks it: without these flushes a call of [`MAX_TYPED`] characters would leave its client a
/// buffer of hundreds of KiB for its life (ADR-0147). Characters typed through an injected
/// keymap go [`INJECTED_BETWEEN_FLUSHES`] at a time, and text committed to a field one piece of
/// [`MAX_TEXT_BYTES`](crate::MAX_TEXT_BYTES) at a time, each followed by a flush.
const TYPED_BETWEEN_FLUSHES: usize = 16;

/// The characters typed through one injected keymap, a flush after each: a press and a release
/// of 24 bytes each a character, so that 64 stay near 3 KiB with the keymap's own event.
const INJECTED_BETWEEN_FLUSHES: usize = 64;

/// The most wheel steps one scroll takes on each axis.
pub const MAX_SCROLL_STEPS: f64 = 100.0;

/// How far one wheel step scrolls, in logical units, as libinput reports a mouse wheel's click.
const SCROLL_STEP: f64 = 15.0;

/// The left button, as Linux's `input-event-codes.h` numbers it (`BTN_LEFT`).
pub const BUTTON_LEFT: u32 = 0x110;
/// The right button (`BTN_RIGHT`).
pub const BUTTON_RIGHT: u32 = 0x111;
/// The middle button (`BTN_MIDDLE`).
pub const BUTTON_MIDDLE: u32 = 0x112;
/// The back button (`BTN_SIDE`, which toolkits read as back).
pub const BUTTON_BACK: u32 = 0x113;
/// The forward button (`BTN_EXTRA`, which toolkits read as forward).
pub const BUTTON_FORWARD: u32 = 0x114;

/// Where a seat's pointer is and what is under it, as
/// [`Compositor::pointer`](crate::Compositor::pointer) describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct PointerDescription {
    /// The seat's output it is on; none before it first moves.
    pub output: Option<OutputId>,
    /// Its place across, in logical units from that output's left edge.
    pub x: f64,
    /// Its place down, from that output's top edge.
    pub y: f64,
    /// The window under it, if any.
    pub window: Option<WindowId>,
    /// Its place in the surface under it, as that surface's client is told.
    pub surface_position: Option<(f64, f64)>,
    /// The cursor the client under it asked for: a `cursor-shape` name, `hidden`, or `surface`
    /// for a cursor it draws itself.
    pub cursor: &'static str,
    /// The buttons held.
    pub buttons: Vec<u32>,
}

/// What a hit test found under a point: the surface whose input region holds it, that surface's
/// origin in logical coordinates, and the X11 window, when the surface is an X11 window's own.
#[derive(Debug)]
pub(crate) struct Hit {
    pub surface: WlSurface,
    pub origin: Point<f64, Logical>,
    pub x11: Option<X11Toplevel>,
}

/// What a step of typed text does: tap a chord, the keys that pick a character's level or lock
/// its group held before its key; commit characters the keymap's keys do not type to the text
/// field enabled where the keyboard is; or, with none, type them through an injected keymap.
enum Typed {
    Keys(Chord),
    Committed(String),
    Injected(Vec<Keysym>),
}

impl State {
    /// The main surface of the window, or of the layer surface, that `surface` belongs to, as one of its subsurfaces, a popup, or a
    /// popup's subsurface. None for a popup that is closed.
    pub(crate) fn window_of_surface(&self, surface: &WlSurface) -> Option<WlSurface> {
        let root = tree_root(surface);
        if get_role(&root) == Some(POPUP_ROLE) {
            self.root_of_popup(&root)
        } else {
            Some(root)
        }
    }

    /// The time input events carry: Yuna's clock's.
    pub(crate) fn input_time(&self) -> InputTime {
        InputTime::from_micros(u64::try_from(self.clock.now().as_micros()).unwrap_or(u64::MAX))
    }

    /// Records an input of `kind` sent to the seat's clients now, in its seat's record: from the
    /// device acting, sent by the MCP call being answered, if any (`frame_record.rs`).
    pub(crate) fn record_input(&mut self, kind: InputKind) {
        let device = match self.serving.input_device.origin {
            Origin::Client(client) => InputDevice::Virtual { client: client.0 },
            Origin::Person | Origin::Agent => InputDevice::Seat,
        };
        let (now, call) = (self.clock.now(), self.serving.input_call);
        if let Some(data) = self.seat_mut() {
            data.record.input(now, device, kind, call);
        }
    }

    /// Refused for the owner's seat, which takes no input from here, and once the seat closed.
    pub(crate) fn check_is_agents(&self) -> Result<(), Error> {
        let seat = self.seat_id();
        if seat == OWNER_SEAT {
            return Err(Error::Refused(
                "input goes to agents' seats alone".to_owned(),
            ));
        }
        if self.seat().is_none() {
            return Err(Error::Refused(format!("no seat {}", seat.0)));
        }
        Ok(())
    }

    /// The device acting does `act` on the seat: what its rules answer waits for
    /// [`State::deliver`]. Recorded as an input of `kind`, unless the rules refuse it.
    fn run_act(&mut self, act: Act, kind: InputKind) -> Result<(), Error> {
        self.check_is_agents()?;
        let device = self.serving.input_device;
        let done = self.run_seat(|input, space, stamps, out| {
            input.handle(device, act, stamps.next(), space, out)
        });
        if let Some(Err(refused)) = done {
            return Err(Error::Refused(why_refused(act, refused)));
        }
        self.record_input(kind);
        Ok(())
    }

    /// The place of the seat's pointer, in the layout's logical coordinates; none before it first
    /// moves.
    pub(crate) fn pointer_place(&self) -> Option<Point<f64, Logical>> {
        let data = self.seat().filter(|data| data.pointer_moved)?;
        Some(on_layout(data.rules.as_ref()?.seat().place()))
    }

    /// The output of the seat that holds `location`, in logical coordinates.
    pub(crate) fn output_at(&self, location: Point<f64, Logical>) -> Option<&OutputState> {
        let seat = self.seat_id();
        self.outputs.iter().find(|output| {
            output.seat == seat
                && location.x >= output.rect.x
                && location.x < output.rect.right()
                && location.y >= output.rect.y
                && location.y < output.rect.bottom()
        })
    }

    /// The output the seat's pointer is on; none before it first moves.
    fn output_under_pointer(&self) -> Option<&OutputState> {
        self.output_at(self.pointer_place()?)
    }

    /// The id of the output the seat's pointer is on; none before it first moves.
    pub(crate) fn pointer_output(&self) -> Option<OutputId> {
        self.output_under_pointer().map(|output| output.id)
    }

    /// Whether windows move now, as hit tests read them, on the output the seat's pointer is on:
    /// its focus then waits for a pointer event or the motion's end, rather than follow every
    /// frame ([ADR-0054](../../../docs/adr/0054-motion-sampled-at-presentation-drawn-apart-from-told.md)).
    /// None does while the session is locked.
    pub(crate) fn pointer_in_motion(&self) -> bool {
        if self.is_locked() {
            return false;
        }
        let now = self.clock.now();
        self.output_under_pointer().is_some_and(|output| {
            self.motion
                .end(output.id, output.motion_read_at(now))
                .is_some()
        })
    }

    /// The surface under `location`, in logical coordinates, among the windows that the output of
    /// the seat holding it draws now, read at [`OutputState::motion_read_at`], with that surface's
    /// origin in the same coordinates; X11 menus left out unless
    /// `with_menus`, as a drag's target is picked among the layout's windows alone. While the session is
    /// locked, the output's lock surface alone is found.
    pub(crate) fn hit_test(&self, location: Point<f64, Logical>, with_menus: bool) -> Option<Hit> {
        let output = self.output_at(location)?;
        let at = output.motion_read_at(self.clock.now());
        let hit = |surface: &WlSurface, origin: Point<f64, Logical>| {
            under_from_surface_tree(surface, location - origin, (0, 0), WindowSurfaceType::ALL)
                .map(|(found, at)| (found, origin + at.to_f64()))
        };
        let found = |(surface, origin): (WlSurface, Point<f64, Logical>)| Hit {
            surface,
            origin,
            x11: None,
        };
        if self.is_locked() {
            let corner = Point::from((output.rect.x, output.rect.y));
            let shown = self.lock_surface_on(output.id)?;
            return hit(&shown, corner).map(found);
        }
        // What the output draws then, as its frames do (`frames.rs`): a window moving is where
        // it is drawn, not at its place; a window scrolled out is not, nor its popups. From front
        // to back, in the order that `scene/read.rs` stacks.
        let hit_layer = |layer: Layer| {
            let layers = self.mapped_layers_on(output.id, layer);
            layers.into_iter().rev().find_map(|(surface, (x, y))| {
                let origin = (output.rect.x + f64::from(x), output.rect.y + f64::from(y));
                hit(&surface, origin.into()).map(found)
            })
        };
        let hit_popups = |popups: Vec<(Rect, &Popup<WlSurface>)>| {
            popups.into_iter().rev().find_map(|(at, popup)| {
                let origin = Point::from((at.x, at.y)) + Point::from(popup.surface_corner());
                hit(&popup.shown, origin).map(found)
            })
        };
        let hit_popups_of = |layers: &[Layer]| hit_popups(self.popups_of_layers(output, layers));
        let menus = with_menus.then(|| self.x11_shown_menus(output));
        let hit_menu_over_windows = || {
            let mut menus = menus.iter().flat_map(|menus| menus.over_windows());
            let x11 = menus.find_map(|lone| {
                let origin =
                    render::x11_menu_origin(&lone.surface, lone.corner, lone.x11_scale, output);
                hit(&lone.surface, origin?).map(found)
            });
            x11.or_else(|| hit_popups(self.popups_from_beside(output)))
        };
        let hit_window = |drawn: &yuna_motion::Drawn| {
            let toplevel = self
                .windows
                .get(&drawn.window)
                .and_then(|surface| self.toplevels.get(surface))?;
            let rect = drawn.rect;
            let corner = Point::<f64, Logical>::from((rect.x, rect.y));
            // An X11 window's menus, topmost first, where the frame draws them, so that the
            // pointer lands on the X11 pixel drawn under it, as on the window.
            if let (Some(x11), Some(menus)) = (toplevel.x11(), &menus) {
                let window_corner = render::x11_surface_corner(
                    self.x11.geometry_offset(x11),
                    rect,
                    x11.scale,
                    output,
                );
                for menu in menus.with(drawn.window) {
                    let at = render::x11_offset_on(window_corner, menu.offset, x11.scale, output);
                    let origin = render::x11_menu_origin(&menu.surface, at, x11.scale, output);
                    if let Some(under) = origin.and_then(|origin| hit(&menu.surface, origin)) {
                        return Some(found(under));
                    }
                }
            }
            // Topmost first; a menu may overflow its window.
            let root = yuna_wayland::ObjectId::from_raw(toplevel.wl_surface().id());
            for popup in self.popups.of(&root).iter().rev() {
                let origin = corner + Point::from(popup.surface_corner());
                if let Some(under) = hit(&popup.shown, origin) {
                    return Some(found(under));
                }
            }
            let inside = location.x >= rect.x
                && location.x < rect.right()
                && location.y >= rect.y
                && location.y < rect.bottom();
            if !inside {
                return None;
            }
            let origin = self.window_origin(toplevel, rect, output);
            let (surface, origin) = hit(toplevel.wl_surface(), origin?)?;
            Some(Hit {
                surface,
                origin,
                x11: toplevel.x11().cloned(),
            })
        };
        let hit_windows = |windows: &[yuna_motion::Drawn]| {
            let shown = windows.iter().rev();
            shown
                .filter(|drawn| drawn.rect.overlaps(&output.rect))
                .find_map(hit_window)
        };
        let frame = self.motion.frame(output.id, at);
        if self.layer_shell.is_empty() {
            return hit_menu_over_windows().or_else(|| hit_windows(&frame.windows));
        }
        let stack = output.stack(&frame.windows);
        let hit_under_fullscreen =
            |layer: Layer| (!stack.covered).then(|| hit_layer(layer)).flatten();
        let hit_popups_under_fullscreen =
            |layers: &[Layer]| (!stack.covered).then(|| hit_popups_of(layers)).flatten();
        hit_popups_of(&[Layer::Overlay])
            .or_else(|| hit_layer(Layer::Overlay))
            .or_else(hit_menu_over_windows)
            .or_else(|| hit_windows(stack.over_top))
            .or_else(|| hit_popups_under_fullscreen(&[Layer::Top]))
            .or_else(|| hit_under_fullscreen(Layer::Top))
            .or_else(|| hit_popups_under_fullscreen(&[Layer::Background, Layer::Bottom]))
            .or_else(|| hit_windows(stack.under_top))
            .or_else(|| hit_under_fullscreen(Layer::Bottom))
            .or_else(|| hit_under_fullscreen(Layer::Background))
    }

    /// Where the surface of the window `toplevel` has its origin when the window is drawn at `rect`
    /// on `output`: for an X11 window, by Yuna's own element, so that the X11 pixel the pointer
    /// lands on, its position times XWayland's scale, is the one drawn under it
    /// (`render/x11_surface.rs`).
    fn window_origin(
        &self,
        toplevel: &Toplevel,
        rect: Rect,
        output: &OutputState,
    ) -> Option<Point<f64, Logical>> {
        let Some(x11) = toplevel.x11() else {
            let corner = Point::<f64, Logical>::from((rect.x, rect.y));
            return Some(corner - toplevel.geometry.loc.to_f64());
        };
        let geometry_offset = self.x11.geometry_offset(x11);
        render::x11_surface_origin(&x11.surface, geometry_offset, rect, x11.scale, output)
    }

    /// Where `surface` has its origin as it is drawn now, in the layout's logical coordinates, as
    /// [`State::hit_test`] finds it. None for an X11 menu, and for what no output shows.
    pub(crate) fn surface_origin(&self, surface: &WlSurface) -> Option<Point<f64, Logical>> {
        let mut in_root = Point::<i32, Logical>::default();
        let mut root = surface.clone();
        loop {
            let view = with_renderer_surface_state(&root, |state| state.view()).flatten();
            in_root += view?.offset;
            match get_parent(&root) {
                Some(parent) => root = parent,
                None => break,
            }
        }
        Some(self.root_origin(&root)? + in_root.to_f64())
    }

    /// [`State::surface_origin`], for the root of a surface's tree.
    fn root_origin(&self, root: &WlSurface) -> Option<Point<f64, Logical>> {
        let id = yuna_wayland::ObjectId::from_raw(root.id());
        if let Some(output) = self.session_lock.output_of(&id) {
            let corner = self.outputs[self.output_index(output)?].rect;
            return Some((corner.x, corner.y).into());
        }
        if let Some(output) = self.layer_shell.output_of(&id) {
            let output = &self.outputs[self.output_index(output)?];
            let layers = [Layer::Overlay, Layer::Top, Layer::Bottom, Layer::Background];
            let mut mapped = layers
                .into_iter()
                .flat_map(|layer| self.mapped_layers_on(output.id, layer));
            let (_, (x, y)) = mapped.find(|(surface, _)| surface == root)?;
            let origin = (output.rect.x + f64::from(x), output.rect.y + f64::from(y));
            return Some(origin.into());
        }
        let window = self.window_of_surface(root)?;
        if window != *root
            && self
                .layer_shell
                .is_layer_surface(&yuna_wayland::ObjectId::from_raw(window.id()))
        {
            let corner = Point::from(self.popups.get(&id)?.surface_corner());
            return Some(self.root_origin(&window)? + corner);
        }
        let toplevel = self.toplevels.get(&window.id())?;
        let output = &self.outputs[self.output_index(toplevel.shown_on?)?];
        let at = output.motion_read_at(self.clock.now());
        let frame = self.motion.frame(output.id, at);
        let mut drawn = frame.windows.iter();
        let rect = drawn
            .find(|drawn| Some(drawn.window) == toplevel.window)?
            .rect;
        if window == *root {
            return self.window_origin(toplevel, rect, output);
        }
        let popup = self.popups.get(&id)?;
        let corner = Point::<f64, Logical>::from((rect.x, rect.y));
        Some(corner + Point::from(popup.surface_corner()))
    }

    /// Puts the seat's pointer on what is under it as drawn now, after windows or outputs changed:
    /// its clients are told only of what changed. One that no output of the seat holds any more
    /// moves to the closest place on them.
    pub(crate) fn refresh_pointer_focus(&mut self) {
        let Some(place) = self.pointer_place() else {
            return;
        };
        if let Some(data) = self.seat_mut() {
            data.looks_again = false;
        }
        match self.closest_on_seat(place) {
            Some(on_seat) if self.output_at(place).is_none() => {
                self.move_pointer(on_seat);
            }
            _ => self.look_again(),
        }
    }

    /// At the round's end: puts the seat's pointer on what is under it, if what is shown changed since
    /// it last looked, but while windows move there, as [`State::focus_keyboard`] says.
    pub(crate) fn pointer_follows_changes(&mut self) {
        if self.seat().is_some_and(|data| data.looks_again) && !self.pointer_in_motion() {
            self.refresh_pointer_focus();
        }
    }

    /// Moves the seat's pointer to `location`, in the layout's logical coordinates; to the place where
    /// it is, its clients are told of a motion again.
    pub(crate) fn move_pointer(&mut self, location: Point<f64, Logical>) {
        let device = self.serving.input_device;
        if let Some(data) = self.seat_mut() {
            data.pointer_moved = true;
        }
        self.x11_drag_moves(location);
        let place = yuna_types::Point {
            x: location.x,
            y: location.y,
        };
        let moved = self.with_seat(|input, space, stamps, out| {
            input.handle(device, Act::Move(place), stamps.next(), space, out)
        });
        debug_assert!(!matches!(moved, Some(Err(_))), "no motion is refused");
    }

    /// Moves the seat's pointer to (`x`, `y`), logical units from the top-left corner of `output`,
    /// one of the seat's, or of its first output. Refused for a place off that output.
    pub(crate) fn pointer_move(
        &mut self,
        output: Option<OutputId>,
        x: f64,
        y: f64,
    ) -> Result<(), Error> {
        self.check_is_agents()?;
        let place = self.place_on_output(output, (x, y))?;
        self.record_input(InputKind::Motion);
        self.move_pointer(on_layout(place));
        Ok(())
    }

    /// The place, in the layout's logical coordinates, of (`x`, `y`), logical units from the top-left
    /// corner of `output`, one of the seat's, or of its first output. Refused for a place off that
    /// output.
    pub(crate) fn place_on_output(
        &self,
        output: Option<OutputId>,
        (x, y): (f64, f64),
    ) -> Result<yuna_types::Point, Error> {
        let seat = self.seat_id();
        let output = match output {
            Some(output) => output,
            None => *self
                .layout
                .outputs(seat)
                .map_err(|e| Error::Layout(refusal(e).to_string()))?
                .first()
                .ok_or_else(|| Error::Refused(format!("seat {} has no output", seat.0)))?,
        };
        let rect = self
            .outputs
            .iter()
            .find(|candidate| candidate.id == output && candidate.seat == seat)
            .map(|candidate| candidate.rect)
            .ok_or_else(|| Error::Refused(format!("seat {} has no output {}", seat.0, output.0)))?;
        let on_output = |value: f64, side: f64| value.is_finite() && value >= 0.0 && value < side;
        if !on_output(x, rect.w) || !on_output(y, rect.h) {
            return Err(Error::Refused(format!(
                "({x}, {y}) is off output {}, of {} × {} logical units",
                output.0, rect.w, rect.h
            )));
        }
        Ok(yuna_types::Point {
            x: rect.x + x,
            y: rect.y + y,
        })
    }

    /// Moves the seat's pointer to `location`, in the layout's logical coordinates. Refused for a
    /// place on none of the seat's outputs.
    pub(crate) fn pointer_move_to(&mut self, location: Point<f64, Logical>) -> Result<(), Error> {
        let seat = self.seat_id();
        self.check_is_agents()?;
        if self.output_at(location).is_none() {
            return Err(Error::Refused(format!(
                "({}, {}) is on none of seat {}'s outputs",
                location.x, location.y, seat.0
            )));
        }
        self.record_input(InputKind::Motion);
        self.move_pointer(location);
        Ok(())
    }

    /// Where the seat's pointer is, in the layout's logical coordinates; one that never moved is
    /// at its seat's first output's top-left corner, where a relative motion starts from.
    pub(crate) fn pointer_location(&self) -> Result<Point<f64, Logical>, Error> {
        let seat = self.seat_id();
        self.check_is_agents()?;
        if let Some(place) = self.pointer_place() {
            return Ok(place);
        }
        let first = self
            .layout
            .outputs(seat)
            .ok()
            .and_then(|outputs| outputs.first().copied())
            .and_then(|id| self.outputs.iter().find(|output| output.id == id))
            .ok_or_else(|| Error::Refused(format!("seat {} has no output", seat.0)))?;
        Ok(Point::from((first.rect.x, first.rect.y)))
    }

    /// The point of the seat's outputs closest to `location`, in the layout's logical coordinates,
    /// as wlroots keeps its cursor on its outputs; none for a seat without an output.
    pub(crate) fn closest_on_seat(
        &self,
        location: Point<f64, Logical>,
    ) -> Option<Point<f64, Logical>> {
        let seat = self.seat_id();
        // Inside an output's last unit, which `output_at` takes as on it.
        const INSIDE: f64 = 1e-3;
        self.outputs
            .iter()
            .filter(|output| output.seat == seat)
            .map(|output| {
                let rect = output.rect;
                let x = location.x.clamp(rect.x, rect.right() - INSIDE);
                let y = location.y.clamp(rect.y, rect.bottom() - INSIDE);
                Point::from((x, y))
            })
            .min_by(|a: &Point<f64, Logical>, b: &Point<f64, Logical>| {
                let distance = |p: &Point<f64, Logical>| {
                    (p.x - location.x).powi(2) + (p.y - location.y).powi(2)
                };
                distance(a).total_cmp(&distance(b))
            })
    }

    /// Presses or releases `button` of the seat's pointer where it is. A press focuses the window
    /// under it. A press of a button that the device acting holds, a release of one that it does
    /// not, and a press while the seat holds [`MAX_HELD_BUTTONS`] are refused.
    pub(crate) fn pointer_button(&mut self, button: u32, pressed: bool) -> Result<(), Error> {
        self.check_is_agents()?;
        self.focus_what_is_drawn();
        let act = Act::Button { button, pressed };
        self.run_act(act, InputKind::Button)?;
        if pressed {
            // Before the client is told of the press: the layer surface or the window clicked takes
            // the keyboard first.
            self.focus_what_is_pressed(self.pointer_surface());
        }
        self.deliver();
        if !pressed {
            self.after_a_release();
        }
        Ok(())
    }

    /// Once the seat's pointer let a button go: with none left, an X11 program's drag is released.
    pub(crate) fn after_a_release(&mut self) {
        let rules = self.seat().and_then(|data| data.rules.as_ref());
        if rules.is_some_and(|rules| rules.seat().buttons().next().is_none()) {
            self.drag_released();
        }
    }

    /// A button was just pressed, or a finger put down, on `pressed`, or on nothing: its layer surface
    /// or its window is focused; while the session is locked, the lock surface.
    pub(crate) fn focus_what_is_pressed(&mut self, pressed: Option<WlSurface>) {
        let seat = self.seat_id();
        if self.is_locked() {
            if let Some(pressed) = pressed {
                self.lock_pressed(&tree_root(&pressed));
            }
            return;
        }
        let root = pressed.as_ref().and_then(|it| self.window_of_surface(it));
        let root = root.filter(|root| {
            self.layer_shell
                .is_layer_surface(&yuna_wayland::ObjectId::from_raw(root.id()))
        });
        if let Some(root) = root {
            self.layer_shell_clicked(&root);
            return;
        }
        if self.layer_shell.clear_on_demand_focus() {
            self.focus_keyboard();
        }
        let window = pressed
            .as_ref()
            .and_then(|surface| self.window_of_surface(surface));
        let window = window.and_then(|root| self.toplevels.get(&root.id())?.window);
        if let Some(id) = window
            && self.layout.focused(seat) != Some(id)
        {
            match self.layout.focus_window(id) {
                Ok(()) => self.mark_layout_changed(Change::Animated),
                Err(error) => {
                    tracing::debug!(error = %refusal(error), window = id.0, "focus refused")
                }
            }
        }
    }

    /// Before a button or a scroll of the seat's pointer, while windows move under it: puts its
    /// focus on what is drawn under it now, so that the event reaches what the screen shows
    /// there. At rest its focus is current already.
    fn focus_what_is_drawn(&mut self) {
        if self.pointer_in_motion() {
            self.refresh_pointer_focus();
        }
    }

    /// Scrolls the seat's wheel by `dx` and `dy` steps where the pointer is: positive is right and
    /// down. Refused past [`MAX_SCROLL_STEPS`] on an axis, and for no step at all.
    pub(crate) fn pointer_scroll(&mut self, dx: f64, dy: f64) -> Result<(), Error> {
        self.check_is_agents()?;
        let valid = |steps: f64| steps.is_finite() && steps.abs() <= MAX_SCROLL_STEPS;
        if !valid(dx) || !valid(dy) || (dx == 0.0 && dy == 0.0) {
            return Err(Error::Refused(format!(
                "a scroll takes 1 to {MAX_SCROLL_STEPS} steps on an axis"
            )));
        }
        let axis = |steps: f64| AxisScroll {
            value: steps * SCROLL_STEP,
            steps_120: (steps * 120.0).round() as i32,
            ..AxisScroll::default()
        };
        self.scroll(Scroll {
            source: Some(ScrollSource::Wheel),
            horizontal: axis(dx),
            vertical: axis(dy),
        })
    }

    /// Sends `scroll` to what the seat's pointer is on as drawn now.
    pub(crate) fn scroll(&mut self, scroll: Scroll) -> Result<(), Error> {
        self.focus_what_is_drawn();
        self.run_act(Act::Scroll(scroll), InputKind::Scroll)?;
        self.deliver();
        Ok(())
    }

    /// The window that takes the pointer at (`x`, `y`) of `output`, in logical units from its
    /// corner, itself or a popup of it; none where no window does, nor for a menu over no window.
    pub(crate) fn window_at(&self, output: OutputId, (x, y): (f64, f64)) -> Option<WindowId> {
        let shown = self.outputs.iter().find(|shown| shown.id == output)?;
        let location = Point::from((shown.rect.x + x, shown.rect.y + y));
        let hit = self.hit_test(location, true)?;
        let root = self.window_of_surface(&hit.surface)?;
        self.toplevels.get(&root.id())?.window
    }

    /// Where the seat's pointer is, and what it is on.
    pub(crate) fn describe_pointer(&self) -> PointerDescription {
        let nowhere = PointerDescription {
            output: None,
            x: 0.0,
            y: 0.0,
            window: None,
            surface_position: None,
            cursor: "default",
            buttons: Vec::new(),
        };
        let Some(data) = self.seat() else {
            return nowhere;
        };
        let Some(rules) = data.rules.as_ref().map(|rules| rules.seat()) else {
            return nowhere;
        };
        let place = rules.place();
        let output = self.output_under_pointer();
        let window = self
            .pointer_surface()
            .and_then(|surface| self.window_showing(&surface));
        let cursor = match data.protocol.cursor() {
            Cursor::Hidden => "hidden",
            Cursor::Named(name) => name,
            Cursor::Surface { .. } => "surface",
        };
        PointerDescription {
            output: output.map(|output| output.id),
            x: place.x - output.map_or(0.0, |output| output.rect.x),
            y: place.y - output.map_or(0.0, |output| output.rect.y),
            window,
            surface_position: rules.pointer_on().map(|on| (on.at.x, on.at.y)),
            cursor,
            buttons: rules.buttons().collect(),
        }
    }

    /// The window the seat's keyboard is on, or the window of the popup it is on.
    pub(crate) fn keyboard_window(&self) -> Option<WindowId> {
        self.window_showing(&self.keyboard_surface()?)
    }

    /// The window that `surface` is part of, by its subsurfaces or a popup of it.
    pub(crate) fn window_showing(&self, surface: &WlSurface) -> Option<WindowId> {
        let root = self.window_of_surface(surface)?;
        self.toplevels.get(&root.id())?.window
    }

    /// The keycode of the key XKB names `name` ("Return", "a", "F5") on the seat's keymap
    /// (`SeatKeymap::key_named`): in the keyboard's group first, a key that types that keysym
    /// alone, else the key of the chord that types it with the fewest keys held. It is pressed
    /// alone: a tap names the modifiers it holds.
    pub(crate) fn keycode_of(&self, name: &str) -> Result<Keycode, Error> {
        let (keymap, start) = self.typing()?;
        let keysym = Keysym::named(name)
            .ok_or_else(|| Error::Refused(format!("no key is named {name:?}")))?;
        keymap.key_named(keysym, start.group).ok_or_else(|| {
            Error::Refused(format!(
                "the seat's keymap has no key {name:?}; type text with `type`"
            ))
        })
    }

    /// The key a release of `name` lets go: the held key, lowest first, that types that keysym
    /// in any group, so that a key pressed in one group is released after another is locked;
    /// else the key [`State::keycode_of`] names, which the release then finds not held.
    pub(crate) fn held_keycode_of(&self, name: &str) -> Result<Keycode, Error> {
        let (keymap, _) = self.typing()?;
        if let Some(keysym) = Keysym::named(name) {
            let mut held: Vec<Keycode> = self.held_keycodes().into_iter().collect();
            held.sort_by_key(|key| key.raw());
            if let Some(key) = held.into_iter().find(|&key| keymap.carries(key, keysym)) {
                return Ok(key);
            }
        }
        self.keycode_of(name)
    }

    /// The keymap of the seat's own, and the state that it is in, whichever keyboard is in
    /// use.
    fn typing(&self) -> Result<(&SeatKeymap, Modifiers), Error> {
        let seat = self.seat_id();
        self.check_is_agents()?;
        let data = self.seat();
        data.and_then(|data| Some((&data.keymap, data.rules.as_ref()?.input.own_modifiers())))
            .ok_or_else(|| Error::Refused(format!("no agent seat {}", seat.0)))
    }

    /// The keys held on the seat's own keymap.
    fn held_keycodes(&self) -> HashSet<Keycode> {
        let rules = self.seat().and_then(|data| data.rules.as_ref());
        let keys = rules.map(|rules| rules.input.own_keys());
        let keys = keys.unwrap_or_default().into_iter();
        keys.map(|key| Keycode::new(key + XKB_KEYCODES_FROM))
            .collect()
    }

    /// Presses or releases `key` on the seat's keyboard, to the surface it is on, read with the
    /// keymap of the device acting. A press of a key that it holds, or a release of one that it does
    /// not, is refused, and a press past [`MAX_HELD_KEYS`] or of a key that the keymap names none
    /// for: such a key types nothing, and would only fill what the seat holds.
    pub(crate) fn key(&mut self, key: Keycode, pressed: bool) -> Result<(), Error> {
        self.check_is_agents()?;
        let Some(code) = key.raw().checked_sub(XKB_KEYCODES_FROM) else {
            return Err(Error::Refused(no_such_key(key)));
        };
        self.run_act(Act::Key { key: code, pressed }, InputKind::Key)?;
        self.deliver();
        Ok(())
    }

    /// Presses or releases the key of Linux's code `code`, as [`State::key`]: XKB numbers it 8
    /// higher.
    pub(crate) fn key_code(&mut self, code: u32, pressed: bool) -> Result<(), Error> {
        let keycode = code
            .checked_add(XKB_KEYCODES_FROM)
            .ok_or_else(|| Error::Refused(format!("no key has the code {code}")))?;
        self.key(Keycode::new(keycode), pressed)
    }

    /// Puts `modifiers` in effect on the keyboard of the device acting, read with its keymap.
    pub(crate) fn set_modifiers(&mut self, modifiers: Modifiers) -> Result<(), Error> {
        self.run_act(Act::Modifiers(modifiers), InputKind::Modifiers)?;
        self.deliver();
        Ok(())
    }

    /// Taps `combination` on the seat's keyboard: keys joined by `+`, the last one pressed while
    /// the others are held ("ctrl+shift+t", "Return"). Besides XKB's names, `ctrl`, `shift`,
    /// `alt`, `super` and `altgr` name the left modifiers. Each key is pressed in order, then
    /// released in the reverse order. Refused, with nothing pressed, for a name no key has, a
    /// key named twice, or a key held already; a key that fails to press or release leaves no
    /// key of the tap held ([`tap_in_order`]).
    pub(crate) fn tap_keys(&mut self, combination: &str) -> Result<(), Error> {
        let mut keys = Vec::new();
        for name in combination.split('+') {
            let name = match name.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => "Control_L",
                "shift" => "Shift_L",
                "alt" => "Alt_L",
                "super" | "logo" | "meta" | "win" => "Super_L",
                "altgr" => "ISO_Level3_Shift",
                _ => name,
            };
            let key = self.keycode_of(name)?;
            if keys.contains(&key) {
                return Err(Error::Refused(format!("{combination:?} names a key twice")));
            }
            keys.push(key);
        }
        let held = self.held_keycodes();
        if keys.iter().any(|key| held.contains(key)) {
            return Err(Error::Refused(format!(
                "a key of {combination:?} is held already"
            )));
        }
        tap_in_order(&keys, |key, pressed| self.key(key, pressed))
    }

    /// Types `text` on the seat's keyboard, to the surface it is on: each character by its keys in
    /// the seat's keymap, the keys that pick its level or lock its group first, the group the
    /// keyboard had locked again at the end. A text one of whose characters has no key is
    /// committed whole to the text field enabled there, its control characters apart; with none,
    /// that character is typed through an injected keymap. Text being composed in that field is
    /// cleared first, as an input method's commit replaces it. Refused, with nothing typed, past
    /// [`MAX_TYPED`] characters, for a character that is no keysym, and when a key the text
    /// needs is held. A key that fails midway stops the typing; the group it started in is
    /// locked again, if the keymap leads back there, before the error is returned.
    pub(crate) fn type_text(&mut self, text: &str) -> Result<(), Error> {
        self.check_is_agents()?;
        if text.chars().count() > MAX_TYPED {
            return Err(Error::Refused(format!(
                "a call types {MAX_TYPED} characters at most"
            )));
        }
        let held = self.held_keycodes();
        let (steps, start_group) = self.typing_steps(text, &held)?;
        // Checked before anything is pressed, so that a refusal types nothing and leaves no key
        // held.
        let needs_held = steps.iter().any(|step| match step {
            Typed::Keys(chord) => chord.iter().any(|key| held.contains(key)),
            Typed::Committed(_) | Typed::Injected(_) => false,
        });
        if needs_held {
            return Err(Error::Refused(
                "a key the text needs is held: release it first".to_owned(),
            ));
        }
        if !text.is_empty() && self.text_field_enabled() {
            self.compose_text("")?;
        }
        // The characters typed by their keys since the last flush; a run committed or injected
        // flushes after each of its pieces.
        let mut keyed = 0;
        for step in steps {
            if matches!(step, Typed::Keys(_)) {
                if keyed == TYPED_BETWEEN_FLUSHES {
                    self.flush_clients();
                    keyed = 0;
                }
                keyed += 1;
            } else {
                // What the keys sent goes out before the run's first piece, which nears 4 KiB.
                if keyed > 0 {
                    self.flush_clients();
                }
                keyed = 0;
            }
            let done = match step {
                Typed::Keys(chord) => tap_in_order(&chord, |key, pressed| self.key(key, pressed)),
                Typed::Committed(text) => self.commit_text(&text),
                Typed::Injected(keysyms) => {
                    self.inject_keysyms(&keysyms);
                    Ok(())
                }
            };
            if let Err(error) = done {
                self.lock_group_again(start_group);
                return Err(error);
            }
        }
        Ok(())
    }

    /// Types `keysyms` on a keyboard whose keymap has a key for each, to the surface the seat's
    /// keyboard is on.
    fn inject_keysyms(&mut self, keysyms: &[Keysym]) {
        let seat = self.seat_id();
        self.record_input(InputKind::Text);
        for chunk in keysyms.chunks(INJECTED_BETWEEN_FLUSHES) {
            let Some((keymap, keys)) = GivenKeymap::typing(chunk) else {
                tracing::warn!(
                    seat = seat.0,
                    "characters are not typed: no keymap for them"
                );
                continue;
            };
            self.with_seat(|input, space, stamps, out| {
                input.give_keymap(TYPING_DEVICE, Some(&keymap), || stamps.next(), out);
                for key in keys {
                    for pressed in [true, false] {
                        let act = Act::Key { key, pressed };
                        let typed = input.handle(TYPING_DEVICE, act, stamps.next(), space, out);
                        if let Err(error) = typed {
                            tracing::debug!(%error, "a character is not typed");
                        }
                    }
                }
            });
            // Apart: the keymap is there for the clients until the events above are carried out.
            self.with_seat(|input, _, stamps, out| {
                input.give_keymap(TYPING_DEVICE, None, || stamps.next(), out);
            });
            self.flush_clients();
        }
    }

    /// After a key failed midway through typing, locks `group` again on the seat's keyboard, from
    /// the state it is in now, if the keymap leads there; a key that fails here leaves it as it
    /// is, logged.
    fn lock_group_again(&mut self, group: u32) {
        let seat = self.seat_id();
        let typing = self.typing().ok();
        let back = typing.and_then(|(keymap, now)| keymap.chords_to_group(now, group));
        let Some(chords) = back else {
            tracing::warn!(
                seat = seat.0,
                group,
                "typing failed, and no way back to its group"
            );
            return;
        };
        for chord in chords {
            if let Err(error) = tap_in_order(&chord, |key, pressed| self.key(key, pressed)) {
                tracing::warn!(%error, seat = seat.0, group, "typing failed, its group stays");
                return;
            }
        }
    }

    /// What typing `text` on the seat does, step by step, from the keyboard's state with `held`
    /// pressed, its committed or injected characters grouped, and the group typing starts in.
    /// When the keymap's switches lead back to that group from nowhere typing ends, typing ends
    /// in another, logged.
    fn typing_steps(
        &self,
        text: &str,
        held: &HashSet<Keycode>,
    ) -> Result<(Vec<Typed>, u32), Error> {
        let seat = self.seat_id();
        let text_field = self.text_field_enabled();
        let (keymap, start) = self.typing()?;
        // Whole, or not at all: Qt takes a commit at once and the keys sent before it later, so that
        // a text sent in both ways would arrive in another order.
        let mut probe = KeyPlanner::new(keymap, start, held);
        let commits = text_field
            && text.chars().any(|character| {
                !character.is_control() && probe.chords_for(Keysym::of_char(character)).is_none()
            });
        let mut planner = KeyPlanner::new(keymap, start, held);
        let mut steps: Vec<Typed> = Vec::new();
        for character in text.chars() {
            let keysym = Keysym::of_char(character);
            if keysym == Keysym::NO_SYMBOL {
                return Err(Error::Refused(format!(
                    "{character:?} cannot be typed: it has no keysym"
                )));
            }
            let chords = if commits && !character.is_control() {
                None
            } else {
                planner.chords_for(keysym)
            };
            match chords {
                Some(chords) => steps.extend(chords.into_iter().map(Typed::Keys)),
                None if text_field => match steps.last_mut() {
                    Some(Typed::Committed(committed)) => committed.push(character),
                    _ => steps.push(Typed::Committed(character.to_string())),
                },
                None => match steps.last_mut() {
                    Some(Typed::Injected(keysyms)) => keysyms.push(keysym),
                    _ => steps.push(Typed::Injected(vec![keysym])),
                },
            }
        }
        let start_group = planner.start_group();
        match planner.finish() {
            Some(back) => steps.extend(back.into_iter().map(Typed::Keys)),
            None => tracing::warn!(
                seat = seat.0,
                group = start_group,
                "typing ends with another group locked: no way back"
            ),
        }
        Ok((steps, start_group))
    }

    /// Releases every key and button that the seat's agent holds and lifts its fingers, as when it
    /// lets go: before its seat closes.
    pub(crate) fn release_held_input(&mut self) {
        for device in [TYPING_DEVICE, AGENTS_DEVICE] {
            self.device_gone(device);
        }
    }

    /// `device` is gone: what it held on the seat is released.
    pub(crate) fn device_gone(&mut self, device: Device) {
        let released = self.with_seat(|input, space, stamps, out| {
            let held_a_button = !input.seat().buttons_of(device).is_empty();
            input.device_gone(device, || stamps.next(), space, out);
            held_a_button
        });
        if released == Some(true) {
            self.after_a_release();
        }
    }
}

/// Why the seat's rules refused `act`, as the agent that asked it is told.
fn why_refused(act: Act, refusal: InputRefusal) -> String {
    match (refusal, act) {
        (InputRefusal::NoSuchKey(key), _) => {
            no_such_key(Keycode::new(key.saturating_add(XKB_KEYCODES_FROM)))
        }
        (InputRefusal::Seat(Refusal::HeldAlready), Act::Button { button, .. }) => {
            format!("button {button:#x} is held already")
        }
        (InputRefusal::Seat(Refusal::NotHeld), Act::Button { button, .. }) => {
            format!("button {button:#x} is not held")
        }
        (InputRefusal::Seat(Refusal::TooMany), Act::Button { .. }) => {
            format!("a seat's pointer holds {MAX_HELD_BUTTONS} buttons at most")
        }
        (InputRefusal::Seat(Refusal::HeldAlready), _) => "that key is held already".to_owned(),
        (InputRefusal::Seat(Refusal::NotHeld), _) => "that key is not held".to_owned(),
        (InputRefusal::Seat(Refusal::TooMany), _) => {
            format!("a seat holds {MAX_HELD_KEYS} keys at most")
        }
        (refusal, _) => refusal.to_string(),
    }
}

fn no_such_key(key: Keycode) -> String {
    format!("the keymap has no key of keycode {}", key.raw())
}

/// Presses `keys` in order, then releases them in the reverse order, each through `key` (the key,
/// and whether it is pressed). When one fails to press or release, every key the tap still holds
/// is released, in the reverse order, each even if another fails, before the first error is
/// returned: a tap that fails leaves no key held.
fn tap_in_order(
    keys: &[Keycode],
    mut key: impl FnMut(Keycode, bool) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut result = Ok(());
    let mut held = Vec::with_capacity(keys.len());
    for &pressed in keys {
        if let Err(error) = key(pressed, true) {
            result = Err(error);
            break;
        }
        held.push(pressed);
    }
    while let Some(released) = held.pop() {
        if let Err(error) = key(released, false)
            && result.is_ok()
        {
            result = Err(error);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tap's keys pressed and released through a keyboard that fails the call numbered
    /// `failing` (from 0), if any: returns the tap's result and the calls made, each a key and
    /// whether it is pressed.
    fn tap(keys: &[u32], failing: Option<usize>) -> (Result<(), Error>, Vec<(u32, bool)>) {
        let keys: Vec<Keycode> = keys.iter().map(|&raw| Keycode::new(raw)).collect();
        let mut calls = Vec::new();
        let result = tap_in_order(&keys, |key, pressed| {
            let call = calls.len();
            calls.push((key.raw(), pressed));
            if Some(call) == failing {
                Err(Error::Keyboard(format!("call {call} fails")))
            } else {
                Ok(())
            }
        });
        (result, calls)
    }

    #[test]
    fn a_tap_presses_in_order_and_releases_in_reverse() {
        let (result, calls) = tap(&[37, 50, 28], None);
        assert!(result.is_ok());
        assert_eq!(
            calls,
            [
                (37, true),
                (50, true),
                (28, true),
                (28, false),
                (50, false),
                (37, false)
            ]
        );
    }

    /// The third key fails to press: the two held are released, and the press's error returned.
    #[test]
    fn a_key_that_fails_to_press_releases_those_pressed_before() {
        let (result, calls) = tap(&[37, 50, 28], Some(2));
        assert!(
            matches!(&result, Err(Error::Keyboard(why)) if why == "call 2 fails"),
            "{result:?}"
        );
        assert_eq!(
            calls,
            [(37, true), (50, true), (28, true), (50, false), (37, false)]
        );
    }

    /// The first key fails: nothing was pressed, nothing is released.
    #[test]
    fn a_first_key_that_fails_releases_nothing() {
        let (result, calls) = tap(&[37, 50], Some(0));
        assert!(result.is_err());
        assert_eq!(calls, [(37, true)]);
    }

    /// The middle key fails to release: the first is released all the same, and the release's
    /// error returned.
    #[test]
    fn a_key_that_fails_to_release_leaves_the_others_released() {
        let (result, calls) = tap(&[37, 50, 28], Some(4));
        assert!(
            matches!(&result, Err(Error::Keyboard(why)) if why == "call 4 fails"),
            "{result:?}"
        );
        assert_eq!(
            calls,
            [
                (37, true),
                (50, true),
                (28, true),
                (28, false),
                (50, false),
                (37, false)
            ]
        );
    }
}
