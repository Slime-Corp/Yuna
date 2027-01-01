//! Where a popup goes: the rules of `xdg_positioner`, as pure arithmetic.
//!
//! A positioner names a point of an anchor rectangle, in its parent's window geometry, and the way
//! the popup goes from there. Where that leaves the area given, the output most often, the popup is
//! flipped to the other side of its anchor, slid, or resized, as its client allows and in that order.
//! No rule looks at the two axes together: each is solved alone ([`Along`]).
//!
//! A client may send any `i32`: every sum saturates.

/// An end of an axis: its left or top, its right or bottom, or neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Side {
    Start,
    #[default]
    Middle,
    End,
}

impl Side {
    fn opposite(self) -> Side {
        match self {
            Side::Start => Side::End,
            Side::Middle => Side::Middle,
            Side::End => Side::Start,
        }
    }
}

/// What may be done to a popup that does not fit, on one axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Adjustments {
    pub flip: bool,
    pub slide: bool,
    pub resize: bool,
}

/// A segment of an axis: where it starts, and its length.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Span {
    pub at: i32,
    pub length: i32,
}

impl Span {
    pub(crate) fn new(at: i32, length: i32) -> Span {
        Span { at, length }
    }

    fn end(self) -> i32 {
        self.at.saturating_add(self.length)
    }

    fn holds(self, other: Span) -> bool {
        other.at >= self.at && other.end() <= self.end()
    }
}

/// A positioner's rules on one axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Along {
    /// The popup's length.
    pub size: i32,
    /// The anchor rectangle, from the parent's window geometry.
    pub anchor_rect: Span,
    /// Where on it the popup is anchored.
    pub anchor: Side,
    /// Which way the popup goes from there.
    pub gravity: Side,
    pub offset: i32,
    pub adjustments: Adjustments,
}

impl Along {
    /// Where the popup goes by its anchor alone, whether it fits or not.
    pub(crate) fn unadjusted(&self) -> Span {
        let anchor = self.anchor_rect.at.saturating_add(match self.anchor {
            Side::Start => 0,
            Side::Middle => self.anchor_rect.length / 2,
            Side::End => self.anchor_rect.length,
        });
        let back = match self.gravity {
            Side::Start => self.size,
            Side::Middle => self.size / 2,
            Side::End => 0,
        };
        let at = self.offset.saturating_add(anchor).saturating_sub(back);
        Span::new(at, self.size)
    }

    /// Where the popup goes, kept within `area` as its client allows.
    fn within(&self, area: Span) -> Span {
        let mut placed = self.unadjusted();
        if area.holds(placed) {
            return placed;
        }
        if self.adjustments.flip {
            let flipped = Along {
                anchor: self.anchor.opposite(),
                gravity: self.gravity.opposite(),
                ..*self
            };
            let flipped = flipped.unadjusted();
            // A flip that does not fit either is undone, as the protocol asks.
            if area.holds(flipped) {
                return flipped;
            }
        }
        if self.adjustments.slide {
            // Until it fits; one longer than the area, until it is about to pass the other edge too.
            let (first, last) = (area.at, area.end().saturating_sub(placed.length));
            placed.at = placed.at.clamp(first.min(last), first.max(last));
        }
        if self.adjustments.resize {
            let start = placed.at.max(area.at);
            let end = placed.end().min(area.end());
            // One wholly out of the area has nothing left to show there: it stays as it is.
            if end > start {
                placed = Span::new(start, end.saturating_sub(start));
            }
        }
        placed
    }
}

/// A place, in whole logical units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Place {
    pub x: Span,
    pub y: Span,
}

/// A popup's positioner, as its client set it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Positioner {
    pub x: Along,
    pub y: Along,
    /// Whether it is placed again as what decides its place changes.
    pub is_reactive: bool,
}

/// The largest coordinate or size, in logical units, a positioner may hold. Placing a popup adds a
/// few of them; within this bound the sums stay far from `i32`'s limits.
const MOST: u32 = 1 << 20;

impl Positioner {
    /// Whether its values can be placed: a size set, and every value within [`MOST`].
    pub(crate) fn is_sane(&self) -> bool {
        [self.x, self.y].iter().all(|along| {
            let values = [
                along.size,
                along.anchor_rect.at,
                along.anchor_rect.length,
                along.offset,
            ];
            along.size > 0 && values.iter().all(|value| value.unsigned_abs() <= MOST)
        })
    }

    /// Where the popup goes in its parent's window geometry: within `area`, in the same
    /// coordinates, as its client allows, or by its anchor alone without one.
    pub(crate) fn place(&self, area: Option<Place>) -> Place {
        match area {
            Some(area) => Place {
                x: self.x.within(area.x),
                y: self.y.within(area.y),
            },
            None => Place {
                x: self.x.unadjusted(),
                y: self.y.unadjusted(),
            },
        }
    }
}

#[cfg(test)]
mod tests;
