//! Checks `yuna-seat`'s rules and `yuna-input`'s keyboards, in the tests, against Smithay's seat, which Yuna's clients are served
//! by until M2.12e: whatever differs fails the test, with what differs
//! ([the rules](../../../docs/rules/seat.md)).
//!
//! A [`yuna_input::Input`] is told all that Smithay's is, at the same moments ([`Did`]), and asks what
//! is under a place of the same hit test. After each step both must agree on: the pointer's place, the
//! surface that it is on and, with no button held, the place in it; the one that a drag is over; the one that the keyboard is on; the
//! topmost popup that grabs the seat; the keys and the buttons held; the modifiers; who was sent a
//! press or a release; the keymap that a press is read with; and whether a drag or a popup's grab was given.
//!
//! What the clients are told, event by event, is compared in `references/seat`, where nothing else
//! stands between them.

use std::collections::{BTreeSet, VecDeque};
use std::fmt::Debug;
use std::fs::File;

use smithay::input::keyboard::{KeyboardSource, Keycode, KeymapFile, KeymapFileId};
use smithay::utils::{Logical, Point as Place, Serial};
use wayland_server::Resource;
use wayland_server::protocol::wl_surface::WlSurface;
use yuna_input::{Act, GivenKeymap, Input, InputRefusal, KeyboardLayout, SeatKeymap};
use yuna_seat::{
    Device, DragId, DragRequest, Event, KeyboardId, KeyboardTarget, Modifiers, Origin,
    PopupRefusal, PopupRequest, Refusal, Space, Stamp, Target,
};
use yuna_types::{ClientId, Point, SeatId, SurfaceId};

use crate::frame_record::InputDevice;
use crate::input::window_of_surface;
use crate::popups::{is_tracked, popup_toplevel};
use crate::seats::SeatData;
use crate::selection::DragSource;
use crate::state::State;

/// When the seat's rules are compared with Smithay's seat ([`Config::check_seat`]).
///
/// [`Config::check_seat`]: crate::Config::check_seat
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CheckSeat {
    /// Outside the tests.
    #[default]
    Never,
    /// At each input, the listed differences and what follows from them apart.
    Always,
    /// Until the first listed difference.
    UntilListed,
}

/// Where `yuna-seat` differs from Smithay's seat, as Yuna uses it, on purpose
/// ([the rules](../../../docs/rules/seat.md)). A story of the headless tests shows each, and asks
/// [`Compositor::seat_differences`](crate::Compositor::seat_differences) for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SeatDifference {
    /// A press with no motion since the last button was released goes to what is under the pointer:
    /// `yuna-seat` looks at the release, Smithay at the next motion.
    LooksAtTheRelease,
    /// A release whose press the client under the pointer was not sent goes to nobody, as does one
    /// whose press was on a surface that is gone: Smithay sends that one to the surface's client if
    /// Yuna has not looked under the pointer since.
    ReleaseWithoutItsPress,
    /// A button that two devices hold is released by the last that lets it go, not by the first.
    ButtonOfTwoDevices,
    /// A drag may start from a menu that grabs the seat, or from the press under which one opened,
    /// closed since or not. The menu keeps the keyboard and closes at a press elsewhere, where
    /// Smithay's lets go of it and leaves it open.
    DragFromAMenu,
    /// A drag starts from the button that holds the pointer, still held: Smithay's from one released
    /// too, while another is held, and from whichever opened the menu that is open.
    DragOfAnotherButton,
    /// A drag ends as the surface it started from goes, not at the next motion or button; one asked
    /// from a press on a surface gone is refused, not given to be cancelled then.
    DragEndsWithItsSurface,
    /// A drag leaves a window that closes or moves from under it at once, not at the next motion.
    DragOverWhatWent,
    /// A popup on one that does not grab the seat takes no grab.
    PopupOverOneWithoutGrab,
    /// A press that closes menus holds the pointer as any other, and is remembered as sent to the
    /// client it goes to: Smithay's holds nothing, and Yuna remembers it as sent to nobody.
    PressThatClosesMenus,
    /// A key that another device still holds, or that its device did not hold, is not remembered as
    /// sent: the client was not sent it.
    KeyNotSent,
    /// A menu opened on another may name what that one named.
    MenuOfItsMenusSerial,
    /// A menu that opens while a button is held takes the pointer from it, at once. Where nothing of
    /// its program is, the button's release goes to nobody, and the next press closes the menu:
    /// Smithay's sees at the next motion what is there, and the program has both.
    MenuUnderAHeldButton,
    /// Each keymap that a device brings has its keys, though another brought the same: Smithay's
    /// keyboard keeps those of a keymap on the next.
    KeysOfAKeymap,
    /// Each has its modifiers and its group too, which wait for it: Smithay's start anew with another
    /// keymap, and stay with the same.
    ModifiersOfAKeymap,
    /// The seat's layout changes while a virtual keyboard's keymap is in use: the clients keep that
    /// one until a key of the seat's own, where Smithay's one keyboard gives them the layout at once.
    LayoutUnderAKeymap,
    /// A virtual keyboard that goes takes back what it asked alone, its group too, and what was
    /// locked on the keymap that it brought: Yuna takes all the modifiers it asked, and leaves the
    /// rest.
    ModifiersOfADeviceGone,
}

/// What Smithay's seat was just told.
#[derive(Debug)]
pub(crate) enum Did<'a> {
    /// The pointer moved, or something under it did, and was given `focus`.
    Moved {
        focus: Option<&'a (WlSurface, Place<f64, Logical>)>,
    },
    /// Yuna looked again under the pointer, and found nothing new.
    Looked,
    Button {
        button: u32,
        pressed: bool,
        serial: Serial,
    },
    /// A client asked for a drag, which was `given` or not.
    Drag {
        source: &'a DragSource,
        origin: &'a WlSurface,
        serial: Serial,
        given: bool,
    },
    DragCancelled,
    /// A popup asks for a grab.
    PopupAsked {
        popup: &'a WlSurface,
        parent: &'a WlSurface,
        root: &'a WlSurface,
        serial: Serial,
    },
    /// Yuna gave it, or dismissed the popup.
    PopupAnswered,
    /// The keyboard goes to `window`, or to a popup of it, with the serial `entered` if it moves.
    Keyboard {
        window: Option<&'a WlSurface>,
        entered: Option<Serial>,
    },
    Key {
        source: KeyboardSource,
        key: Keycode,
        pressed: bool,
        serial: Serial,
    },
    /// A virtual keyboard asked these modifiers.
    Modifiers {
        source: KeyboardSource,
        asked: Modifiers,
    },
    /// The seat took a layout, another or the same again.
    Layout,
    /// A virtual keyboard is gone.
    KeyboardGone {
        source: KeyboardSource,
    },
}

