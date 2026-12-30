//! The virtual keyboards and pointers of clients, `zwp_virtual_keyboard_v1` and
//! `zwlr_virtual_pointer_v1`: input that a client makes for its own seat, as test drivers do
//! ([ADR-0138](../../../../docs/adr/0138-agents-seats-one-seat-per-yuna-from-stage-2s-core.md)).
//!
//! Only an agent's Yuna has the two globals, and its sandboxed clients do not see them: the owner's
//! seat never takes their input. `protocol.rs` reads the requests; here, what they ask is done on the
//! seat, each device a [`Device`] of its own beside the agent's: what one holds goes with it alone.
//! Its buttons and scrolls go where the agent's go (`input.rs`), a press focusing the window under it.
//! What the seat refuses, such as a key past those that it may hold, is dropped, with a debug log.
//!
//! A pointer's absolute motion is a fraction of its seat's outputs together, or of the output that it
//! names. Its relative motion starts from where the pointer is, or from the corner of the seat's first
//! output before it ever moved, and stops at the edge of the seat's outputs.
//!
//! A keyboard's keys are read with the keymap that it gives, which a process apart reads
//! (`keymaps.rs`).

mod keymaps;
mod protocol;

use std::collections::VecDeque;

use rustc_hash::FxHashMap;
use yuna_input::{GivenKeymap, KeymapRefusal};
use yuna_ipc::Departure;
use yuna_seat::{Device, Origin};
use yuna_types::{ClientId, OutputId, SeatId};
use yuna_wayland::virtual_input::{
    VirtualKeyboardDispatch, VirtualKeyboardError, VirtualKeyboardManagerRequest,
    VirtualKeyboardRequest, VirtualPointerDispatch, VirtualPointerManagerRequest,
    VirtualPointerRequest,
};
use yuna_wayland::{ObjectHandle, ObjectId};

use crate::Error;
use crate::state::State;
use keymaps::{KeymapReadings, Step};
pub use protocol::MAX_VIRTUAL_DEVICES_PER_CLIENT;
use protocol::{DeviceAsks, VirtualAct, VirtualDevices};

/// What waited for a keymap is done this many steps at a time, the clients written to between: few
/// kilobytes, so that no client's buffer grows, which wayland-rs never shrinks.
const STEPS_BETWEEN_FLUSHES: usize = 64;

/// The clients' virtual devices.
#[derive(Debug, Default)]
pub(crate) struct VirtualInput {
    devices: VirtualDevices,
    /// The keyboards that were given a keymap, and whether each acts: one past
    /// [`MAX_VIRTUAL_DEVICES_PER_CLIENT`] does not.
    with_keymap: FxHashMap<Device, bool>,
    keymaps: KeymapReadings,
}

impl VirtualInput {
    /// How many keymaps are being read.
    pub(crate) fn keymaps_being_read(&self) -> usize {
        self.keymaps.count()
    }

    /// How many of `client`'s virtual keyboards act.
    fn keyboards_of(&self, client: ClientId) -> usize {
        let acts =
            |(device, acts): (&Device, &bool)| *acts && device.origin == Origin::Client(client);
        self.with_keymap.iter().filter(|it| acts(*it)).count()
    }

    /// `device` of `client` has a keymap: whether it acts.
    fn acts_with_keymap(&mut self, client: ClientId, device: Device) -> bool {
        if let Some(acts) = self.with_keymap.get(&device) {
            return *acts;
        }
        let others = self.keyboards_of(client) + self.devices.pointers_of(client);
        let acts = others < MAX_VIRTUAL_DEVICES_PER_CLIENT;
        if !acts {
            tracing::debug!(
                client = client.0,
                "a virtual keyboard past the bound is inert"
            );
        }
        self.with_keymap.insert(device, acts);
        acts
    }
}

impl State {
    /// Does `step` for `client`, or has it wait for the keymap that the client has read.
    fn do_or_wait(&mut self, client: ClientId, step: Step) {
        if !self.serving.virtual_input.keymaps.is_waiting(client) {
            self.do_what_waited(client, VecDeque::from([step]));
        } else if !self.serving.virtual_input.keymaps.wait(client, step) {
            tracing::warn!(
                client = client.0,
                "a client is ended: too much waits for its keymap to be read"
            );
            self.end_client(client, Departure::TooMuchWaiting);
        }
    }

