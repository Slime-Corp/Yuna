//! The fingers that an agent puts on its seat's touchscreen
//! ([the rules](../../../docs/rules/touch.md)), if it has one: its maker asks for it
//! (`Compositor::set_seat_has_touch`).
//!
//! What fingers do at once is one call, checked whole before any of it is done, and one `frame` for
//! each client that they are on. `yuna-seat` says who is told what (`touch.rs` there); a finger put
//! down focuses the window under it, as a button pressed does (`input.rs`).

use smithay::utils::{Logical, Point};
use wayland_server::protocol::wl_surface::WlSurface;
use yuna_input::Act;
use yuna_seat::{Device, FingerDown, MAX_FINGERS};
use yuna_types::{OutputId, WindowId};

use crate::Error;
use crate::frame_record::InputKind;
use crate::state::State;

/// A finger, and the place it is put at or moves to: `x` and `y`, logical units from the top-left
/// corner of `output`, or of the seat's first output.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FingerPlace {
    /// The finger, by a number that the caller chooses.
    pub finger: u32,
    /// The output that it is on; none for the seat's first.
    pub output: Option<OutputId>,
    /// Its place across.
    pub x: f64,
    /// Its place down.
    pub y: f64,
}

/// What fingers do at once.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TouchStep<'a> {
    /// They are put down, each at its place.
    Down(&'a [FingerPlace]),
    /// They move, each to its place.
    Move(&'a [FingerPlace]),
    /// They are lifted, where they are.
    Up(&'a [u32]),
    /// All those down are taken away, and what they did is to be forgotten, as when a real screen
    /// finds that they were a palm.
    Cancel,
}

/// A finger down, as [`Compositor::fingers`](crate::Compositor::fingers) describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct FingerDescription {
    /// Its number.
    pub finger: u32,
    /// The seat's output that it is on; none once that output is gone.
    pub output: Option<OutputId>,
    /// Its place across, in logical units from that output's left edge.
    pub x: f64,
    /// Its place down, from that output's top edge.
    pub y: f64,
    /// The window that it was put on, itself or a popup of it, which it stays with until it is lifted;
    /// none if it was put on none, or that window took it no more.
    pub window: Option<WindowId>,
    /// Its place in the surface that it was put on, which may be outside it.
    pub surface_position: Option<(f64, f64)>,
    /// Whether the program of that surface listens to a touchscreen (`wl_touch`): one that does not
    /// is told nothing.
    pub heard: bool,
}

impl State {
    /// Gives the seat a touchscreen, or takes it away. Refused once it has a client, which was told
    /// what it has.
    pub(crate) fn set_seat_has_touch(&mut self, touch: bool) -> Result<(), Error> {
        self.check_is_agents()?;
        if let Some(data) = self.seat_mut() {
            if !data.clients.is_empty() {
                return Err(Error::Refused(
                    "a seat has a touchscreen, or not, from before its first program".to_owned(),
                ));
            }
            data.protocol.set_touch(touch);
        }
        Ok(())
    }

    /// The seat's own fingers do `step`. Refused whole, with nothing done, for a seat without a
    /// touchscreen, a place off the seat's outputs, a finger named twice, one put down that is down,
    /// one moved or lifted that is not, and more than [`MAX_FINGERS`] down.
    pub(crate) fn touch(&mut self, step: TouchStep<'_>) -> Result<(), Error> {
        self.check_is_agents()?;
        if !self.seat().is_some_and(|data| data.protocol.has_touch()) {
            return Err(Error::Refused(
                "the seat has no touchscreen: make one that has, by `seat create` with `touch` true, \
                 or `yuna --headless --agent-seat --touch`"
                    .to_owned(),
            ));
        }
        let device = self.serving.input_device;
        let acts = self.acts_of(step, device)?;
        self.record_input(InputKind::Touch);
        let mut done = Ok(());
        for act in acts {
            let handled = self.run_seat(|input, space, stamps, out| {
                input.handle(device, act, stamps.next(), space, out)
            });
            if let Some(Err(refused)) = handled {
                debug_assert!(false, "{act:?} was checked: {refused}");
                done = Err(Error::Refused(refused.to_string()));
                break;
            }
            if let Act::FingerDown { finger, .. } = act {
                // Before the client is told, as for a button.
                self.focus_what_is_pressed(self.surface_touched(device, finger));
            }
            self.deliver();
        }
        self.with_seat(|input, space, stamps, out| {
            input.handle(device, Act::TouchFrame, stamps.next(), space, out)
        });
        done
    }

    /// What `device` does for `step`, once the whole of it is found possible.
    fn acts_of(&self, step: TouchStep<'_>, device: Device) -> Result<Vec<Act>, Error> {
        let down = self.fingers_down();
        let down: Vec<u32> = (down.iter().filter(|it| it.device == device))
            .map(|it| it.number)
            .collect();
        let mut named = Vec::new();
        let mut check = |finger: u32, is_put: bool| {
            let refused = if named.contains(&finger) {
                "is named twice"
            } else if is_put && down.contains(&finger) {
                "is down already"
            } else if !is_put && !down.contains(&finger) {
                "is not down"
            } else {
                named.push(finger);
                return Ok(());
            };
            Err(Error::Refused(format!("finger {finger} {refused}")))
        };
        let place = |it: &FingerPlace| -> Result<yuna_types::Point, Error> {
            let place = self.place_on_output(it.output, (it.x, it.y))?;
            Ok(yuna_types::Point {
                x: place.x,
                y: place.y,
            })
        };
        let mut acts = Vec::new();
        match step {
            TouchStep::Down(fingers) => {
                for it in fingers {
                    check(it.finger, true)?;
                    acts.push(Act::FingerDown {
                        finger: it.finger,
                        place: place(it)?,
                    });
                }
                if self.fingers_down().len() + fingers.len() > MAX_FINGERS {
                    return Err(Error::Refused(format!(
                        "a seat has {MAX_FINGERS} fingers down at most"
                    )));
                }
            }
            TouchStep::Move(fingers) => {
                for it in fingers {
                    check(it.finger, false)?;
                    acts.push(Act::FingerMove {
                        finger: it.finger,
                        place: place(it)?,
                    });
                }
            }
            TouchStep::Up(fingers) => {
                for &finger in fingers {
                    check(finger, false)?;
                    acts.push(Act::FingerUp { finger });
                }
            }
            TouchStep::Cancel if down.is_empty() => {}
            TouchStep::Cancel => acts.push(Act::TouchCancel),
        }
        if acts.is_empty() {
            return Err(Error::Refused("no finger to act on".to_owned()));
        }
        Ok(acts)
    }

    fn fingers_down(&self) -> Vec<FingerDown> {
        let rules = self.seat().and_then(|data| data.rules.as_ref());
        rules
            .map(|rules| rules.seat().fingers().collect())
            .unwrap_or_default()
    }

    /// The surface that `finger` of `device` is on.
    fn surface_touched(&self, device: Device, finger: u32) -> Option<WlSurface> {
        let fingers = self.fingers_down();
        let named = |it: &&FingerDown| (it.device, it.number) == (device, finger);
        let (on, _) = fingers.iter().find(named)?.on?;
        self.surface_named(on.surface)
    }

    /// The fingers down, by their numbers.
    pub(crate) fn describe_fingers(&self) -> Vec<FingerDescription> {
        let mut described: Vec<_> = (self.fingers_down().iter())
            .map(|finger| self.describe_finger(finger))
            .collect();
        described.sort_by_key(|it| it.finger);
        described
    }

    fn describe_finger(&self, finger: &FingerDown) -> FingerDescription {
        let place = Point::<f64, Logical>::from((finger.place.x, finger.place.y));
        let output = self.output_at(place);
        let on = finger.on.map(|(on, _)| on);
        let surface = on.and_then(|on| self.surface_named(on.surface));
        let protocol = self.seat().map(|data| &data.protocol);
        FingerDescription {
            finger: finger.number,
            output: output.map(|output| output.id),
            x: place.x - output.map_or(0.0, |output| output.rect.x),
            y: place.y - output.map_or(0.0, |output| output.rect.y),
            window: surface.and_then(|surface| self.window_showing(&surface)),
            surface_position: on.map(|on| (on.at.x, on.at.y)),
            heard: on.is_some_and(|on| protocol.is_some_and(|it| it.hears_touch(on.client))),
        }
    }
}
