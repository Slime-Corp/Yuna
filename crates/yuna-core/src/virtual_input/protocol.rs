//! `wlr-virtual-pointer-unstable-v1` and `virtual-keyboard-unstable-v1`, a protocol module in Yuna's
//! own shape ([the rules](../../../../docs/rules/protocol-modules.md)): the clients' virtual devices,
//! and what each has done, checked, for the core to apply.
//!
//! What a virtual pointer does waits for its `frame`, as a mouse's events do for theirs.

use rustc_hash::FxHashMap;
use yuna_seat::{AxisScroll, Device, Modifiers, Origin, Scroll, ScrollSource};
use yuna_types::{ClientId, OutputId};
use yuna_wayland::virtual_input::{
    VirtualKeyboardRequest, VirtualPointerError, VirtualPointerRequest,
};
use yuna_wayland::{ObjectId, ProtocolError};

/// The most virtual devices, keyboards and pointers together, one client keeps acting: a test
/// driver holds one of each
/// ([ADR-0131](../../../docs/adr/0131-bounds-on-what-a-client-or-an-agent-may-ask.md)). One made past
/// it does nothing.
pub const MAX_VIRTUAL_DEVICES_PER_CLIENT: usize = 8;

/// The most that a virtual pointer does before its `frame`, its motions merged: what comes next is
/// taken as if a frame had come. A mouse does two or three things at once.
const MAX_ACTS_OF_A_FRAME: usize = 32;

/// XKB's text, the one format of keymap that clients give (`wl_keyboard.keymap_format`).
const XKB_V1: u32 = 1;

/// What a virtual device does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum VirtualAct {
    /// It moves the pointer by this much, in logical units.
    MoveBy { dx: f64, dy: f64 },
    /// It moves it to this fraction, from the top-left corner, of what it spans: this output, or all
    /// of the seat's.
    MoveTo {
        x: f64,
        y: f64,
        output: Option<OutputId>,
    },
    /// It presses or releases a button.
    Button { button: u32, pressed: bool },
    /// It scrolls.
    Scroll(Scroll),
    /// It presses or releases a key, as Linux numbers it.
    Key { key: u32, pressed: bool },
    /// It puts these modifiers in effect.
    Modifiers(Modifiers),
}

/// What a virtual device asks.
#[derive(Debug)]
pub(crate) enum DeviceAsks {
    /// Its keys are read with the keymap in this file, of this size.
    Keymap {
        file: std::os::fd::OwnedFd,
        size: u32,
    },
    /// Its keys are read with the seat's own keymap.
    SeatsKeymap,
    /// It does this.
    Act(VirtualAct),
}

/// The virtual devices that live.
#[derive(Debug, Default)]
pub(crate) struct VirtualDevices {
    /// The number of the last one made: each has its own.
    last: u64,
    pointers: FxHashMap<ObjectId, VirtualPointer>,
    keyboards: FxHashMap<ObjectId, Device>,
}

#[derive(Debug)]
struct VirtualPointer {
    device: Device,
    /// Whether it acts: its client had [`MAX_VIRTUAL_DEVICES_PER_CLIENT`] otherwise.
    acts: bool,
    output: Option<OutputId>,
    /// What it did since its last frame.
    waiting: Vec<VirtualAct>,
    scrolls: Scrolls,
}

/// What a virtual pointer scrolled since its last frame.
#[derive(Debug, Default)]
struct Scrolls {
    source: Option<ScrollSource>,
    /// Across, then down; none for an axis that it does not name.
    axes: [Option<AxisScroll>; 2],
}

impl VirtualDevices {
    fn new_device(&mut self, client: ClientId) -> Device {
        self.last += 1;
        Device {
            origin: Origin::Client(client),
            number: self.last,
        }
    }

    /// `client` makes a virtual pointer, which spans `output` or all of the seat's; `keyboards` is how
    /// many of its virtual keyboards act.
    pub(crate) fn pointer_made(
        &mut self,
        client: ClientId,
        object: ObjectId,
        output: Option<OutputId>,
        keyboards: usize,
    ) {
        let acts = self.pointers_of(client) + keyboards < MAX_VIRTUAL_DEVICES_PER_CLIENT;
        if !acts {
            tracing::debug!(
                client = client.0,
                "a virtual pointer past the bound is inert"
            );
        }
        let pointer = VirtualPointer {
            device: self.new_device(client),
            acts,
            output,
            waiting: Vec::new(),
            scrolls: Scrolls::default(),
        };
        self.pointers.insert(object, pointer);
    }

