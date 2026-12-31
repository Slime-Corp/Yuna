//! What takes the seat for a while: a held button, a window's popups, a drag.

use yuna_types::{ClientId, SurfaceId};

use crate::{Event, KeyboardTarget, On, Seat, Space, Stamp, Target};

/// A drag, named by the core.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DragId(pub u64);

/// A client's request to drag something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragRequest {
    /// The drag's name.
    pub drag: DragId,
    /// The client that asks.
    pub client: ClientId,
    /// The serial it names.
    pub serial: u32,
}

/// Why a drag does not start: another goes on, or the serial is not that of the press that holds the
/// pointer, sent to this client. A second button's press is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragRefusal;

/// A popup's request to grab the seat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PopupRequest {
    /// The popup's surface.
    pub popup: SurfaceId,
    /// The surface that it opens on: its window's, or a popup's.
    pub parent: SurfaceId,
    /// The main surface of its window.
    pub root: SurfaceId,
    /// Whether the keyboard goes to the popup though its root does not have it, as from a bar, which takes
    /// none: it goes back to where it was once the popups close.
    pub borrows_keyboard: bool,
    /// Their client.
    pub client: ClientId,
    /// The serial it names.
    pub serial: u32,
}

/// Why a popup does not grab the seat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupRefusal {
    /// Its serial names no press that its client was sent, nor the keyboard's `enter`; or an old
    /// press, or one on another window. The popup is to be dismissed.
    Serial,
    /// Its parent is a popup that grabs the seat under another, or it grabs the seat already: the
    /// grab ends, and the popup is dismissed with the others.
    NotTopmost,
    /// Its parent is a popup that does not grab the seat, which xdg-shell makes an error of its
    /// client's.
    ParentWithoutGrab,
}

/// What keeps the pointer from what is under it, while a button is held.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Hold {
    /// A button pressed on a surface, or on none, keeps the pointer there.
    Button(Option<Target>),
    /// A drag: the pointer is on no surface.
    Drag(Drag),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Drag {
    pub id: DragId,
    /// Where its button was pressed: the drag ends with that surface.
    pub from: On,
    /// What it is over, and its place there.
    pub over: Option<On>,
    /// Whether it enters nothing before the pointer moves or looks again: it is not the first of its
    /// press, and a client that starts one at each `enter` must not make the seat run in circles.
    pub waits: bool,
}

/// The popups that grab the seat over a window: the keyboard is on the topmost, the pointer on their
/// client's surfaces alone, and a press elsewhere dismisses them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Popups {
    pub root: SurfaceId,
    /// Where the keyboard was asked to be as they took it from there; none when they are to have it from
    /// their root alone.
    pub borrowed_from: Option<Option<KeyboardTarget>>,
    pub client: ClientId,
    /// What the last grab given named: the same shows that another popup answers the same action,
    /// though the keyboard entered the popup since.
    pub serial: u32,
    /// One at least, each opened on the one before.
    pub stack: Vec<SurfaceId>,
}

impl Popups {
    /// Whether they have the keyboard while it is asked to be on `wanted`.
    pub(crate) fn have_keyboard(&self, wanted: Option<KeyboardTarget>) -> bool {
        wanted.is_some_and(|wanted| wanted.surface == self.root)
            || self.borrowed_from == Some(wanted)
    }
}

impl Seat {
    /// Starts a drag from the button that holds the pointer, the first pressed, whose press the client
    /// was sent with the request's serial; none while another drag goes on. The pointer leaves its
    /// surface: the drag has it until the last button is released, which drops it, or
    /// [`cancel_drag`](Seat::cancel_drag).
    pub fn start_drag(
        &mut self,
        request: DragRequest,
        stamp: Stamp,
        space: &mut impl Space,
        out: &mut Vec<Event>,
    ) -> Result<(), DragRefusal> {
        if self.drag().is_some() {
            return Err(DragRefusal);
        }
        let named = self.buttons.iter_mut().find_map(|held| {
            let (serial, on) = held.press?;
            let is_named = serial == request.serial && on.client == request.client;
            is_named.then_some((on, &mut held.dragged))
        });
        let Some((from, dragged)) = named else {
            return Err(DragRefusal);
        };
        let waits = std::mem::replace(dragged, true);
        self.take_presses_from_clients();
        self.hold = Some(Hold::Drag(Drag {
            id: request.drag,
            from,
            over: None,
            waits,
        }));
        self.aim(false, stamp, space, out);
        Ok(())
    }