    /// Does `steps` for `client`, in order, until one gives a keymap: the others wait for it.
    fn do_what_waited(&mut self, client: ClientId, mut steps: VecDeque<Step>) {
        let mut done = 0;
        while let Some(step) = steps.pop_front() {
            match step {
                Step::Asked(device, DeviceAsks::Keymap { file, size }) => {
                    let keymaps = &mut self.serving.virtual_input.keymaps;
                    match keymaps.start(client, device, (file, size), steps) {
                        Ok(()) => return,
                        Err((error, behind)) => {
                            tracing::error!(%error, "a client's keymap is refused: no process reads it");
                            steps = behind;
                        }
                    }
                }
                Step::Asked(device, DeviceAsks::SeatsKeymap) => self.give(client, device, None),
                Step::Asked(device, DeviceAsks::Act(act)) => self.virtual_act(device, act),
                Step::Gone(device) => {
                    self.serving.virtual_input.with_keymap.remove(&device);
                    self.device_gone(self.serving.served.id(), device);
                }
            }
            done += 1;
            if done % STEPS_BETWEEN_FLUSHES == 0 {
                self.flush_clients();
            }
        }
    }

    /// `client` gave `device` this keymap, or one that is refused: the device then keeps what it has.
    fn keymap_given(
        &mut self,
        client: ClientId,
        device: Device,
        keymap: Result<GivenKeymap, KeymapRefusal>,
    ) {
        match keymap {
            Ok(keymap) => self.give(client, device, Some(&keymap)),
            Err(why) => tracing::warn!(client = client.0, %why, "a client's keymap is refused"),
        }
    }

    /// The keys of `client`'s `device` are read with `keymap`, or the seat's own, from now on.
    fn give(&mut self, client: ClientId, device: Device, keymap: Option<&GivenKeymap>) {
        if self.serving.virtual_input.acts_with_keymap(client, device) {
            self.with_seat(self.serving.served.id(), |input, _, stamps, out| {
                input.give_keymap(device, keymap, || stamps.next(), out);
            });
        }
    }

    /// `device` does `act` on the seat.
    fn virtual_act(&mut self, device: Device, act: VirtualAct) {
        if matches!(act, VirtualAct::Key { .. } | VirtualAct::Modifiers(_)) {
            match self.serving.virtual_input.with_keymap.get(&device) {
                Some(true) => {}
                Some(false) => return,
                None => {
                    if let Some(object) = self.serving.virtual_input.devices.keyboard_of(device) {
                        let message = "keys and modifiers need a keymap first";
                        self.post(&VirtualKeyboardError::NoKeymap.on(object.clone(), message));
                    }
                    return;
                }
            }
        }
        let seat = self.serving.served.id();
        let seats_own = std::mem::replace(&mut self.serving.input_device, device);
        let done = match act {
            VirtualAct::MoveBy { dx, dy } => self.virtual_pointer_moves_by(seat, (dx, dy)),
            VirtualAct::MoveTo { x, y, output } => {
                self.virtual_pointer_moves_to(seat, (x, y), output)
            }
            VirtualAct::Button { button, pressed } => self.pointer_button(seat, button, pressed),
            VirtualAct::Scroll(scroll) => self.scroll(seat, scroll),
            VirtualAct::Key { key, pressed } => self.key_code(seat, key, pressed),
            VirtualAct::Modifiers(modifiers) => self.set_modifiers(seat, modifiers),
        };
        self.serving.input_device = seats_own;
        if let Err(error) = done {
            tracing::debug!(%error, "what a virtual device did is dropped");
        }
    }

    /// Moves the pointer by a distance, as far as the seat's outputs go.
    fn virtual_pointer_moves_by(&mut self, seat: SeatId, by: (f64, f64)) -> Result<(), Error> {
        let from = self.pointer_location(seat)?;
        let moved = (from.x + by.0, from.y + by.1);
        match self.closest_on_seat(seat, moved.into()) {
            Some(on_seat) => self.pointer_move_to(seat, on_seat),
            None => Ok(()),
        }
    }