    /// `client` makes a virtual keyboard.
    pub(crate) fn keyboard_made(&mut self, client: ClientId, object: ObjectId) -> Device {
        let device = self.new_device(client);
        self.keyboards.insert(object, device);
        device
    }

    /// How many of `client`'s virtual pointers act.
    pub(crate) fn pointers_of(&self, client: ClientId) -> usize {
        let of_client = |pointer: &&VirtualPointer| {
            pointer.acts && pointer.device.origin == Origin::Client(client)
        };
        self.pointers.values().filter(of_client).count()
    }

    /// The object of the virtual keyboard `device`, while it lives.
    pub(crate) fn keyboard_of(&self, device: Device) -> Option<&ObjectId> {
        let mut keyboards = self.keyboards.iter();
        Some(keyboards.find(|(_, it)| **it == device)?.0)
    }

    /// Every device that lives.
    pub(crate) fn devices(&self) -> impl Iterator<Item = Device> + '_ {
        let pointers = self.pointers.values().map(|pointer| pointer.device);
        pointers.chain(self.keyboards.values().copied())
    }

    /// The virtual pointer of `object` is destroyed: what it did since its last frame goes with it.
    pub(crate) fn pointer_destroyed(&mut self, object: &ObjectId) -> Option<Device> {
        Some(self.pointers.remove(object)?.device)
    }

    pub(crate) fn keyboard_destroyed(&mut self, object: &ObjectId) -> Option<Device> {
        self.keyboards.remove(object)
    }

    /// Handles a request of the virtual pointer of `object`, and gives what it did, in order, once
    /// its frame ends.
    pub(crate) fn pointer_request(
        &mut self,
        object: &ObjectId,
        request: VirtualPointerRequest,
    ) -> Result<Option<(Device, Vec<VirtualAct>)>, ProtocolError> {
        let Some(pointer) = self.pointers.get_mut(object) else {
            return Ok(None);
        };
        match request {
            VirtualPointerRequest::Motion { dx, dy } => pointer.move_by(dx, dy),
            VirtualPointerRequest::MotionAbsolute {
                x,
                y,
                x_extent,
                y_extent,
            } => pointer.move_to((x, x_extent), (y, y_extent)),
            VirtualPointerRequest::Button { button, pressed } => {
                pointer.waiting.push(VirtualAct::Button { button, pressed });
            }
            VirtualPointerRequest::Axis { axis, value } => {
                pointer.scrolls.axis(object, axis)?.value += value;
            }
            VirtualPointerRequest::AxisDiscrete { axis, value, steps } => {
                let axis = pointer.scrolls.axis(object, axis)?;
                axis.value += value;
                axis.steps_120 = axis.steps_120.saturating_add(steps.saturating_mul(120));
            }
            VirtualPointerRequest::AxisStop { axis } => {
                pointer.scrolls.axis(object, axis)?.stop = true;
            }
            VirtualPointerRequest::AxisSource { source } => {
                pointer.scrolls.source = Some(source_of(object, source)?);
            }
            VirtualPointerRequest::Frame => return Ok(pointer.end_frame()),
        }
        if pointer.waiting.len() >= MAX_ACTS_OF_A_FRAME {
            return Ok(pointer.end_frame());
        }
        Ok(None)
    }

    /// Handles a request of the virtual keyboard of `object`, and gives what it asks.
    pub(crate) fn keyboard_request(
        &self,
        object: &ObjectId,
        request: VirtualKeyboardRequest,
    ) -> Option<(Device, DeviceAsks)> {
        let device = *self.keyboards.get(object)?;
        let asks = match request {
            VirtualKeyboardRequest::Keymap {
                format: XKB_V1,
                file,
                size,
            } => DeviceAsks::Keymap { file, size },
            VirtualKeyboardRequest::Keymap { format: 0, .. } => DeviceAsks::SeatsKeymap,
            VirtualKeyboardRequest::Keymap { format, .. } => {
                tracing::warn!(format, "a virtual keyboard's keymap is of no known format");
                return None;
            }
            VirtualKeyboardRequest::Key { key, pressed } => {
                DeviceAsks::Act(VirtualAct::Key { key, pressed })
            }
            VirtualKeyboardRequest::Modifiers {
                depressed,
                latched,
                locked,
                group,
            } => DeviceAsks::Act(VirtualAct::Modifiers(Modifiers {
                depressed,
                latched,
                locked,
                group,
            })),
        };
        Some((device, asks))
    }
}