/// Yuna's rules, beside Smithay's seat.
pub(crate) struct SeatCheck {
    when: CheckSeat,
    input: Input,
    names: Names,
    /// The keymap that Smithay's keyboard has, as Yuna reads a client's.
    keymap: (KeymapFileId, GivenKeymap),
    /// The seat's own.
    own: KeymapFileId,
    /// The devices that brought theirs.
    brought: Vec<(Device, KeymapFileId)>,
    /// Why the modifiers may differ, and where, until they no longer do. Nowhere said: where they do
    /// at the first step on the keymap that both have.
    modifiers_apart: Option<(SeatDifference, Option<Modifiers>)>,
    /// What each virtual keyboard asked last.
    modifiers_asked: Vec<(Device, Modifiers)>,
    /// Where the pointer was last sent, for as long as an X11 program's drag follows it.
    given: Option<Target>,
    /// The source of the drag in the hand.
    source: Option<DragSource>,
    /// The surface that Smithay's drag entered last.
    drag_over: Option<WlSurface>,
    /// The window of the popups that grab the seat.
    popups_root: Option<WlSurface>,
    /// The serial of the last call that has none of Smithay's, down from the greatest.
    serials: u32,
    /// The serial of the last `enter` of the keyboard, for `yuna-seat`.
    entered: u32,
    /// The serials of the keyboard's last `enter`s for the clients, and for `yuna-seat`: a menu may
    /// name one.
    enters: VecDeque<(u32, u32)>,
    /// The popup that asks for a grab, `yuna-seat`'s answer, and whether it names what the last one
    /// given named.
    asked: Option<(WlSurface, Result<(), PopupRefusal>, bool)>,
    /// What the last popup given a grab named.
    popup_serial: Option<u32>,
    /// Whether popups grabbed the seat as it asked.
    had_popups: bool,
    /// The serial of the press of each button held.
    serials_held: Vec<(u32, u32)>,
    /// The first of them, while one is held.
    first_press: Option<u32>,
    /// The first press held when a popup was last given a grab.
    press_under_a_menu: Option<u32>,
    /// Whether that popup took the pointer from a held button, and Yuna has not looked since.
    menu_took_the_pointer: bool,
    /// Whose surface was under the pointer when the menus last changed; none where it was not their
    /// program's, which alone has the pointer while they are open.
    menu_leaves_on: Option<ClientId>,
    /// The devices that hold the buttons.
    holders: Vec<(u32, Device)>,
    /// The keys that each device holds, by what it was seen to do.
    keys_pressed: Vec<(Device, u32)>,
    /// The buttons held whose press Smithay's seat sent, on which surface and to which client, until
    /// a drag takes them or the surface goes.
    pressed_on: Vec<(u32, SurfaceId, ClientId)>,
    /// The surface that the last drag given started from.
    dragged_from: Option<SurfaceId>,
    /// Whether Yuna is still to look under the pointer, where `yuna-seat` looked at once: a button
    /// was released, a drag started or ended, a grab ended, or a surface went.
    waits_for_a_look: bool,
    /// What stands apart since a listed difference, and is not compared until it is over: what the
    /// pointer or a drag is on, until no button is held; the popups, until Smithay's grab ends; a
    /// drag that Smithay's seat has alone, until it ends; the keys, until none is held.
    pointer_apart: bool,
    popups_apart: bool,
    drag_apart: bool,
    keys_apart: bool,
    listed: BTreeSet<SeatDifference>,
}

/// `yuna-seat`'s ids of what the clients made.
#[derive(Debug, Default)]
struct Names {
    surfaces: Vec<(WlSurface, SurfaceId)>,
    clients: Vec<(wayland_server::backend::ClientId, ClientId)>,
    last: u64,
}

impl Names {
    fn client(&mut self, client: &wayland_server::backend::ClientId) -> ClientId {
        if let Some((_, id)) = self.clients.iter().find(|(known, _)| known == client) {
            return *id;
        }
        self.last += 1;
        self.clients.push((client.clone(), ClientId(self.last)));
        ClientId(self.last)
    }

    /// None for a surface that is gone.
    fn surface(&mut self, surface: &WlSurface) -> Option<(SurfaceId, ClientId)> {
        // A surface destroyed keeps its client.
        let client = surface.client().filter(|_| surface.is_alive())?;
        let client = self.client(&client.id());
        if let Some((_, id)) = self.surfaces.iter().find(|(known, _)| known == surface) {
            return Some((*id, client));
        }
        self.last += 1;
        self.surfaces.push((surface.clone(), SurfaceId(self.last)));
        Some((SurfaceId(self.last), client))
    }

    fn target(&mut self, surface: &WlSurface, origin: Place<f64, Logical>) -> Option<Target> {
        let (surface, client) = self.surface(surface)?;
        Some(Target {
            surface,
            client,
            origin: Point {
                x: origin.x,
                y: origin.y,
            },
        })
    }

    /// The id of `surface`, if there is one and it lives.
    fn living(&mut self, surface: Option<WlSurface>) -> Option<SurfaceId> {
        self.surface(&surface?).map(|(id, _)| id)
    }

    fn known(&self, id: SurfaceId) -> Option<&WlSurface> {
        let found = self.surfaces.iter().find(|(_, known)| *known == id);
        found.map(|(surface, _)| surface)
    }
}

/// How many of the keyboard's last `enter`s are known by their serials.
const ENTERS: usize = 64;

