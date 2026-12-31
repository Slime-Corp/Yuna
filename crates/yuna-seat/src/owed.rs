//! What each client was told of the pointer, the drag and where its fingers are, and what one that
//! stopped reading is owed: the difference between that and what is true, however much happened
//! between the two.

use yuna_types::ClientId;

use crate::{DragId, Event, On, Scroll, Seat, Stamp};

/// What a client was told. Kept while there is something in it, or while the client reads nothing.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Told {
    pub client: ClientId,
    /// Whether it stopped reading: it is told nothing of motions, scrolls, nor surfaces crossed.
    pub congested: bool,
    pub on: Option<On>,
    /// Whether it must be told that the pointer left that surface, even if it came back since: a
    /// button that it was told is pressed was released without it, or taken by a drag, and the
    /// leave is all that says so.
    pub must_leave: bool,
    pub drag: Option<(DragId, On)>,
    /// The scroll it is owed on the surface that it was told the pointer is on: one a source.
    pub scroll: Vec<Scroll>,
    /// The scroll it is owed on the surface that the pointer is on now, when that is another.
    pub scroll_since: Vec<Scroll>,
}

impl Told {
    fn nothing(client: ClientId) -> Told {
        Told {
            client,
            congested: false,
            on: None,
            must_leave: false,
            drag: None,
            scroll: Vec::new(),
            scroll_since: Vec::new(),
        }
    }
}

impl Seat {
    /// `client` stopped reading: from now on it is owed a state. Its buttons, its keys, what the
    /// keyboard enters, and the fingers put down and lifted are still sent. Not to be said of a client
    /// after [`Seat::client_gone`]: it would be remembered for ever.
    pub fn congested(&mut self, client: ClientId) {
        self.told_mut(client).congested = true;
    }

    /// `client` reads again: it is told what it is owed.
    pub fn drained(&mut self, client: ClientId, stamp: Stamp, out: &mut Vec<Event>) {
        if self.is_congested(client) {
            self.told_mut(client).congested = false;
            self.settle(client, false, stamp, out);
            self.tell_where_fingers_are(client, stamp, out);
            self.end_touch_frame(out);
        }
    }

    pub(crate) fn is_congested(&self, client: ClientId) -> bool {
        self.told
            .iter()
            .any(|told| told.client == client && told.congested)
    }

    /// Tells `client` what is true now of the pointer and the drag. `moved` says that a device moved
    /// the pointer, which is told even if the place is the same.
    pub(crate) fn settle(
        &mut self,
        client: ClientId,
        moved: bool,
        stamp: Stamp,
        out: &mut Vec<Event>,
    ) {
        let now = self.on.filter(|on| on.client == client);
        let told = self.told_mut(client);
        let scroll = std::mem::take(&mut told.scroll);
        let scroll_since = std::mem::take(&mut told.scroll_since);
        let before = std::mem::replace(&mut told.on, now);
        let must_leave = std::mem::take(&mut told.must_leave);
        let stays = !must_leave && before.map(|on| on.surface) == now.map(|on| on.surface);

        if let Some(before) = before
            && !stays
        {
            tell_scroll(client, scroll, stamp, out);
            out.push(Event::PointerLeave {
                client,
                surface: before.surface,
                serial: stamp.serial,
            });
            out.push(Event::PointerFrame { client });
            for held in &mut self.buttons {
                held.left |= held.told == Some(client);
            }
            self.settle_drag(client, moved, stamp, out);
            if let Some(now) = now {
                enter(now, stamp, out);
                tell_scroll(client, scroll_since, stamp, out);
            }
        } else {
            self.settle_drag(client, moved, stamp, out);
            match (before, now) {
                (None, Some(now)) => {
                    enter(now, stamp, out);
                    tell_scroll(client, scroll_since, stamp, out);
                }
                (Some(before), Some(now)) => {
                    if moved || before.at != now.at {
                        out.push(Event::PointerMotion {
                            client,
                            time: stamp.time,
                            at: now.at,
                        });
                        out.push(Event::PointerFrame { client });
                    }
                    tell_scroll(client, scroll, stamp, out);
                }
                (_, None) => {}
            }
        }
        self.forget_told_nothing();
    }