    /// Ends the presses for the clients that were sent them: they are told no release, but that the
    /// pointer left.
    fn take_presses_from_clients(&mut self) {
        for index in 0..self.buttons.len() {
            let held = &mut self.buttons[index];
            let left = held.left;
            if let Some(client) = held.told.take().filter(|_| !left) {
                self.owe_leave(client);
            }
        }
    }

    /// Ends all that holds the seat: popups are dismissed, a drag ends without a drop, a button held
    /// keeps the pointer nowhere, and the fingers down touch nothing. No client is told the release of
    /// a button, those touched are told that their touch is cancelled, and no request may name such a
    /// press any more. The session is locked so: `space` no longer finds what is behind, and the core
    /// gives the keyboard to another surface.
    pub fn end_grabs(&mut self, stamp: Stamp, space: &mut impl Space, out: &mut Vec<Event>) {
        self.dismiss_popups(out);
        self.take_all_fingers(out);
        self.take_presses_from_clients();
        for held in &mut self.buttons {
            held.press = None;
        }
        self.last_press = None;
        self.focus_keyboard(stamp, out);
        if let Some(drag) = self.drag() {
            self.end_drag(drag, false, stamp, space, out);
        } else {
            self.hold = None;
            self.aim(false, stamp, space, out);
        }
    }

    /// Ends the drag without a drop: its source is gone. Nothing when it is not the seat's drag.
    pub fn cancel_drag(
        &mut self,
        drag: DragId,
        stamp: Stamp,
        space: &mut impl Space,
        out: &mut Vec<Event>,
    ) {
        if self.drag() == Some(drag) {
            self.end_drag(drag, false, stamp, space, out);
        }
    }

    /// The last button is released: the drag is dropped where it is.
    pub(crate) fn drop_drag(&mut self, stamp: Stamp, space: &mut impl Space, out: &mut Vec<Event>) {
        let Some(Hold::Drag(Drag { id, over, .. })) = self.hold else {
            return;
        };
        if let Some(over) = over {
            self.settle(over.client, false, stamp, out);
            out.push(Event::DragDrop {
                drag: id,
                client: over.client,
                surface: over.surface,
            });
        }
        self.end_drag(id, true, stamp, space, out);
    }

    pub(crate) fn end_drag(
        &mut self,
        drag: DragId,
        released: bool,
        stamp: Stamp,
        space: &mut impl Space,
        out: &mut Vec<Event>,
    ) {
        let over = self.over().map(|(_, over)| over.client);
        self.hold = None;
        if let Some(client) = over {
            // A client that was sent the drop is told that the drag left at once, read or not.
            if released || !self.is_congested(client) {
                self.settle_drag(client, false, stamp, out);
                self.forget_told_nothing();
            }
        }
        out.push(Event::DragEnded { drag, released });
        self.aim(false, stamp, space, out);
    }

    /// The seat's drag.
    pub fn drag(&self) -> Option<DragId> {
        match &self.hold {
            Some(Hold::Drag(drag)) => Some(drag.id),
            _ => None,
        }
    }

    /// The surface that the drag is over; its client may not have been told yet.
    pub fn drag_over(&self) -> Option<On> {
        self.over().map(|(_, over)| over)
    }

    /// The drag, and what it is over.
    pub(crate) fn over(&self) -> Option<(DragId, On)> {
        match &self.hold {
            Some(Hold::Drag(drag)) => drag.over.map(|over| (drag.id, over)),
            _ => None,
        }
    }