/// What `yuna-seat` asks of Yuna: the same hit test as Smithay's seat is given.
struct Under<'a> {
    state: &'a State,
    data: &'a SeatData,
    names: &'a mut Names,
    given: Option<Target>,
    source: Option<&'a DragSource>,
}

impl Space for Under<'_> {
    fn under(&mut self, place: Point) -> Option<Target> {
        // One that never moved is nowhere.
        if !self.data.pointer_moved {
            return None;
        }
        if self.state.drag_follows_pointer(self.data.id) {
            return self.given;
        }
        let (surface, origin) = self
            .state
            .surface_under(self.data.id, (place.x, place.y).into())?;
        self.names.target(&surface, origin)
    }

    /// None too for a drag that offers nothing yet.
    fn under_drag(&mut self, place: Point) -> Option<Target> {
        if let Some(source @ DragSource::Client(_)) = self.source {
            let mut offers = false;
            source.each_mime_type(|_| offers = true);
            if !offers {
                return None;
            }
        }
        let hit = self
            .state
            .hit_test(self.data.id, (place.x, place.y).into(), false)?;
        if hit.x11.is_some() {
            return None;
        }
        self.names.target(&hit.surface, hit.origin)
    }

    /// Smithay gives places from where the surface was when it was pressed.
    fn origin(&mut self, _surface: SurfaceId) -> Option<Point> {
        None
    }

    fn window(&mut self, surface: SurfaceId) -> Option<SurfaceId> {
        let window = window_of_surface(self.names.known(surface)?)?;
        self.names.living(Some(window))
    }
}

impl SeatCheck {
    /// Beside the seat of `data`, just made.
    pub(crate) fn new(data: &SeatData, when: CheckSeat) -> SeatCheck {
        let keymap = data.keyboard.keymap_file();
        let input = match &data.keymap {
            Some(own) => Input::new(own),
            // The owner's seat, which takes no key headless.
            None => Input::new(&agents_keymap()),
        };
        SeatCheck {
            when,
            input,
            names: Names::default(),
            keymap: (keymap.id(), given(&keymap)),
            own: data.own_keymap.id(),
            brought: Vec::new(),
            modifiers_apart: None,
            modifiers_asked: Vec::new(),
            given: None,
            source: None,
            drag_over: None,
            popups_root: None,
            serials: u32::MAX,
            entered: 0,
            enters: VecDeque::new(),
            asked: None,
            popup_serial: None,
            had_popups: false,
            serials_held: Vec::new(),
            first_press: None,
            press_under_a_menu: None,
            menu_took_the_pointer: false,
            menu_leaves_on: None,
            holders: Vec::new(),
            keys_pressed: Vec::new(),
            pressed_on: Vec::new(),
            dragged_from: None,
            waits_for_a_look: false,
            pointer_apart: false,
            popups_apart: false,
            drag_apart: false,
            keys_apart: false,
            listed: BTreeSet::new(),
        }
    }

