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
    Device, DragId, DragRequest, Event, KeyboardTarget, Modifiers, Origin, PopupRefusal,
    PopupRequest, Refusal, Space, Stamp, Target,
};
use yuna_types::{ClientId, Point, SeatId, SurfaceId};

use crate::frame_record::InputDevice;
use crate::input::window_of_surface;
use crate::popups::is_tracked;
use crate::seats::SeatData;
use crate::selection::DragSource;
use crate::state::State;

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
    /// A drag may start from a menu that grabs the seat.
    DragFromAMenu,
    /// A drag ends as the surface it started from goes, not at the next motion or button.
    DragEndsWithItsSurface,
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
    /// A menu that opens while a button is held takes the pointer at once. Where nothing of its
    /// program is, the button's release goes to nobody, and another press closes the menu:
    /// Smithay's takes the pointer at the next motion, and the program has both.
    MenuUnderAHeldButton,
    /// Each keymap has its keys: Smithay's keyboard keeps those of a keymap on the next.
    KeysOfAKeymap,
    /// Each keymap has its modifiers and its group, which wait for it: Smithay's start anew.
    ModifiersOfAKeymap,
    /// A virtual keyboard that goes takes back what it asked alone, its group too: Yuna takes all the
    /// modifiers it asked, and leaves its group.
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
    /// A virtual keyboard is gone.
    KeyboardGone {
        source: KeyboardSource,
    },
}