impl VirtualPointer {
    /// Motions that follow one another are one, to where the last leads.
    fn move_by(&mut self, dx: f64, dy: f64) {
        match self.waiting.last_mut() {
            Some(VirtualAct::MoveBy { dx: x, dy: y }) => {
                *x += dx;
                *y += dy;
            }
            _ => self.waiting.push(VirtualAct::MoveBy { dx, dy }),
        }
    }

    /// Moves to a place out of an extent on each axis; an extent of nothing has none.
    fn move_to(&mut self, (x, width): (u32, u32), (y, height): (u32, u32)) {
        if width == 0 || height == 0 {
            return;
        }
        let part = |place: u32, extent: u32| f64::from(place.min(extent)) / f64::from(extent);
        let act = VirtualAct::MoveTo {
            x: part(x, width),
            y: part(y, height),
            output: self.output,
        };
        match self.waiting.last_mut() {
            Some(last @ (VirtualAct::MoveBy { .. } | VirtualAct::MoveTo { .. })) => *last = act,
            _ => self.waiting.push(act),
        }
    }

    fn end_frame(&mut self) -> Option<(Device, Vec<VirtualAct>)> {
        let mut acts = std::mem::take(&mut self.waiting);
        acts.extend(self.scrolls.take().map(VirtualAct::Scroll));
        (self.acts && !acts.is_empty()).then_some((self.device, acts))
    }
}

impl Scrolls {
    /// What is scrolled on the axis that the wire calls `axis`.
    fn axis(&mut self, object: &ObjectId, axis: u32) -> Result<&mut AxisScroll, ProtocolError> {
        // `wl_pointer.axis`: down is 0, across 1.
        let index = match axis {
            0 => 1,
            1 => 0,
            _ => {
                let message = "wl_pointer.axis has no such axis";
                return Err(VirtualPointerError::InvalidAxis.on(object.clone(), message));
            }
        };
        Ok(self.axes[index].get_or_insert_default())
    }

    /// The whole of it, if anything was scrolled.
    fn take(&mut self) -> Option<Scroll> {
        let scrolls = std::mem::take(self);
        if scrolls.axes == [None, None] {
            return None;
        }
        let source = scrolls.source.unwrap_or(ScrollSource::Wheel);
        let has_steps = matches!(source, ScrollSource::Wheel | ScrollSource::WheelTilt);
        let [horizontal, vertical] = scrolls.axes.map(|axis| {
            let Some(mut axis) = axis else {
                return AxisScroll::default();
            };
            if !has_steps {
                axis.steps_120 = 0;
            }
            // As wlroots has it, an axis that is named and does not move has stopped.
            axis.stop |= axis.value == 0.0 && axis.steps_120 == 0;
            axis
        });
        Some(Scroll {
            source: Some(source),
            horizontal,
            vertical,
        })
    }
}