    /// The listed differences met so far.
    pub(crate) fn listed(&self) -> impl Iterator<Item = SeatDifference> + '_ {
        self.listed.iter().copied()
    }

    /// Does what `did` says, and gives what differs then outside the list.
    fn follow(&mut self, state: &State, data: &SeatData, did: &Did<'_>) -> Differences {
        self.serials -= 1;
        let stamp = Stamp {
            serial: match did {
                Did::Button { serial, .. } | Did::Key { serial, .. } => (*serial).into(),
                _ => self.serials,
            },
            time: state.clock.now(),
        };
        let mut differences = Differences::default();
        self.notice_keymaps(data);
        self.notice_surfaces_gone(state, data, stamp);
        // Smithay's seat closed the menus that a press elsewhere closes: `yuna-seat` does it itself.
        if !matches!(did, Did::Button { pressed: true, .. }) {
            self.notice_popups_gone(state, data, stamp);
        }
        match *did {
            Did::Moved { focus } => {
                self.given =
                    focus.and_then(|(surface, origin)| self.names.target(surface, *origin));
                self.moved(data);
                let place = pointer_place(data);
                let device = pointer_device(state);
                let done = self.handle(state, data, device, Act::Move(place), stamp);
                differences.between("a motion is taken", &Ok(()), &done);
            }
            Did::Looked => {
                self.moved(data);
                let under = self.on(state, data, |input, space, out| {
                    input.seat_mut().look_again(stamp, space, out);
                    space.under_drag(input.seat().place())
                });
                // Yuna looks for what the pointer is on, which is nothing during a drag.
                let is_dragged = self.input.seat().drag().is_some();
                if is_dragged
                    && under.is_none()
                    && self.input.seat().drag_over().is_none()
                    && self.names.living(self.drag_over.clone()).is_some()
                {
                    self.listed.insert(SeatDifference::DragOverWhatWent);
                    self.waits_for_a_look = true;
                }
            }
            Did::Button {
                button, pressed, ..
            } => self.button(state, data, (button, pressed), stamp, &mut differences),
            Did::Drag {
                source,
                origin,
                serial,
                given,
            } => {
                let request = DragRequest {
                    drag: DragId(u64::from(stamp.serial)),
                    client: ClientId(0),
                    serial: serial.into(),
                };
                self.drag(
                    state,
                    data,
                    (source, origin, request, given),
                    stamp,
                    &mut differences,
                );
            }
            Did::DragCancelled => {
                self.drag_apart = false;
                if let Some(drag) = self.input.seat().drag() {
                    self.on(state, data, |input, space, out| {
                        input.seat_mut().cancel_drag(drag, stamp, space, out);
                    });
                }
                self.source = None;
                self.waits_for_a_look = true;
            }
            Did::PopupAsked {
                popup,
                parent,
                root,
                serial,
            } => {
                let serial = self.serial(serial);
                let named = (
                    self.names.surface(popup),
                    self.names.surface(parent),
                    self.names.surface(root),
                );
                let (Some((id, client)), Some((parent, _)), Some((root_id, _))) = named else {
                    return differences;
                };
                let request = PopupRequest {
                    popup: id,
                    parent,
                    root: root_id,
                    client,
                    serial,
                };
                self.had_popups = !self.input.seat().popups().is_empty();
                let answer = self.on(state, data, |input, space, out| {
                    input.seat_mut().grab_for_popup(request, stamp, space, out)
                });
                let names_the_last = self.popup_serial == Some(serial);
                if answer.is_ok() {
                    self.press_under_a_menu = self.first_press;
                    self.menu_took_the_pointer |= self.first_press.is_some();
                    self.popups_root = Some(root.clone());
                    self.popup_serial = Some(serial);
                    self.note_what_menus_leave(state, data);
                }
                self.asked = Some((popup.clone(), answer, names_the_last));
                self.waits_for_a_look = true;
                return differences;
            }
            Did::PopupAnswered => {
                let Some((popup, answer, names_the_last)) = self.asked.take() else {
                    return differences;
                };
                let given = smithays_topmost(data) == Some(popup);
                if given && answer == Err(PopupRefusal::ParentWithoutGrab) {
                    self.listed.insert(SeatDifference::PopupOverOneWithoutGrab);
                    self.popups_apart = true;
                    self.pointer_apart = true;
                } else if !given && answer.is_ok() && self.had_popups && names_the_last {
                    self.listed.insert(SeatDifference::MenuOfItsMenusSerial);
                } else if given && answer == Err(PopupRefusal::Serial) && self.pointer_apart {
                    // It names a press, or an `enter`, that Smithay's seat alone sent.
                    self.popups_apart = true;
                } else if given != answer.is_ok() {
                    let difference = format!("a popup's grab: {given} for Smithay, {answer:?}");
                    differences.0.push(difference);
                }
            }
            Did::Keyboard { window, entered } => {
                let wanted = window
                    .and_then(|window| self.names.surface(window))
                    .map(|(surface, client)| KeyboardTarget { surface, client });
                let had_popups = !self.input.seat().popups().is_empty();
                self.on(state, data, |input, space, out| {
                    input.seat_mut().set_keyboard(wanted, stamp, space, out);
                });
                self.waits_for_a_look |= had_popups && self.input.seat().popups().is_empty();
                if let Some(serial) = entered.filter(|_| data.keyboard.last_enter() == entered) {
                    if self.enters.len() == ENTERS {
                        self.enters.pop_front();
                    }
                    self.enters.push_back((serial.into(), self.entered));
                }
            }
            Did::Key {
                source,
                key,
                pressed,
                ..
            } => self.key(state, data, (source, key, pressed), stamp, &mut differences),
            Did::Modifiers { source, asked } => {
                let device = keyboard_device(state, source);
                if !data.keyboard.pressed_keys().is_empty() || !self.keys_held().is_empty() {
                    self.keys_part_with_the_keymap();
                }
                self.takes_keymap(device, stamp);
                let (in_use, had_keys) =
                    (self.input.seat().keyboard(), !self.keys_held().is_empty());
                let before = self.input.seat().modifiers();
                self.modifiers_asked.retain(|(known, _)| *known != device);
                self.modifiers_asked.push((device, asked));
                let done = self.handle(state, data, device, Act::Modifiers(asked), stamp);
                self.another_came_in_use(in_use, had_keys, before);
                if asked.depressed | asked.latched | asked.locked == 0 {
                    self.modifiers_part(before);
                }
                differences.between("modifiers are taken", &Ok(()), &done);
                // None at all do not take the seat from the keyboard that has it.
                let set = modifiers(data);
                if set.depressed | set.latched | set.locked != 0 {
                    self.compare_keymaps(&mut differences);
                }
            }
            Did::Layout => {
                self.own = data.own_keymap.id();
                if let Some(own) = &data.keymap {
                    let done = self.input.set_own_keymap(own, stamp, &mut Vec::new());
                    differences.between("the seat's keymap changes", &Ok(()), &done);
                }
                if !self.brought.is_empty() && !self.has_smithays_keymap() {
                    self.listed.insert(SeatDifference::LayoutUnderAKeymap);
                } else {
                    self.compare_keymaps(&mut differences);
                }
                // Smithay's keyboard starts anew, whichever device used it.
                let kept = Modifiers {
                    group: 1,
                    ..self.input.seat().modifiers()
                };
                if self.modifiers_apart.is_none() && !self.brought.is_empty() {
                    self.modifiers_apart = Some((SeatDifference::ModifiersOfAKeymap, Some(kept)));
                }
            }
            Did::KeyboardGone { source } => {
                let device = keyboard_device(state, source);
                let brought = self.brought.len();
                self.brought.retain(|(known, _)| *known != device);
                let had_a_keymap = self.brought.len() != brought;
                let known = self.modifiers_asked.iter().position(|it| it.0 == device);
                let asked = known.map(|index| self.modifiers_asked.remove(index).1);
                let before = self.input.seat().modifiers();
                self.on(state, data, |input, space, out| {
                    input.device_gone(device, || stamp, space, out);
                });
                let after = self.input.seat().modifiers();
                self.keys_pressed.retain(|(holder, _)| *holder != device);
                if asked.is_none() && !had_a_keymap {
                    self.compare(data, did, &mut differences);
                    return differences;
                }
                // Whatever group it had, it chose one.
                let mut apart = Modifiers {
                    group: 1,
                    ..asked.unwrap_or_default()
                };
                if had_a_keymap {
                    // Those of its keymap go with it, and those of the seat's own come back.
                    apart = both(apart, both(before, after));
                } else if !self.keys_pressed.is_empty() {
                    // What a key held does comes back, once who undid it is gone.
                    apart.depressed |= after.depressed & !before.depressed;
                }
                let earlier = match self.modifiers_apart.take() {
                    Some((_, earlier)) => earlier,
                    None => Some(Modifiers::default()),
                };
                let apart = earlier.map(|earlier| both(earlier, apart));
                self.modifiers_apart = Some((SeatDifference::ModifiersOfADeviceGone, apart));
            }
        }
        self.compare(data, did, &mut differences);
        differences
    }

    /// Has `yuna-seat` do `act`, over what Yuna shows.
    fn on<R>(
        &mut self,
        state: &State,
        data: &SeatData,
        act: impl FnOnce(&mut Input, &mut Under<'_>, &mut Vec<Event>) -> R,
    ) -> R {
        let mut space = Under {
            state,
            data,
            names: &mut self.names,
            given: self.given,
            source: self.source.as_ref(),
        };
        // What the clients are told is compared where nothing else stands between them.
        let mut told = Vec::new();
        let answer = act(&mut self.input, &mut space, &mut told);
        for event in told {
            if let Event::KeyboardEnter { serial, .. } = event {
                self.entered = serial;
            }
        }
        answer
    }

    /// Notes whose surface the menus leave the pointer on, as they change: another may be drawn under it
    /// before the next button.
    fn note_what_menus_leave(&mut self, state: &State, data: &SeatData) {
        let place = pointer_place(data);
        let under = self.on(state, data, |_, space, _| space.under(place));
        let root = self.popups_root.clone();
        let program = root
            .and_then(|root| self.names.surface(&root))
            .map(|it| it.1);
        let has_popups = !self.input.seat().popups().is_empty();
        let under = under.map(|under| under.client);
        self.menu_leaves_on = under.filter(|under| !has_popups || Some(*under) == program);
    }

    /// The serial that `yuna-seat` knows for one that a client names.
    fn serial(&self, named: Serial) -> u32 {
        let named = named.into();
        let mut enters = self.enters.iter();
        let found = enters.find(|(clients, _)| *clients == named);
        found.map_or(named, |(_, yunas)| *yunas)
    }

    /// Yuna looked under the pointer.
    fn moved(&mut self, data: &SeatData) {
        self.waits_for_a_look = false;
        self.menu_took_the_pointer = false;
        if data.pressed_buttons.is_empty() && !self.popups_apart && !self.drag_apart {
            self.pointer_apart = false;
        }
    }

    fn button(
        &mut self,
        state: &State,
        data: &SeatData,
        (button, pressed): (u32, bool),
        stamp: Stamp,
        differences: &mut Differences,
    ) {
        let mut device = pointer_device(state);
        let had_popups = !self.input.seat().popups().is_empty();
        let on = self.input.seat().pointer_on();
        // A menu opened since the press, and the pointer, free since, was seen to have left.
        let let_go_by_a_menu = self.waits_for_a_look
            && self.first_press.is_some()
            && self.press_under_a_menu == self.first_press;
        let is_where_menus_left_it = on.map(|on| on.client) == self.menu_leaves_on;
        self.serials_held.retain(|(held, _)| *held != button);
        if pressed {
            self.serials_held.push((button, stamp.serial));
            self.first_press.get_or_insert(stamp.serial);
            self.holders.push((button, device));
            if self.waits_for_a_look
                && !had_popups
                && self.input.seat().buttons().next().is_none()
                && (self.names.living(pointer_focus(data)) != on.map(|on| on.surface)
                    || pointer_focus(data).is_some_and(|gone| !gone.is_alive()))
            {
                self.listed.insert(SeatDifference::LooksAtTheRelease);
                self.pointer_apart = true;
            }
        } else if let Some(index) = self.holders.iter().position(|(held, _)| *held == button) {
            let (_, holder) = self.holders.remove(index);
            if holder != device {
                self.listed.insert(SeatDifference::ButtonOfTwoDevices);
                device = holder;
            }
        }
        let done = self.handle(state, data, device, Act::Button { button, pressed }, stamp);
        differences.between("a button is taken", &Ok(()), &done);
        if self.input.seat().buttons().next().is_none() {
            self.source = None;
            self.waits_for_a_look = true;
            self.first_press = None;
            self.dragged_from = None;
            self.drag_apart = false;
        }
        let was_apart = self.pointer_apart;
        let closes_menus = pressed && had_popups && self.input.seat().popups().is_empty();
        if closes_menus
            && self.menu_took_the_pointer
            && is_where_menus_left_it
            && on.is_none()
            && self.names.living(pointer_focus(data)).is_some()
        {
            self.listed.insert(SeatDifference::MenuUnderAHeldButton);
            self.pointer_apart = true;
            self.popups_apart = true;
            return;
        }
        if closes_menus {
            self.listed.insert(SeatDifference::PressThatClosesMenus);
            self.pointer_apart = true;
        }
        let sent = self.sent(data, stamp);
        let pressed_on = self
            .pressed_on
            .iter()
            .position(|(held, ..)| *held == button);
        let pressed_on = pressed_on.map(|index| self.pressed_on.remove(index).2);
        if pressed
            && let Some(client) = sent.smithay
            && let Some(surface) = self.names.living(pointer_focus(data))
        {
            self.pressed_on.push((button, surface, client));
        }
        if was_apart || sent.smithay == sent.yuna {
            return;
        }
        if !pressed && sent.yuna.is_none() && sent.smithay != pressed_on {
            self.listed.insert(SeatDifference::ReleaseWithoutItsPress);
        } else if !pressed
            && sent.yuna.is_none()
            && let_go_by_a_menu
            && is_where_menus_left_it
            && on.map(|on| on.client) != sent.smithay
        {
            self.listed.insert(SeatDifference::MenuUnderAHeldButton);
        } else if !(closes_menus && sent.smithay.is_none()) {
            differences.between("a button is sent to", &sent.smithay, &sent.yuna);
        }
    }

    fn drag(
        &mut self,
        state: &State,
        data: &SeatData,
        (source, origin, request, given): (&DragSource, &WlSurface, DragRequest, bool),
        stamp: Stamp,
        differences: &mut Differences,
    ) {
        let Some((_, client)) = self.names.surface(origin) else {
            return;
        };
        let request = DragRequest { client, ..request };
        let before = self.input.seat().clone();
        let source_before = self.source.replace(source.clone());
        let done = self.on(state, data, |input, space, out| {
            input.seat_mut().start_drag(request, stamp, space, out)
        });
        self.waits_for_a_look = true;
        let has_menus = !before.popups().is_empty();
        let named = self
            .serials_held
            .iter()
            .find(|(_, it)| *it == request.serial);
        let refused_for = match named {
            None => Some(SeatDifference::DragOfAnotherButton),
            Some((named, _)) if self.pressed_on.iter().all(|(held, ..)| held != named) => {
                Some(SeatDifference::DragEndsWithItsSurface)
            }
            Some(_) if has_menus && self.first_press != Some(request.serial) => {
                Some(SeatDifference::DragOfAnotherButton)
            }
            Some(_) => None,
        };
        let refused_for = refused_for.filter(|_| given && done.is_err());
        let from_a_menu = has_menus || self.press_under_a_menu == Some(request.serial);
        if !given && done.is_ok() && from_a_menu && self.first_press == Some(request.serial) {
            self.listed.insert(SeatDifference::DragFromAMenu);
            *self.input.seat_mut() = before;
        } else if let Some(difference) = refused_for {
            self.listed.insert(difference);
            self.pointer_apart = true;
            self.drag_apart = true;
            self.popups_apart = has_menus;
        } else if !self.pointer_apart {
            differences.between("a drag is given", &given, &done.is_ok());
        }
        if given {
            if has_menus && done.is_ok() {
                // The menu stays, and its grab goes: the pointer, the keyboard and a press elsewhere
                // are as if it were not there.
                self.listed.insert(SeatDifference::DragFromAMenu);
                self.pointer_apart = true;
                self.popups_apart = true;
            }
            // A second drag of one press starts from where the first did.
            let mut pressed = self.pressed_on.iter();
            let from = pressed.find(|(held, ..)| named.is_some_and(|(named, _)| held == named));
            self.dragged_from = from.map(|it| it.1).or(self.dragged_from);
            self.pressed_on.clear();
        } else {
            self.source = source_before;
        }
    }

    fn key(
        &mut self,
        state: &State,
        data: &SeatData,
        (source, key, pressed): (KeyboardSource, Keycode, bool),
        stamp: Stamp,
        differences: &mut Differences,
    ) {
        let device = keyboard_device(state, source);
        let key = linux_code(key);
        let mut others = data.keyboard.pressed_keys().into_iter().map(linux_code);
        let others_held = others.any(|held| held != key);
        if others_held || !self.keys_held().is_empty() {
            self.keys_part_with_the_keymap();
        }
        self.takes_keymap(device, stamp);
        let holds = self.keys_pressed.contains(&(device, key));
        self.keys_pressed.retain(|held| *held != (device, key));
        let another_holds = self.keys_pressed.iter().any(|(_, held)| *held == key);
        if pressed {
            self.keys_pressed.push((device, key));
        }
        let (in_use, keys) = (self.input.seat().keyboard(), self.keys_held());
        let before = self.input.seat().modifiers();
        let done = self.handle(state, data, device, Act::Key { key, pressed }, stamp);
        self.another_came_in_use(in_use, !keys.is_empty(), before);
        if !pressed && done.is_ok() && !keys.contains(&key) {
            self.modifiers_part(modifiers(data));
        }
        if self.keys_apart {
            return;
        }
        if pressed {
            // A client's virtual keyboard may press a key again: neither tells anyone.
            let expected = match holds {
                true => Err(InputRefusal::Seat(Refusal::HeldAlready)),
                false => Ok(()),
            };
            differences.between("a key is taken", &expected, &done);
            self.compare_keymaps(differences);
        }
        let sent = self.sent(data, stamp);
        if sent.smithay != sent.yuna {
            if sent.yuna.is_none() && (another_holds || holds == pressed) {
                self.listed.insert(SeatDifference::KeyNotSent);
            } else {
                differences.between("a key is sent to", &sent.smithay, &sent.yuna);
            }
        }
    }

    /// Has the chain take what `device` does.
    fn handle(
        &mut self,
        state: &State,
        data: &SeatData,
        device: Device,
        act: Act,
        stamp: Stamp,
    ) -> Result<(), InputRefusal> {
        self.on(state, data, |input, space, out| {
            input.handle(device, act, stamp, space, out)
        })
    }

    /// Smithay's keyboard has another keymap.
    fn notice_keymaps(&mut self, data: &SeatData) {
        let keymap = data.keyboard.keymap_file();
        if keymap.id() != self.keymap.0 {
            self.keymap = (keymap.id(), given(&keymap));
            self.modifiers_apart = Some((SeatDifference::ModifiersOfAKeymap, None));
        }
    }

    /// Smithay's keyboard keeps the keys held as it switches to another keymap than that in use.
    fn keys_part_with_the_keymap(&mut self) {
        if !self.has_smithays_keymap() {
            self.listed.insert(SeatDifference::KeysOfAKeymap);
            self.keys_apart = true;
        }
    }

    /// When another keyboard than `in_use` came in use, Smithay's, where both have the same keymap,
    /// keeps the keys held and the modifiers that were in effect, `before`.
    fn another_came_in_use(&mut self, in_use: KeyboardId, had_keys: bool, before: Modifiers) {
        if self.input.seat().keyboard() == in_use {
            return;
        }
        if had_keys {
            self.listed.insert(SeatDifference::KeysOfAKeymap);
            self.keys_apart = true;
        }
        self.modifiers_part(before);
    }

    /// Smithay's keyboard may have the modifiers `theirs`, those of a keyboard that is not in use.
    fn modifiers_part(&mut self, theirs: Modifiers) {
        let of_both = both(theirs, self.input.seat().modifiers());
        let of_both = Modifiers {
            group: 1,
            ..of_both
        };
        let earlier = match self.modifiers_apart.take() {
            Some((_, earlier)) => earlier,
            None => Some(Modifiers::default()),
        };
        let apart = earlier.map(|earlier| both(earlier, of_both));
        self.modifiers_apart = Some((SeatDifference::ModifiersOfAKeymap, apart));
    }

    /// `device` has the keymap that Smithay's keyboard switched to for it. One that has the text of
    /// the seat's own is taken for it, unless the device brought another before.
    fn takes_keymap(&mut self, device: Device, stamp: Stamp) {
        let known = self.brought.iter().position(|(known, _)| *known == device);
        let brings = match known {
            Some(index) => self.brought[index].1 != self.keymap.0,
            None => self.keymap.0 != self.own,
        };
        if !brings {
            return;
        }
        let out = &mut Vec::new();
        self.input
            .give_keymap(device, Some(&self.keymap.1), || stamp, out);
        match known {
            Some(index) => self.brought[index].1 = self.keymap.0,
            None => {
                self.brought.push((device, self.keymap.0));
                // It leaves the seat's own keyboard, and lets go of the keys that it held there.
                self.keys_pressed.retain(|(holder, _)| *holder != device);
            }
        }
    }

    /// Whether the clients have, by `yuna-input`, the keymap that Smithay's keyboard has.
    fn has_smithays_keymap(&self) -> bool {
        let told = self.input.keymap_text(self.input.seat().keymap());
        told == Some(&self.keymap.1.text())
    }

    fn compare_keymaps(&self, differences: &mut Differences) {
        let is_the_same = self.has_smithays_keymap();
        differences.between("the keymap in use is Smithay's", &true, &is_the_same);
    }

    fn keys_held(&self) -> Vec<u32> {
        let mut keys: Vec<u32> = self.input.seat().keys().collect();
        keys.sort_unstable();
        keys
    }

    /// The clients that were sent the action of `stamp`.
    fn sent(&self, data: &SeatData, stamp: Stamp) -> Sent {
        let to = |was_sent: &dyn Fn(&wayland_server::backend::ClientId, ClientId) -> bool| {
            let mut clients = self.names.clients.iter();
            clients
                .find(|(client, id)| was_sent(client, *id))
                .map(|(_, id)| *id)
        };
        Sent {
            smithay: to(&|client, _| data.sent_actions.number_of(stamp.serial, client).is_some()),
            yuna: to(&|_, id| self.input.seat().action(stamp.serial, id).is_some()),
        }
    }

    fn notice_surfaces_gone(&mut self, state: &State, data: &SeatData, stamp: Stamp) {
        let mut gone = Vec::new();
        self.names.surfaces.retain(|(surface, id)| {
            let is_alive = surface.is_alive();
            if !is_alive {
                gone.push(*id);
            }
            is_alive
        });
        self.waits_for_a_look |= !gone.is_empty();
        // The next press holds the pointer.
        for (button, surface, _) in &self.pressed_on {
            let serial = self.serials_held.iter().find(|(held, _)| held == button);
            if gone.contains(surface) && serial.map(|it| it.1) == self.first_press {
                self.first_press = None;
            }
        }
        self.pressed_on
            .retain(|(_, surface, _)| !gone.contains(surface));
        let is_its_own = self.dragged_from.is_some_and(|from| gone.contains(&from));
        let ends = self.input.seat().drag().is_some() && is_its_own;
        for surface in gone {
            self.on(state, data, |input, space, out| {
                input.seat_mut().surface_gone(surface, stamp, space, out);
            });
            self.note_what_menus_leave(state, data);
        }
        if ends && self.input.seat().drag().is_none() {
            self.listed.insert(SeatDifference::DragEndsWithItsSurface);
            self.pointer_apart = true;
            self.source = None;
        }
    }

    /// Popups that their client closed, or that Yuna dismissed.
    fn notice_popups_gone(&mut self, state: &State, data: &SeatData, stamp: Stamp) {
        let root = self.popups_root.as_ref();
        let is_closed = |popup: &SurfaceId| {
            let surface = self.names.known(*popup);
            surface
                .zip(root)
                .is_none_or(|(popup, root)| !is_tracked(root, popup))
        };
        let popups = self.input.seat().popups().iter().copied();
        let closed: Vec<SurfaceId> = popups.filter(is_closed).collect();
        self.waits_for_a_look |= !closed.is_empty();
        for popup in closed {
            self.on(state, data, |input, space, out| {
                input.seat_mut().popup_closed(popup, stamp, space, out);
            });
            self.note_what_menus_leave(state, data);
        }
    }

    fn compare(&mut self, data: &SeatData, did: &Did<'_>, differences: &mut Differences) {
        let topmost = smithays_topmost(data);
        self.popups_apart &= topmost.is_some();
        if data.pointer_moved {
            let place = pointer_place(data);
            differences.between("the pointer's place", &place, &self.input.seat().place());
        }
        if !self.waits_for_a_look && !self.pointer_apart {
            let smithay = self.names.living(pointer_focus(data));
            let yuna = self.input.seat().pointer_on().map(|on| on.surface);
            differences.between("the pointer is on", &smithay, &yuna);
            if let (Some(on), Some(origin)) = (self.input.seat().pointer_on(), data.pointer_origin)
                && data.pressed_buttons.is_empty()
            {
                let place = pointer_place(data);
                let smithay = (place.x - origin.x, place.y - origin.y);
                differences.between("the place in it", &smithay, &(on.at.x, on.at.y));
            }
            let smithay = self.names.living(self.drag_over.clone());
            let yuna = self.input.seat().drag_over().map(|on| on.surface);
            differences.between("the drag is over", &smithay, &yuna);
        }
        if !self.popups_apart && self.asked.is_none() {
            let smithay = self.names.living(topmost);
            let yuna = self.input.seat().popups().last().copied();
            differences.between("the topmost popup", &smithay, &yuna);
        }
        // A drag may be cancelled in the midst of what follows: a release, a window that closes.
        let is_whole = !matches!(did, Did::DragCancelled);
        let focus = data.keyboard.current_focus();
        // Yuna moves the keyboard off the menu of a window that closed at its next arrangement.
        let is_to_move = focus.as_ref().is_some_and(|focus| {
            popup_toplevel(focus).is_some_and(|window| !is_tracked(&window, focus))
        });
        if is_whole && !is_to_move && !self.popups_apart && self.asked.is_none() {
            let smithay = self.names.living(focus);
            let yuna = self.input.seat().keyboard_on().map(|on| on.surface);
            differences.between("the keyboard is on", &smithay, &yuna);
        }
        if is_whole {
            let yuna: Vec<u32> = self.input.seat().buttons().collect();
            differences.between("the buttons held", &data.pressed_buttons, &yuna);
        }
        let pressed = data.keyboard.pressed_keys();
        let mut held: Vec<u32> = pressed.into_iter().map(linux_code).collect();
        held.sort_unstable();
        let yuna = self.keys_held();
        self.keys_apart &= !held.is_empty() || !yuna.is_empty();
        self.compare_modifiers(data, differences);
        if !self.keys_apart {
            differences.between("the keys held", &held, &yuna);
        }
    }

    fn compare_modifiers(&mut self, data: &SeatData, differences: &mut Differences) {
        let (theirs, ours) = (modifiers(data), self.input.seat().modifiers());
        let has_smithays_keymap = self.has_smithays_keymap();
        if theirs == ours {
            // The state that waits for its keymap may differ still.
            if has_smithays_keymap {
                self.modifiers_apart = None;
            }
            return;
        }
        let Some((difference, allowed)) = &mut self.modifiers_apart else {
            differences.between("the modifiers", &theirs, &ours);
            return;
        };
        // What a key or a lock does to both keeps them as far apart.
        let apart = Modifiers {
            depressed: theirs.depressed ^ ours.depressed,
            latched: theirs.latched ^ ours.latched,
            locked: theirs.locked ^ ours.locked,
            group: u32::from(theirs.group != ours.group),
        };
        let mut within = allowed.unwrap_or(apart);
        if self.keys_apart {
            within.depressed |= apart.depressed;
        }
        if both(within, apart) == within {
            self.listed.insert(*difference);
        } else {
            differences.between("the modifiers", &theirs, &ours);
        }
        if has_smithays_keymap {
            *allowed = Some(within);
        }
    }
}

