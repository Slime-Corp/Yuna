//! The manager's handling of X11's events: the windows it follows, from their creation to their
//! destruction, what they ask, their properties' changes, X11's stacking of the root's children,
//! and the client messages it takes; the selections' and the drags' events go on to
//! `bridge.rs` and `xdnd.rs`.
//!
//! It is apart from Yuna's commands (`commands.rs`), so that what X11 tells the manager and what
//! Yuna asks of it read one at a time. `serve.rs` reads the events and hands each to
//! [`Manager::event`]; `reading.rs` reads the properties they call for; the state they change is
//! `lib.rs`'s.

use uwui_x11::connection::{Failure as Refusal, Happened, RequestNumber};
use uwui_x11::protocol::Event;
use uwui_x11::protocol::sync::{Alarm, DestroyAlarm};
use uwui_x11::protocol::xproto::{
    Atom, ChangeWindowAttributes, ChangeWindowAttributesValues, ClientMessage, ConfigWindow,
    ConfigureNotify, ConfigureRequest, DeleteProperty, EventMask, Place, Window, error,
};

use super::messages::{ManagerEvent, StateAction, StateChange};
use super::reading::Read;
use super::{
    Failure, ICONIC_STATE, MAX_PROPERTIES_PER_CLIENT, Manager, NONE, Tracked, WITHDRAWN_STATE,
};
use crate::properties::{Properties, X11Rect};

/// `_NET_WM_STATE`'s actions (EWMH, `_NET_WM_STATE`).
const STATE_REMOVE: u32 = 0;
const STATE_ADD: u32 = 1;
const STATE_TOGGLE: u32 = 2;