/// The source that the wire calls `source`.
fn source_of(object: &ObjectId, source: u32) -> Result<ScrollSource, ProtocolError> {
    match source {
        0 => Ok(ScrollSource::Wheel),
        1 => Ok(ScrollSource::Finger),
        2 => Ok(ScrollSource::Continuous),
        3 => Ok(ScrollSource::WheelTilt),
        _ => {
            let message = "wl_pointer.axis_source has no such source";
            Err(VirtualPointerError::InvalidAxisSource.on(object.clone(), message))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIENT: ClientId = ClientId(1);

    fn object(id: u32) -> ObjectId {
        ObjectId::synthetic(CLIENT.0, id)
    }

    /// What a virtual pointer gives for `requests`.
    fn acts_of(requests: &[VirtualPointerRequest]) -> Vec<Vec<VirtualAct>> {
        let mut devices = VirtualDevices::default();
        devices.pointer_made(CLIENT, object(1), None, 0);
        let given = requests.iter().filter_map(|request| {
            let given = devices.pointer_request(&object(1), *request);
            given.expect("no error").map(|(_, acts)| acts)
        });
        given.collect()
    }

    const FRAME: VirtualPointerRequest = VirtualPointerRequest::Frame;

    fn moved(dx: f64) -> VirtualPointerRequest {
        VirtualPointerRequest::Motion { dx, dy: 0.0 }
    }

    fn pressed(button: u32) -> VirtualPointerRequest {
        VirtualPointerRequest::Button {
            button,
            pressed: true,
        }
    }

    #[test]
    fn what_a_pointer_does_waits_for_its_frame() {
        assert!(acts_of(&[moved(1.0), pressed(272)]).is_empty());
        assert_eq!(
            acts_of(&[
                moved(1.0),
                moved(2.0),
                pressed(272),
                moved(4.0),
                FRAME,
                FRAME
            ]),
            [[
                VirtualAct::MoveBy { dx: 3.0, dy: 0.0 },
                VirtualAct::Button {
                    button: 272,
                    pressed: true
                },
                VirtualAct::MoveBy { dx: 4.0, dy: 0.0 },
            ]]
        );
    }

    #[test]
    fn a_pointer_that_never_ends_its_frame_keeps_a_bounded_number_of_acts() {
        let presses: Vec<_> = (0..100).map(pressed).collect();
        let lengths: Vec<_> = acts_of(&presses).iter().map(Vec::len).collect();
        assert_eq!(lengths, [MAX_ACTS_OF_A_FRAME; 3]);
    }

    #[test]
    fn a_place_is_a_part_of_its_extent_and_one_of_nothing_is_dropped() {
        let to = |x, x_extent| VirtualPointerRequest::MotionAbsolute {
            x,
            y: 1,
            x_extent,
            y_extent: 4,
        };
        assert_eq!(
            acts_of(&[to(1, 2), FRAME, to(9, 2), FRAME, to(1, 0), FRAME]),
            [0.5, 1.0].map(|x| vec![VirtualAct::MoveTo {
                x,
                y: 0.25,
                output: None
            }])
        );
    }

    #[test]
    fn a_frames_scrolls_are_one_and_an_axis_that_does_not_move_stops() {
        let axis = |axis, value| VirtualPointerRequest::Axis { axis, value };
        let wheel = VirtualPointerRequest::AxisDiscrete {
            axis: 0,
            value: 15.0,
            steps: 1,
        };
        let scroll = |acts: &[Vec<VirtualAct>]| match acts {
            [acts] => match acts.as_slice() {
                [VirtualAct::Scroll(scroll)] => *scroll,
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        let both = scroll(&acts_of(&[wheel, axis(1, 3.0), FRAME]));
        assert_eq!(both.source, Some(ScrollSource::Wheel));
        assert_eq!((both.vertical.value, both.vertical.steps_120), (15.0, 120));
        assert_eq!((both.horizontal.value, both.horizontal.stop), (3.0, false));

        // A finger has no steps.
        let finger = VirtualPointerRequest::AxisSource { source: 1 };
        let stopped = scroll(&acts_of(&[finger, axis(0, 0.0), FRAME]));
        assert!(stopped.vertical.stop && !stopped.horizontal.stop);
        assert_eq!(
            scroll(&acts_of(&[finger, wheel, FRAME])).vertical.steps_120,
            0
        );
    }

    #[test]
    fn an_axis_and_a_source_that_do_not_exist_are_errors_at_once() {
        let mut devices = VirtualDevices::default();
        devices.pointer_made(CLIENT, object(1), None, 0);
        let mut ask = |request| devices.pointer_request(&object(1), request).unwrap_err();
        let axis = ask(VirtualPointerRequest::AxisStop { axis: 2 });
        assert_eq!(axis.code, VirtualPointerError::InvalidAxis as u32);
        let source = ask(VirtualPointerRequest::AxisSource { source: 4 });
        assert_eq!(source.code, VirtualPointerError::InvalidAxisSource as u32);
    }

    #[test]
    fn a_pointer_past_the_bound_does_nothing() {
        let mut devices = VirtualDevices::default();
        for id in 0..MAX_VIRTUAL_DEVICES_PER_CLIENT as u32 {
            devices.pointer_made(CLIENT, object(id), None, 1);
        }
        assert_eq!(
            devices.pointers_of(CLIENT),
            MAX_VIRTUAL_DEVICES_PER_CLIENT - 1
        );
        let last = object(MAX_VIRTUAL_DEVICES_PER_CLIENT as u32 - 1);
        devices
            .pointer_request(&last, pressed(272))
            .expect("no error");
        assert_eq!(devices.pointer_request(&last, FRAME), Ok(None));
    }
}