/// What is set in either.
fn both(one: Modifiers, other: Modifiers) -> Modifiers {
    Modifiers {
        depressed: one.depressed | other.depressed,
        latched: one.latched | other.latched,
        locked: one.locked | other.locked,
        group: one.group | other.group,
    }
}

/// The client that an action was sent to, for Smithay's seat, as Yuna remembers it, and for
/// `yuna-seat`.
struct Sent {
    smithay: Option<ClientId>,
    yuna: Option<ClientId>,
}

/// What differs, in words.
#[derive(Debug, Default)]
struct Differences(Vec<String>);

impl Differences {
    fn between<T: Debug + PartialEq>(&mut self, what: &str, smithay: &T, yuna: &T) {
        if smithay != yuna {
            let difference = format!("{what}: {smithay:?} for Smithay, {yuna:?} for Yuna");
            self.0.push(difference);
        }
    }
}

fn origin(state: &State) -> Origin {
    match state.input_device {
        InputDevice::Seat => Origin::Agent,
        InputDevice::Virtual { client } => Origin::Client(ClientId(client)),
    }
}

fn pointer_device(state: &State) -> Device {
    Device {
        origin: origin(state),
        number: 0,
    }
}

fn keyboard_device(state: &State, source: KeyboardSource) -> Device {
    Device {
        origin: origin(state),
        number: match source {
            KeyboardSource::Physical => 0,
            KeyboardSource::Auxiliary(number) => number,
        },
    }
}