    /// Moves the pointer to a fraction of `output`, or of the box that the seat's outputs fill.
    fn virtual_pointer_moves_to(
        &mut self,
        seat: SeatId,
        (x, y): (f64, f64),
        output: Option<OutputId>,
    ) -> Result<(), Error> {
        let of_seat = self.outputs.iter().filter(|shown| shown.seat == seat);
        let spanned = of_seat.filter(|shown| output.is_none_or(|output| output == shown.id));
        let Some(span) = spanned.map(|shown| shown.rect).reduce(|a, b| {
            let (left, top) = (a.x.min(b.x), a.y.min(b.y));
            yuna_types::Rect {
                x: left,
                y: top,
                w: a.right().max(b.right()) - left,
                h: a.bottom().max(b.bottom()) - top,
            }
        }) else {
            return Ok(());
        };
        // The extent itself would be on the next output, or on none: the last unit is inside.
        let x = (span.x + x * span.w).min(span.right() - 1.0);
        let y = (span.y + y * span.h).min(span.bottom() - 1.0);
        self.pointer_move_to(seat, (x, y).into())
    }

    /// `client` left: what it did before is still done, once the keymap that it gave for it is read;
    /// with nothing to do, what its devices hold is let go at once.
    pub(crate) fn client_leaves_virtual_input(&mut self, client: ClientId) {
        let ends = self.serving.virtual_input.keymaps.client_gone(client);
        self.do_what_waited(client, ends);
    }

    /// `seat` closes: its virtual devices let go of what they hold, and do nothing any more.
    pub(crate) fn virtual_devices_gone(&mut self, seat: SeatId) {
        let gone = std::mem::take(&mut self.serving.virtual_input.devices);
        self.serving.virtual_input.with_keymap.clear();
        // Those too whose end waited for a keymap.
        let waited = self.serving.virtual_input.keymaps.end_all();
        for device in gone.devices().chain(waited) {
            self.device_gone(seat, device);
        }
    }
}

impl VirtualKeyboardDispatch for State {
    fn virtual_keyboard_manager_request(
        &mut self,
        object: &ObjectHandle,
        request: VirtualKeyboardManagerRequest,
    ) {
        let VirtualKeyboardManagerRequest::Create { id } = request;
        if let Some((client, _)) = self.client_of(object) {
            let devices = &mut self.serving.virtual_input.devices;
            devices.keyboard_made(client, id.handle().id().clone());
        }
    }

    fn virtual_keyboard_request(&mut self, object: &ObjectHandle, request: VirtualKeyboardRequest) {
        let Some((client, _)) = self.client_of(object) else {
            return;
        };
        let asked = self
            .serving
            .virtual_input
            .devices
            .keyboard_request(object.id(), request);
        if let Some((device, asks)) = asked {
            self.do_or_wait(client, Step::Asked(device, asks));
        }
    }

    fn virtual_keyboard_destroyed(&mut self, object: &ObjectId) {
        let gone = self
            .serving
            .virtual_input
            .devices
            .keyboard_destroyed(object);
        self.virtual_device_gone(gone);
    }
}

impl VirtualPointerDispatch for State {
    fn virtual_pointer_manager_request(
        &mut self,
        object: &ObjectHandle,
        request: VirtualPointerManagerRequest,
    ) {
        let VirtualPointerManagerRequest::Create { id, output } = request;
        let Some((client, _)) = self.client_of(object) else {
            return;
        };
        let output = output.and_then(|output| self.output_of_object(&output));
        let keyboards = self.serving.virtual_input.keyboards_of(client);
        let devices = &mut self.serving.virtual_input.devices;
        devices.pointer_made(client, id.handle().id().clone(), output, keyboards);
    }

    fn virtual_pointer_request(&mut self, object: &ObjectHandle, request: VirtualPointerRequest) {
        let Some((client, _)) = self.client_of(object) else {
            return;
        };
        match self
            .serving
            .virtual_input
            .devices
            .pointer_request(object.id(), request)
        {
            Ok(Some((device, acts))) => {
                for act in acts {
                    self.do_or_wait(client, Step::Asked(device, DeviceAsks::Act(act)));
                }
            }
            Ok(None) => {}
            Err(error) => self.post(&error),
        }
    }

    fn virtual_pointer_destroyed(&mut self, object: &ObjectId) {
        let gone = self.serving.virtual_input.devices.pointer_destroyed(object);
        self.virtual_device_gone(gone);
    }
}

impl State {
    fn virtual_device_gone(&mut self, device: Option<Device>) {
        if let Some(device) = device
            && let Origin::Client(client) = device.origin
        {
            self.do_or_wait(client, Step::Gone(device));
        }
    }
}

yuna_wayland::delegate_virtual_input!(State);