    /// Forgets the clients that were told of nothing that stands.
    pub(crate) fn forget_told_nothing(&mut self) {
        self.told
            .retain(|told| told.congested || told.on.is_some() || told.drag.is_some());
    }

    /// Tells `client` what is true now of the drag alone.
    pub(crate) fn settle_drag(
        &mut self,
        client: ClientId,
        moved: bool,
        stamp: Stamp,
        out: &mut Vec<Event>,
    ) {
        let now = self.over().filter(|(_, over)| over.client == client);
        let before = std::mem::replace(&mut self.told_mut(client).drag, now);
        let is_the_same = |(drag, over): (DragId, On)| {
            now.is_some_and(|(now, now_over)| now == drag && now_over.surface == over.surface)
        };
        if let Some((drag, over)) = before
            && !is_the_same((drag, over))
        {
            out.push(Event::DragLeave {
                drag,
                client,
                surface: over.surface,
            });
        }
        let Some((drag, over)) = now else {
            return;
        };
        match before.filter(|before| is_the_same(*before)) {
            None => out.push(Event::DragEnter {
                drag,
                client,
                surface: over.surface,
                serial: stamp.serial,
                at: over.at,
            }),
            Some((_, before)) if moved || before.at != over.at => out.push(Event::DragMotion {
                drag,
                client,
                time: stamp.time,
                at: over.at,
            }),
            Some(_) => {}
        }
    }

    /// A button pressed on `client` is no longer its own: it is to be told that the pointer left.
    pub(crate) fn owe_leave(&mut self, client: ClientId) {
        if let Some(told) = self.told.iter_mut().find(|told| told.client == client) {
            told.must_leave = told.on.is_some();
        }
    }

    /// Adds a scroll of the surface that the pointer is on, `on`, to what its client is owed.
    pub(crate) fn owe_scroll(&mut self, on: On, scroll: Scroll) {
        let told = self.told_mut(on.client);
        let stays = !told.must_leave && told.on.is_some_and(|it| it.surface == on.surface);
        let owed = if stays {
            &mut told.scroll
        } else {
            &mut told.scroll_since
        };
        match owed.iter_mut().find(|owed| owed.source == scroll.source) {
            Some(owed) => owed.add(scroll),
            None => owed.push(scroll),
        }
    }

    /// The pointer changed surface: what was scrolled on one that its client never heard of is
    /// nobody's.
    pub(crate) fn forget_scroll_of_the_surface_left(&mut self) {
        for told in &mut self.told {
            told.scroll_since.clear();
        }
    }

    pub(crate) fn told_mut(&mut self, client: ClientId) -> &mut Told {
        let index = self
            .told
            .iter()
            .position(|told| told.client == client)
            .unwrap_or_else(|| {
                self.told.push(Told::nothing(client));
                self.told.len() - 1
            });
        &mut self.told[index]
    }

    /// What `client` was last told of the pointer: what a `wl_pointer` that it makes now is told
    /// first.
    pub fn told_pointer(&self, client: ClientId) -> Option<On> {
        let told = self.told.iter().find(|told| told.client == client)?;
        told.on
    }
}

fn enter(on: On, stamp: Stamp, out: &mut Vec<Event>) {
    out.push(Event::PointerEnter {
        client: on.client,
        surface: on.surface,
        serial: stamp.serial,
        at: on.at,
    });
    out.push(Event::PointerFrame { client: on.client });
}

/// Each source in a frame of its own, as `wl_pointer.axis_source` asks, and an axis's end in
/// another than its distance. What came back to where it was is nothing to tell.
fn tell_scroll(client: ClientId, scrolls: Vec<Scroll>, stamp: Stamp, out: &mut Vec<Event>) {
    let parts = scrolls.into_iter().flat_map(Scroll::distance_then_end);
    for scroll in parts.filter(|scroll| !scroll.is_empty()) {
        out.push(Event::PointerScroll {
            client,
            time: stamp.time,
            scroll,
        });
        out.push(Event::PointerFrame { client });
    }
}
