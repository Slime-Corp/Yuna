//! What takes the seat for a while: a held button, a window's popups, a drag.

use yuna_types::{ClientId, SurfaceId};

use crate::{ActionKind, Event, On, Seat, Space, Stamp, Target};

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

/// Why a drag does not start: no button is held whose press the client was sent with that serial.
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
    /// Their client.
    pub client: ClientId,
    /// The serial it names.
    pub serial: u32,
}

/// Why a popup does not grab the seat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupRefusal {
    /// Its serial names no press that its client was sent, nor the keyboard's `enter`; or an old
    /// press, while the keyboard is on another window. The popup is to be dismissed.
    Serial,
    /// Its parent is a popup that grabs the seat under another: the grab ends, and the popup is
    /// dismissed with the others.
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
    pub client: ClientId,
    /// What the last grab given named: the same shows that another popup answers the same action,
    /// though the keyboard entered the popup since.
    pub serial: u32,
    /// One at least, each opened on the one before.
    pub stack: Vec<SurfaceId>,
}

impl Seat {
    /// Starts a drag from a button held whose press the client was sent with the request's serial,
    /// and that no drag has taken. The pointer leaves its surface: the drag has it until the last
    /// button is released, which drops it, or [`cancel_drag`](Seat::cancel_drag).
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
        // The drag ends the presses for the client: it is told no release, but that the pointer left.
        for index in 0..self.buttons.len() {
            let held = &mut self.buttons[index];
            let left = held.left;
            if let Some(client) = held.told.take().filter(|_| !left) {
                self.owe_leave(client);
            }
        }
        self.hold = Some(Hold::Drag(Drag {
            id: request.drag,
            from,
            over: None,
            waits,
        }));
        self.aim(false, stamp, space, out);
        Ok(())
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
        let on_topmost = stack.last() == Some(&request.parent);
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
            if request.parent != request.root {
                self.focus_keyboard(stamp, out);
                self.aim(false, stamp, space, out);
                return Err(PopupRefusal::NotTopmost);
            }
            self.popups = Some(Popups {
                root: request.root,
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

    /// Whether the request answers the user: it names the keyboard's `enter` on the client, what the
    /// popups that grab the seat over the same window named, or a press that the client was sent, on
    /// the window that has the keyboard or, wherever the keyboard is, the last button pressed.
    fn serial_opens_popup(&self, request: &PopupRequest) -> bool {
        let has_keyboard = self
            .wanted
            .is_some_and(|wanted| wanted.surface == request.root);
        let entered = self
            .focus
            .is_some_and(|focus| focus.client == request.client)
            && self.entered_with == Some(request.serial);
        let popups = self.popups.as_ref();
        let named_before =
            popups.is_some_and(|it| it.root == request.root && it.serial == request.serial);
        if has_keyboard && (entered || named_before) {
            return true;
        }
        let Some((_, action)) = self.actions.find(request.serial, request.client) else {
            return false;
        };
        let last_button =
            action.kind == ActionKind::Button && self.actions.last_button_press() == Some(action);
        action.pressed && (has_keyboard || last_button)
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