/// Yuna's rules, beside Smithay's seat.
pub(crate) struct SeatCheck {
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
    /// The devices that hold the buttons.
    holders: Vec<(u32, Device)>,
    /// The keys that each device holds, by what it was seen to do.
    keys_pressed: Vec<(Device, u32)>,
    /// The buttons held whose press Smithay's seat sent, on which surface and to which client, until
    /// a drag takes them or the surface goes.
    pressed_on: Vec<(u32, SurfaceId, ClientId)>,
    /// Whether Yuna is still to look under the pointer, where `yuna-seat` looked at once: a button
    /// was released, a drag started or ended, a grab ended, or a surface went.
    waits_for_a_look: bool,
    /// What stands apart since a listed difference, and is not compared until it is over: what the
    /// pointer or a drag is on, until no button is held; the popups, until Smithay's grab ends; the
    /// keys, until none is held.
    pointer_apart: bool,
    popups_apart: bool,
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
    pub(crate) fn new(data: &SeatData) -> SeatCheck {
        let keymap = data.keyboard.keymap_file();
        let input = match &data.keymap {
            Some(own) => Input::new(own),
            // The owner's seat, which takes no key headless.
            None => Input::new(&agents_keymap()),
        };
        SeatCheck {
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
            holders: Vec::new(),
            keys_pressed: Vec::new(),
            pressed_on: Vec::new(),
            waits_for_a_look: false,
            pointer_apart: false,
            popups_apart: false,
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
        self.notice_keymaps(data, stamp, &mut differences);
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
                self.on(state, data, |input, space, out| {
                    input.seat_mut().look_again(stamp, space, out)
                });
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
                    self.popups_root = Some(root.clone());
                    self.popup_serial = Some(serial);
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
                self.takes_keymap(device, data, stamp);
                self.modifiers_asked.retain(|(known, _)| *known != device);
                self.modifiers_asked.push((device, asked));
                let done = self.handle(state, data, device, Act::Modifiers(asked), stamp);
                differences.between("modifiers are taken", &Ok(()), &done);
                // None at all do not take the seat from the keyboard that has it.
                let set = modifiers(data);
                if set.depressed | set.latched | set.locked != 0 {
                    self.compare_keymaps(&mut differences);
                }
            }
            Did::KeyboardGone { source } => {
                let device = keyboard_device(state, source);
                self.brought.retain(|(known, _)| *known != device);
                let known = self.modifiers_asked.iter().position(|it| it.0 == device);
                if let Some(index) = known {
                    let (_, asked) = self.modifiers_asked.remove(index);
                    // Whatever group it asked, it chose one.
                    let asked = Modifiers { group: 1, ..asked };
                    let before = match self.modifiers_apart.take() {
                        Some((_, before)) => before,
                        None => Some(Modifiers::default()),
                    };
                    let apart = before.map(|before| both(before, asked));
                    let difference = SeatDifference::ModifiersOfADeviceGone;
                    self.modifiers_apart = Some((difference, apart));
                }
                let before = self.input.seat().modifiers().depressed;
                self.on(state, data, |input, space, out| {
                    input.device_gone(device, || stamp, space, out);
                });
                self.keys_pressed.retain(|(holder, _)| *holder != device);
                // What a key held does comes back, once who undid it is gone.
                if !self.keys_pressed.is_empty()
                    && let Some((_, Some(apart))) = &mut self.modifiers_apart
                {
                    apart.depressed |= self.input.seat().modifiers().depressed & !before;
                }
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
        if data.pressed_buttons.is_empty() && !self.popups_apart {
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
        let waits_for_a_look = self.waits_for_a_look;
        let had_popups = !self.input.seat().popups().is_empty();
        let mut menu_took_the_pointer = false;
        if pressed {
            self.holders.push((button, device));
            let on = self.input.seat().pointer_on().map(|on| on.surface);
            menu_took_the_pointer = waits_for_a_look
                && had_popups
                && on.is_none()
                && self.input.seat().buttons().next().is_some()
                && self.names.living(pointer_focus(data)).is_some();
            if self.waits_for_a_look
                && !had_popups
                && self.input.seat().buttons().next().is_none()
                && self.names.living(pointer_focus(data)) != on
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
        }
        let was_apart = self.pointer_apart;
        let closes_menus = pressed && had_popups && self.input.seat().popups().is_empty();
        if closes_menus && menu_took_the_pointer {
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
        } else if !pressed && sent.yuna.is_none() && had_popups && waits_for_a_look {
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
        if !given && done.is_ok() && !before.popups().is_empty() {
            self.listed.insert(SeatDifference::DragFromAMenu);
            *self.input.seat_mut() = before;
        } else if !self.pointer_apart {
            differences.between("a drag is given", &given, &done.is_ok());
        }
        if given {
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
        self.takes_keymap(device, data, stamp);
        let key = linux_code(key);
        let holds = self.keys_pressed.contains(&(device, key));
        self.keys_pressed.retain(|held| *held != (device, key));
        let another_holds = self.keys_pressed.iter().any(|(_, held)| *held == key);
        if pressed {
            self.keys_pressed.push((device, key));
        }
        let done = self.handle(state, data, device, Act::Key { key, pressed }, stamp);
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

    /// Smithay's keyboard, or the seat's own, has another keymap.
    fn notice_keymaps(&mut self, data: &SeatData, stamp: Stamp, differences: &mut Differences) {
        let keymap = data.keyboard.keymap_file();
        if keymap.id() != self.keymap.0 {
            self.keymap = (keymap.id(), given(&keymap));
            self.modifiers_apart = Some((SeatDifference::ModifiersOfAKeymap, None));
        }
        if data.own_keymap.id() != self.own
            && let Some(own) = &data.keymap
        {
            self.own = data.own_keymap.id();
            let done = self.input.set_own_keymap(own, stamp, &mut Vec::new());
            differences.between("the seat's keymap changes", &Ok(()), &done);
        }
    }

    /// `device` has the keymap that Smithay's keyboard switched to for it. When another was in use
    /// with keys held, Smithay keeps them.
    fn takes_keymap(&mut self, device: Device, data: &SeatData, stamp: Stamp) {
        let holds = !self.keys_held().is_empty() || !data.keyboard.pressed_keys().is_empty();
        if holds && !self.has_smithays_keymap() {
            self.listed.insert(SeatDifference::KeysOfAKeymap);
            self.keys_apart = true;
        }
        let known = self.brought.iter().position(|(known, _)| *known == device);
        let keymap = if self.keymap.0 == self.own {
            None
        } else {
            Some(&self.keymap.1)
        };
        let has_it = match known {
            Some(index) => keymap.is_some() && self.brought[index].1 == self.keymap.0,
            None => keymap.is_none(),
        };
        if has_it {
            return;
        }
        let out = &mut Vec::new();
        self.input.give_keymap(device, keymap, || stamp, out);
        if let Some(index) = known {
            self.brought.remove(index);
        }
        if known.is_none() || keymap.is_none() {
            // It leaves its keyboard for another, and lets go of the keys that it held there.
            self.keys_pressed.retain(|(holder, _)| *holder != device);
        }
        if keymap.is_some() {
            self.brought.push((device, self.keymap.0));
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
        self.pressed_on
            .retain(|(_, surface, _)| !gone.contains(surface));
        let dragged = self.input.seat().drag().is_some();
        for surface in gone {
            self.on(state, data, |input, space, out| {
                input.seat_mut().surface_gone(surface, stamp, space, out);
            });
        }
        if dragged && self.input.seat().drag().is_none() {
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
            let smithay = self.names.living(data.keyboard.current_focus());
            let yuna = self.input.seat().keyboard_on().map(|on| on.surface);
            differences.between("the keyboard is on", &smithay, &yuna);
        }
        // A drag may be cancelled in the midst of a release, which follows.
        if !matches!(did, Did::DragCancelled) {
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