    /// Gives a popup the seat: the keyboard goes to it, and the pointer stays on its client's
    /// surfaces until a press elsewhere. A popup on the topmost one joins its grab; one on the
    /// window ends the grab before it.
    ///
    /// On an error the popup is to be dismissed, unless [`PopupRefusal::ParentWithoutGrab`], which
    /// is its client's protocol error.
    pub fn grab_for_popup(
        &mut self,
        request: PopupRequest,
        stamp: Stamp,
        space: &mut impl Space,
        out: &mut Vec<Event>,
    ) -> Result<(), PopupRefusal> {
        let stack = self
            .popups
            .as_ref()
            .filter(|popups| popups.root == request.root)
            .map_or(&[][..], |popups| &popups.stack);
        let asks_again = stack.contains(&request.popup);
        let on_topmost = stack.last() == Some(&request.parent) && !asks_again;
        if request.parent != request.root && !stack.contains(&request.parent) {
            return Err(PopupRefusal::ParentWithoutGrab);
        }
        if !self.serial_opens_popup(&request) {
            return Err(PopupRefusal::Serial);
        }
        if on_topmost {
            if let Some(popups) = &mut self.popups {
                popups.serial = request.serial;
                popups.stack.push(request.popup);
            }
        } else {
            self.dismiss_popups(out);
            if request.parent != request.root || asks_again {
                self.focus_keyboard(stamp, out);
                self.aim(false, stamp, space, out);
                return Err(PopupRefusal::NotTopmost);
            }
            self.popups = Some(Popups {
                root: request.root,
                borrowed_from: request.borrows_keyboard.then_some(self.wanted),
                client: request.client,
                serial: request.serial,
                stack: vec![request.popup],
            });
            // The menu may open while the button is still held: the pointer goes on to it.
            if matches!(self.hold, Some(Hold::Button(_))) {
                self.hold = None;
            }
        }
        self.focus_keyboard(stamp, out);
        self.aim(false, stamp, space, out);
        Ok(())
    }

    /// Whether the request answers the user: it names the last button pressed or finger put down, if it
    /// was on the popup's window, wherever the keyboard is; or, on the window that has the keyboard, itself or
    /// by its popups, the keyboard's `enter`, the last key pressed, or what the popups that grab the seat
    /// named. A popup that would borrow the keyboard names a press that no key followed: it would take the
    /// next ones from who types elsewhere since.
    fn serial_opens_popup(&self, request: &PopupRequest) -> bool {
        let popups = self.popups.as_ref();
        let has_keyboard = self
            .wanted
            .is_some_and(|wanted| wanted.surface == request.root)
            || popups.is_some_and(|it| it.root == request.root && it.have_keyboard(self.wanted));
        let entered = self
            .focus
            .is_some_and(|focus| focus.client == request.client)
            && self.entered_with == Some(request.serial);
        let named_before =
            popups.is_some_and(|it| it.root == request.root && it.serial == request.serial);
        let key_pressed = self
            .actions
            .last_key_press()
            .is_some_and(|key| (key.serial, key.client) == (request.serial, request.client));
        let takes_it = request.borrows_keyboard && !has_keyboard;
        let pressed = self.last_press == Some((request.serial, request.root))
            && !(takes_it && self.actions.typed_since(request.serial, request.client));
        pressed || (has_keyboard && (entered || key_pressed || named_before))
    }

    /// A popup is closed or dismissed, and those opened on it with it: the keyboard goes to the one
    /// below, or back to the window.
    pub fn popup_closed(
        &mut self,
        popup: SurfaceId,
        stamp: Stamp,
        space: &mut impl Space,
        out: &mut Vec<Event>,
    ) {
        let Some(popups) = &mut self.popups else {
            return;
        };
        let Some(index) = popups.stack.iter().position(|it| *it == popup) else {
            return;
        };
        popups.stack.truncate(index);
        if popups.stack.is_empty() {
            self.popups = None;
        }
        self.focus_keyboard(stamp, out);
        self.aim(false, stamp, space, out);
    }

    /// Ends the popups' grab; the caller then moves the keyboard and the pointer.
    pub(crate) fn dismiss_popups(&mut self, out: &mut Vec<Event>) {
        if let Some(popups) = self.popups.take() {
            out.push(Event::DismissPopups(popups.stack));
        }
    }

    /// The popups that grab the seat, the topmost last.
    pub fn popups(&self) -> &[SurfaceId] {
        self.popups.as_ref().map_or(&[], |popups| &popups.stack)
    }
}