impl Manager<'_> {
    /// Handles a request of the manager's that failed: on a window its client destroyed meanwhile, most
    /// often.
    pub(super) fn refused(&mut self, refusal: Refusal) -> Result<(), Failure> {
        tracing::debug!(?refusal, "an X11 request of the manager failed");
        if refusal.code != error::WINDOW {
            return Ok(());
        }
        self.bridge.window_failed(refusal.value)?;
        self.xdnd.window_destroyed(refusal.value)
    }

    /// Handles one X11 event.
    pub(super) async fn event(&mut self, happened: Happened) -> Result<(), Failure> {
        let Happened {
            event,
            is_from_a_client,
            request,
            ..
        } = happened;
        // Any X11 client may send any event to any window (`SendEvent`): the server marks it as
        // sent. Only client messages and a selection owner's answers are meant to come so;
        // another sent event, a made-up `DestroyNotify` or `MapRequest` of another program's
        // window, is taken as nothing.
        if is_from_a_client && !matches!(event, Event::ClientMessage(_) | Event::SelectionNotify(_))
        {
            tracing::trace!(?event, "an event another X11 client made up, left");
            return Ok(());
        }
        match event {
            Event::CreateNotify(created) if created.parent == self.root => {
                let geometry = X11Rect {
                    x: i32::from(created.x),
                    y: i32::from(created.y),
                    width: u32::from(created.width),
                    height: u32::from(created.height),
                };
                self.track(created.window, geometry, created.override_redirect)
                    .await?;
            }
            Event::ReparentNotify(moved) if moved.window != self.own => {
                if moved.parent == self.root {
                    let geometry = X11Rect {
                        x: i32::from(moved.x),
                        y: i32::from(moved.y),
                        ..X11Rect::default()
                    };
                    self.track(moved.window, geometry, moved.override_redirect)
                        .await?;
                } else {
                    self.forget(moved.window, request);
                }
            }
            Event::DestroyNotify(destroyed) => {
                self.bridge.window_destroyed(destroyed.window);
                self.xdnd.window_destroyed(destroyed.window)?;
                self.forget(destroyed.window, request);
            }
            Event::MapRequest(request) => {
                let past_limit = self
                    .windows
                    .get_mut(&request.window)
                    .is_some_and(|tracked| {
                        tracked.override_redirect = false;
                        tracked.past_limit
                    });
                if past_limit {
                    self.map(request.window)?;
                } else {
                    self.post(ManagerEvent::MapRequest(request.window));
                }
            }
            Event::MapNotify(mapped) => {
                let window = mapped.window;
                let override_redirect = mapped.override_redirect;
                self.xdnd.mapped(window)?;
                if let Some(tracked) = self.windows.get_mut(&window)
                    && !tracked.mapped
                {
                    tracked.mapped = true;
                    tracked.override_redirect = override_redirect;
                    if self.told(window) {
                        self.post(ManagerEvent::Mapped {
                            window,
                            override_redirect,
                        });
                        self.post_place_in_stacking(window);
                    }
                }
            }
            Event::UnmapNotify(unmapped) if unmapped.window == self.xdnd.proxy() => {
                self.xdnd.proxy_unmapped();
            }
            // A client withdrawing its window sends a synthetic one too (ICCCM 4.1.4): either
            // comes first, the other finds it unmapped.
            Event::UnmapNotify(unmapped) => self.unmapped(unmapped.window)?,
            Event::ConfigureNotify(configured) => self.configured(&configured)?,
            Event::CirculateNotify(circulated) => {
                let window = circulated.window;
                let above = match circulated.place {
                    Place::ON_TOP => self.order.iter().rev().find(|&&w| w != window).copied(),
                    _ => None,
                };
                self.restacked(window, above);
                self.keep_below_the_floor(window)?;
            }
            Event::ConfigureRequest(request) => self.configure_request(&request),
            Event::PropertyNotify(changed) => {
                self.bridge.property(&changed).await?;
                self.property_changed(changed.window, changed.atom).await?;
            }
            Event::ClientMessage(message) if self.xdnd.takes(&message) => {
                self.xdnd.client_message(&message, &mut self.bridge).await?;
            }
            Event::ClientMessage(message) => self.client_message(&message, is_from_a_client),
            Event::XfixesSelectionNotify(changed)
                if changed.selection == self.atoms.XdndSelection =>
            {
                self.xdnd.owner_changed(&changed, &mut self.bridge)?;
            }
            Event::XfixesSelectionNotify(changed) => self.bridge.owner_changed(&changed).await?,
            Event::SelectionNotify(answer) => {
                self.xdnd.converted(&answer)?;
                let xdnd = &self.xdnd;
                self.bridge
                    .converted(&answer, |drag: u64| xdnd.drag_time(drag))
                    .await?;
            }
            // The keyboard may have come to one of the seat's X11 windows just before the
            // request that follows from it, or a drag moved: the commands sent so far are
            // carried out first.
            Event::SelectionRequest(request) if request.selection == self.atoms.XdndSelection => {
                self.take_commands().await?;
                self.xdnd.requested(&request, &mut self.bridge)?;
            }
            Event::SelectionRequest(request) => {
                self.take_commands().await?;
                self.bridge.requested(&request)?;
            }
            Event::SyncAlarmNotify(alarm) => {
                if let Some(&window) = self.alarms.get(&alarm.alarm) {
                    let value = alarm.counter_value;
                    // A counter below 0 has reached no value Yuna sends.
                    let value = (i64::from(value.hi) << 32 | i64::from(value.lo)).max(0) as u64;
                    self.post(ManagerEvent::SyncCounter { window, value });
                }
            }
            event => tracing::trace!(?event, "an X11 event the manager leaves"),
        }
        Ok(())
    }

    /// Follows a new top-level window: its properties' changes, its properties now and its
    /// process, posted together. A window past its client's [`MAX_PROPERTIES_PER_CLIENT`] is
    /// followed without them, and never posted.
    async fn track(
        &mut self,
        window: Window,
        geometry: X11Rect,
        override_redirect: bool,
    ) -> Result<(), Failure> {
        let is_own = [self.own, self.xdnd.proxy(), self.floor].contains(&window);
        if is_own || self.windows.contains_key(&window) {
            return Ok(());
        }
        let client = window & !self.resource_mask;
        let with_properties = self.with_properties.entry(client).or_default();
        let past_limit = *with_properties >= MAX_PROPERTIES_PER_CLIENT;
        let mut tracked = Tracked {
            properties: Properties::default(),
            geometry,
            override_redirect,
            mapped: false,
            managed: false,
            logged: false,
            alarm: None,
            commits_held: false,
            iconic: false,
            past_limit,
        };
        // A window made or reparented to the root goes on top of its siblings.
        self.order.push(window);
        if past_limit {
            tracing::debug!(
                window,
                "an X11 window past its client's limit is followed without its properties"
            );
            self.windows.insert(window, tracked);
            return self.put_below_the_floor(window);
        }
        *with_properties += 1;
        // Selected before the properties are read, so that no change between falls through.
        self.connection.send(&ChangeWindowAttributes {
            window,
            value_list: ChangeWindowAttributesValues {
                event_mask: Some(EventMask::PROPERTY_CHANGE),
                ..Default::default()
            },
        })?;
        let pid = self.pid_of(window).await?;
        for (read, raw) in self.read_all(window).await? {
            self.apply(window, &mut tracked, read, raw.as_ref());
        }
        let properties = Box::new(tracked.properties.clone());
        self.windows.insert(window, tracked);
        self.post(ManagerEvent::Created {
            window,
            client,
            override_redirect,
            geometry,
            pid,
            properties,
        });
        Ok(())
    }

    /// Forgets a window gone from the root, and tells Yuna, if Yuna was told of it. X11 had read the
    /// manager's requests up to `read` as it went.
    fn forget(&mut self, window: Window, read: RequestNumber) {
        self.bridge.window_left(window);
        let Some(tracked) = self.windows.remove(&window) else {
            return;
        };
        self.order.retain(|&stacked| stacked != window);
        // Another window may take its id: it was not stacked yet.
        if let Some(place) = self.restacked.iter().position(|&stacked| stacked == window) {
            self.restacked.remove(place);
            if self.restacked_by.is_some_and(|last| read < last) {
                // It went before X11 stacked the windows: X11 refused to put the one above it there,
                // and those above that one followed it.
                self.in_place = self.in_place.min(place);
            } else if place < self.in_place {
                self.in_place -= 1;
            }
        }
        self.unlist(window);
        if tracked.past_limit {
            return;
        }
        let client = window & !self.resource_mask;
        if let Some(count) = self.with_properties.get_mut(&client) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.with_properties.remove(&client);
            }
        }
        if let Some((alarm, _)) = tracked.alarm {
            self.destroy_alarm(alarm);
        }
        self.post(ManagerEvent::Destroyed(window));
    }

    /// A window moved, changed size or was restacked. An override-redirect window's new
    /// rectangle goes to Yuna, which draws it where its client puts it; so does its new place in
    /// the stacking once it is mapped. A managed window's place is Yuna's own already. A window past its
    /// client's limit that its client raised above the floor goes back below it.
    fn configured(&mut self, configured: &ConfigureNotify) -> Result<(), Failure> {
        let window = configured.window;
        let above = Some(configured.above_sibling).filter(|&sibling| sibling != NONE);
        let Some(tracked) = self.windows.get_mut(&window) else {
            // The proxy, raised: its place counts for the menus mapped above it.
            if window == self.xdnd.proxy() {
                self.restacked(window, above);
            }
            return Ok(());
        };
        let rect = X11Rect {
            x: i32::from(configured.x),
            y: i32::from(configured.y),
            width: u32::from(configured.width),
            height: u32::from(configured.height),
        };
        let moved = std::mem::replace(&mut tracked.geometry, rect) != rect;
        tracked.override_redirect = configured.override_redirect;
        let posted = tracked.override_redirect && moved && !tracked.past_limit;
        if posted {
            self.post(ManagerEvent::Configured { window, rect });
        }
        self.restacked(window, above);
        self.keep_below_the_floor(window)
    }

    /// Puts `window` back below the floor if it is one past its client's limit, and its client raised it.
    fn keep_below_the_floor(&self, window: Window) -> Result<(), Failure> {
        let is_past_limit = |tracked: &Tracked| tracked.past_limit;
        if !self.windows.get(&window).is_some_and(is_past_limit) {
            return Ok(());
        }
        // From the bottom up, the floor is met first only when the window lies above it.
        let mut order = self.order.iter();
        let first = order.find(|&&stacked| stacked == window || stacked == self.floor);
        if first == Some(&self.floor) {
            self.put_below_the_floor(window)?;
        }
        Ok(())
    }

    /// `window` now lies just above `above` in X11's stacking, or at the bottom with none; a
    /// sibling the manager does not follow puts it at the bottom. Yuna is told when it is a mapped
    /// override-redirect window whose place changed.
    fn restacked(&mut self, window: Window, above: Option<Window>) {
        let Some(from) = self.order.iter().position(|&stacked| stacked == window) else {
            return;
        };
        self.order.remove(from);
        let to = above
            .and_then(|above| self.order.iter().position(|&stacked| stacked == above))
            .map_or(0, |below| below + 1);
        self.order.insert(to, window);
        if from != to {
            self.post_place_in_stacking(window);
        }
    }

    /// Tells Yuna where `window`, if it is a mapped override-redirect window it was told of, lies
    /// among the others: just above the first one mapped below it.
    fn post_place_in_stacking(&self, window: Window) {
        let is_menu = |window: &Window| {
            self.windows.get(window).is_some_and(|tracked| {
                tracked.mapped && tracked.override_redirect && !tracked.past_limit
            })
        };
        if !is_menu(&window) {
            return;
        }
        let above = self
            .order
            .iter()
            .take_while(|&&stacked| stacked != window)
            .filter(|stacked| is_menu(stacked))
            .last()
            .copied();
        self.post(ManagerEvent::Restacked { window, above });
    }

    /// A window was unmapped: a managed one is withdrawn (ICCCM 4.1.4) and leaves the lists. Its
    /// `_NET_WM_STATE` goes, as EWMH asks of a manager at withdrawal: mapped again, the window
    /// starts from what its client sets then, not from the states it had.
    fn unmapped(&mut self, window: Window) -> Result<(), Failure> {
        self.bridge.window_left(window);
        let Some(tracked) = self.windows.get_mut(&window) else {
            return Ok(());
        };
        if !tracked.mapped {
            return Ok(());
        }
        tracked.mapped = false;
        tracked.iconic = false;
        let told = !tracked.past_limit;
        if std::mem::take(&mut tracked.managed) {
            self.connection.set32(
                window,
                self.atoms.WM_STATE,
                self.atoms.WM_STATE,
                &[WITHDRAWN_STATE, NONE],
            )?;
            self.connection.send(&DeleteProperty {
                window,
                property: self.atoms._NET_WM_STATE,
            })?;
            // Held for a sync request that will not be answered now: Xwayland reads it again
            // when the window is mapped, and would never commit it.
            if std::mem::take(&mut tracked.commits_held) {
                self.connection.send(&DeleteProperty {
                    window,
                    property: self.atoms._XWAYLAND_ALLOW_COMMITS,
                })?;
            }
            self.unlist(window);
        }
        if told {
            self.post(ManagerEvent::Unmapped(window));
        }
        Ok(())
    }

    /// Takes `window` out of `_NET_CLIENT_LIST` and `_NET_CLIENT_LIST_STACKING`, if it is there.
    fn unlist(&mut self, window: Window) {
        let listed = self.clients.contains(&window);
        self.clients.retain(|&listed| listed != window);
        self.stacking.retain(|&listed| listed != window);
        if listed {
            self.publish_lists();
        }
    }

    /// Passes a client's `ConfigureRequest` to Yuna: what it asks, its current place on the axes
    /// it does not name. Its stacking is left: Yuna stacks windows. A window Yuna was not told of
    /// keeps its size.
    fn configure_request(&self, request: &ConfigureRequest) {
        if !self.told(request.window) {
            return;
        }
        let current = self
            .windows
            .get(&request.window)
            .map_or_else(X11Rect::default, |tracked| tracked.geometry);
        let mask = request.value_mask;
        let asked = X11Rect {
            x: if mask.contains(ConfigWindow::X) {
                i32::from(request.x)
            } else {
                current.x
            },
            y: if mask.contains(ConfigWindow::Y) {
                i32::from(request.y)
            } else {
                current.y
            },
            width: if mask.contains(ConfigWindow::WIDTH) {
                u32::from(request.width)
            } else {
                current.width
            },
            height: if mask.contains(ConfigWindow::HEIGHT) {
                u32::from(request.height)
            } else {
                current.height
            },
        };
        self.post(ManagerEvent::ConfigureRequest {
            window: request.window,
            asked,
        });
    }

    /// A property changed: when Yuna reads it, read again, and every property posted.
    async fn property_changed(&mut self, window: Window, atom: Atom) -> Result<(), Failure> {
        let Some(read) = Read::ALL
            .into_iter()
            .find(|read| read.atom(&self.atoms) == atom)
        else {
            return Ok(());
        };
        if !self.told(window) {
            return Ok(());
        }
        let Some(mut tracked) = self.windows.remove(&window) else {
            return Ok(());
        };
        let raw = self.read_one(window, read).await?;
        self.apply(window, &mut tracked, read, raw.as_ref());
        // Another counter: the next sync request watches it from 0, as Yuna counts again.
        if let Some((alarm, counter)) = tracked.alarm
            && tracked.properties.sync_counter != Some(counter)
        {
            tracked.alarm = None;
            self.destroy_alarm(alarm);
        }
        let properties = Box::new(tracked.properties.clone());
        self.windows.insert(window, tracked);
        self.post(ManagerEvent::Properties { window, properties });
        Ok(())
    }

    /// The client messages the manager takes; others are left. A request to be minimised, by
    /// `WM_CHANGE_STATE` or `_NET_WM_STATE_HIDDEN`, goes to Yuna, which decides.
    fn client_message(&self, message: &ClientMessage, is_from_a_client: bool) {
        let atoms = &self.atoms;
        let data = message.data.data32();
        let window = message.window;
        if message.format != 32 {
            return;
        }
        if message.type_ == atoms.WL_SURFACE_SERIAL {
            // Xwayland delivers its own from within the server; a copy with SendEvent's bit came
            // from a client, which could pair its window with another's surface.
            if is_from_a_client {
                tracing::debug!(window, "a WL_SURFACE_SERIAL sent by a client is ignored");
                return;
            }
            if !self.told(window) {
                return;
            }
            let serial = u64::from(data[0]) | (u64::from(data[1]) << 32);
            self.post(ManagerEvent::SurfaceSerial { window, serial });
            return;
        }
        // A ping's answer comes back on the root, naming its window (EWMH, `_NET_WM_PING`).
        if window == self.root
            && message.type_ == atoms.WM_PROTOCOLS
            && data[0] == atoms._NET_WM_PING
        {
            let pinged = data[2];
            if self.told(pinged) {
                self.post(ManagerEvent::PingAnswered(pinged));
            }
            return;
        }
        if !self.told(window) {
            return;
        }
        if message.type_ == atoms._NET_WM_STATE {
            let action = match data[0] {
                STATE_REMOVE => StateAction::Remove,
                STATE_ADD => StateAction::Add,
                STATE_TOGGLE => StateAction::Toggle,
                _ => return,
            };
            let names = |atom: Atom| data[1] == atom || data[2] == atom;
            let change = StateChange {
                action,
                fullscreen: names(atoms._NET_WM_STATE_FULLSCREEN),
                maximized: names(atoms._NET_WM_STATE_MAXIMIZED_HORZ),
            };
            // Only adding `_NET_WM_STATE_HIDDEN` minimises (ADR-0168). Removing it asks for
            // nothing: a window comes back by activation or `FocusWindow`. A toggle is
            // ignored too, as EWMH advises a manager to: a window hidden by its workspace holds
            // `_NET_WM_STATE_HIDDEN` already, and its client's toggle would minimise it.
            if names(atoms._NET_WM_STATE_HIDDEN) && action == StateAction::Add {
                self.post(ManagerEvent::MinimiseRequest(window));
            }
            if change.fullscreen || change.maximized {
                self.post(ManagerEvent::StateRequest { window, change });
            }
        } else if message.type_ == atoms._NET_ACTIVE_WINDOW {
            self.post(ManagerEvent::ActivateRequest(window));
        } else if message.type_ == atoms._NET_WM_MOVERESIZE {
            tracing::debug!(
                window,
                "an X11 window asks to be moved: Yuna has no interactive move"
            );
        } else if message.type_ == atoms.WM_CHANGE_STATE && data[0] == ICONIC_STATE {
            self.post(ManagerEvent::MinimiseRequest(window));
        }
    }

    /// Destroys a sync alarm; an error, for a client gone, goes to the event queue.
    fn destroy_alarm(&mut self, alarm: Alarm) {
        self.alarms.remove(&alarm);
        if let Err(error) = self.connection.send(&DestroyAlarm { alarm }) {
            tracing::debug!(%error, "a sync alarm cannot be destroyed");
        }
    }
}