fn agents_keymap() -> SeatKeymap {
    SeatKeymap::compile(KeyboardLayout::agents_default()).expect("the agents' keymap")
}

/// A keymap of Smithay's, read as a client's is.
fn given(keymap: &KeymapFile) -> GivenKeymap {
    let mut read = None;
    let shared = keymap.with_fd(true, |fd, size| {
        let file = fd.try_clone_to_owned().map(File::from);
        read = file
            .ok()
            .and_then(|file| GivenKeymap::read(&file, size).ok());
    });
    shared.expect("the keymap's file");
    read.expect("a keymap that Smithay compiled")
}

/// XKB numbers a key 8 higher than Linux.
fn linux_code(key: Keycode) -> u32 {
    key.raw().saturating_sub(8)
}

fn pointer_focus(data: &SeatData) -> Option<WlSurface> {
    data.pointer.as_ref()?.current_focus()
}

/// The topmost popup that grabs Smithay's seat.
fn smithays_topmost(data: &SeatData) -> Option<WlSurface> {
    let active = data.popup_grab.as_ref()?;
    let holds = !active.grab.has_ended();
    active.grab.current_grab().filter(|_| holds)
}

fn pointer_place(data: &SeatData) -> Point {
    let pointer = data.pointer.as_ref();
    let place = pointer.map(|pointer| pointer.current_location());
    let place = place.unwrap_or_default();
    Point {
        x: place.x,
        y: place.y,
    }
}

