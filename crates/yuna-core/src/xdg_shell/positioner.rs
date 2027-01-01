//! An `xdg_positioner` as its client fills it.

use yuna_wayland::xdg_shell::{PositionerError, PositionerRequest};
use yuna_wayland::{ObjectId, ProtocolError};

use super::Area;
use crate::popups::{Adjustments, Along, Positioner, Side, Span};

/// The bits of `xdg_positioner.constraint_adjustment`.
mod may {
    pub(super) const SLIDE_X: u32 = 1;
    pub(super) const SLIDE_Y: u32 = 2;
    pub(super) const FLIP_X: u32 = 4;
    pub(super) const FLIP_Y: u32 = 8;
    pub(super) const RESIZE_X: u32 = 16;
    pub(super) const RESIZE_Y: u32 = 32;
}

/// What a positioner holds so far. A popup copies it as it is made or placed again.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Asked {
    size: Option<(i32, i32)>,
    anchor_rect: Option<Area>,
    anchor: (Side, Side),
    gravity: (Side, Side),
    adjustments: u32,
    offset: (i32, i32),
    is_reactive: bool,
}

impl Asked {
    /// Takes `request` in; the error it is, if it is one, on `object`.
    pub(super) fn take(
        &mut self,
        object: &ObjectId,
        request: PositionerRequest,
    ) -> Result<(), ProtocolError> {
        let error = |why| Err(PositionerError::InvalidInput.on(object.clone(), why));
        match request {
            PositionerRequest::Destroy => {}
            PositionerRequest::SetSize { width, height } => {
                if width <= 0 || height <= 0 {
                    return error("the size is not above zero");
                }
                self.size = Some((width, height));
            }
            PositionerRequest::SetAnchorRect {
                x,
                y,
                width,
                height,
            } => {
                if width < 0 || height < 0 {
                    return error("the anchor rectangle has a negative size");
                }
                self.anchor_rect = Some(Area {
                    at: (x, y),
                    size: (width, height),
                });
            }
            PositionerRequest::SetAnchor { anchor } => match sides_of(anchor) {
                Some(anchor) => self.anchor = anchor,
                None => return error("the anchor is none of the protocol's"),
            },
            PositionerRequest::SetGravity { gravity } => match sides_of(gravity) {
                Some(gravity) => self.gravity = gravity,
                None => return error("the gravity is none of the protocol's"),
            },
            PositionerRequest::SetConstraintAdjustment { adjustment } => {
                self.adjustments = adjustment;
            }
            PositionerRequest::SetOffset { x, y } => self.offset = (x, y),
            PositionerRequest::SetReactive => self.is_reactive = true,
        }
        Ok(())
    }

    /// Its rules, once it has a size and an anchor rectangle, which may have no area.
    pub(super) fn complete(&self) -> Option<Positioner> {
        let ((width, height), rect) = (self.size?, self.anchor_rect?);
        let may = |adjustment: u32| self.adjustments & adjustment != 0;
        Some(Positioner {
            x: Along {
                size: width,
                anchor_rect: Span::new(rect.at.0, rect.size.0),
                anchor: self.anchor.0,
                gravity: self.gravity.0,
                offset: self.offset.0,
                adjustments: Adjustments {
                    flip: may(may::FLIP_X),
                    slide: may(may::SLIDE_X),
                    resize: may(may::RESIZE_X),
                },
            },
            y: Along {
                size: height,
                anchor_rect: Span::new(rect.at.1, rect.size.1),
                anchor: self.anchor.1,
                gravity: self.gravity.1,
                offset: self.offset.1,
                adjustments: Adjustments {
                    flip: may(may::FLIP_Y),
                    slide: may(may::SLIDE_Y),
                    resize: may(may::RESIZE_Y),
                },
            },
            is_reactive: self.is_reactive,
        })
    }
}

/// The sides, across then down, that `edge` names: `xdg_positioner` numbers its anchors and its gravities
/// alike.
fn sides_of(edge: u32) -> Option<(Side, Side)> {
    use Side::{End, Middle, Start};
    Some(match edge {
        0 => (Middle, Middle),
        1 => (Middle, Start),
        2 => (Middle, End),
        3 => (Start, Middle),
        4 => (End, Middle),
        5 => (Start, Start),
        6 => (Start, End),
        7 => (End, Start),
        8 => (End, End),
        _ => return None,
    })
}