fn modifiers(data: &SeatData) -> Modifiers {
    let now = data.keyboard.modifier_state().serialized;
    Modifiers {
        depressed: now.depressed,
        latched: now.latched,
        locked: now.locked,
        group: now.layout_effective,
    }
}

impl State {
    /// Has `yuna-seat` follow what Smithay's seat was just told, in the tests, and compares them.
    ///
    /// # Panics
    ///
    /// When they differ.
    pub(crate) fn check_seat(&mut self, seat: SeatId, did: Did<'_>) {
        let Some(mut check) = self.seat_mut(seat).and_then(|data| data.check.take()) else {
            return;
        };
        let differences = match self.seat(seat) {
            Some(data) => check.follow(self, data, &did),
            None => Differences::default(),
        };
        if check.when == CheckSeat::UntilListed && !check.listed.is_empty() {
            return;
        }
        assert!(
            differences.0.is_empty(),
            "yuna-seat differs from Smithay's seat after {did:?}: {}",
            differences.0.join("; ")
        );
        if let Some(data) = self.seat_mut(seat) {
            data.check = Some(check);
        }
    }

    /// Smithay's drag of `seat` entered `target`, or left what it was over.
    pub(crate) fn check_drag_over(&mut self, seat: SeatId, target: Option<&WlSurface>) {
        if let Some(check) = self.seat_mut(seat).and_then(|data| data.check.as_mut()) {
            check.drag_over = target.cloned();
        }
    }
}
