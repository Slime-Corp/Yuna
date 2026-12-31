//! A test client of `ext-session-lock-v1`: a locker, with its seat's pointer and keyboard.

use wayland_client::protocol::{wl_callback, wl_output, wl_registry, wl_surface};
use wayland_client::{
    Connection, Dispatch, DispatchError, EventQueue, Proxy, QueueHandle, delegate_noop,
};
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1::ExtSessionLockManagerV1,
    ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
    ext_session_lock_v1::{self, ExtSessionLockV1},
};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    wp_fractional_scale_v1::{self, WpFractionalScaleV1},
};
use wayland_protocols::wp::presentation_time::client::{
    wp_presentation::WpPresentation,
    wp_presentation_feedback::{self, WpPresentationFeedback},
};
use yuna_core::Compositor;

use crate::client::ProtocolError;
use crate::input_client::{InputClient, InputEvent};

/// A lock asked, and what came of it.
pub struct AskedLock {
    pub lock: ExtSessionLockV1,
    /// How many times each event came.
    pub locked: u32,
    pub finished: u32,
}

impl AskedLock {
    /// Whether the client destroyed it not.
    pub fn is_live(&self) -> bool {
        self.lock.is_alive()
    }
}

/// A surface of a lock.
pub struct LockSurface {
    pub surface: wl_surface::WlSurface,
    pub role: ExtSessionLockSurfaceV1,
    /// The serial, the width and the height of each configure.
    pub configures: Vec<(u32, u32, u32)>,
    /// The last serial acknowledged.
    acknowledged: Option<u32>,
    /// How many of its frame callbacks came.
    pub called_back: usize,
    /// Its presentation feedback, in order: whether each commit was shown.
    pub shown: Vec<bool>,
    /// Each scale told to it, in 120ths.
    pub scales: Vec<u32>,
}

/// A connected locker.
pub struct Locker {
    /// Its windows' side, its pointer and its keyboard.
    pub input: InputClient,
    queue: EventQueue<LockerState>,
    pub state: LockerState,
}

#[derive(Default)]
pub struct LockerState {
    manager: Option<ExtSessionLockManagerV1>,
    presentation: Option<WpPresentation>,
    scales: Option<WpFractionalScaleManagerV1>,
    pub locks: Vec<AskedLock>,
    pub surfaces: Vec<LockSurface>,
}

impl Locker {
    /// A locker on the agent's seat.
    pub fn connect(compositor: &mut Compositor) -> Locker {
        Locker::connect_to(compositor, "agent-2")
    }

    /// A locker on the seat named `seat`.
    pub fn connect_to(compositor: &mut Compositor, seat: &str) -> Locker {
        let input = InputClient::connect(compositor, seat);
        let connection = input.client.connection();
        let queue = connection.new_event_queue();
        connection.display().get_registry(&queue.handle(), ());
        let mut locker = Locker {
            input,
            queue,
            state: LockerState::default(),
        };
        locker.roundtrip(compositor);
        locker.roundtrip(compositor);
        assert!(
            locker.state.manager.is_some(),
            "ext_session_lock_manager_v1 is not announced"
        );
        locker
    }

    pub fn roundtrip(&mut self, compositor: &mut Compositor) {
        self.try_roundtrip(compositor)
            .expect("the locker's connection holds");
    }

    pub fn try_roundtrip(&mut self, compositor: &mut Compositor) -> Result<(), DispatchError> {
        self.input.try_roundtrip(compositor)?;
        self.queue.dispatch_pending(&mut self.state)?;
        Ok(())
    }

    pub fn protocol_error(&mut self, compositor: &mut Compositor) -> (String, u32) {
        let ProtocolError { interface, code } = self.input.client.protocol_error(compositor);
        (interface, code)
    }

    /// Asks a lock: its index.
    pub fn lock(&mut self) -> usize {
        let index = self.state.locks.len();
        let manager = self.state.manager.as_ref().expect("the manager");
        let lock = manager.lock(&self.queue.handle(), index);
        self.state.locks.push(AskedLock {
            lock,
            locked: 0,
            finished: 0,
        });
        index
    }

    /// Whether lock `index` was told `locked`, once, and not `finished`.
    pub fn is_told(&self, index: usize) -> bool {
        let lock = &self.state.locks[index];
        assert!(lock.locked <= 1, "`locked` is told once");
        lock.locked == 1 && lock.finished == 0
    }

    /// Whether lock `index` was refused: told `finished`, once, and never `locked`.
    pub fn is_refused(&self, index: usize) -> bool {
        let lock = &self.state.locks[index];
        assert!(lock.finished <= 1, "`finished` is told once");
        lock.finished == 1 && lock.locked == 0
    }

    pub fn is_live(&self, index: usize) -> bool {
        self.state.locks[index].is_live()
    }

    pub fn unlock(&self, index: usize) {
        self.state.locks[index].lock.unlock_and_destroy();
    }

    /// Makes a surface of lock `lock` for the output named `output`: its index.
    pub fn add_surface(&mut self, lock: usize, output: &str) -> usize {
        let surface = self.input.client.bare_surface();
        let output = self.input.client.output(output);
        self.add_surface_of(lock, surface, &output)
    }

    /// [`Locker::add_surface`], of `surface`, for `output`.
    pub fn add_surface_of(
        &mut self,
        lock: usize,
        surface: wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) -> usize {
        let index = self.state.surfaces.len();
        let lock = &self.state.locks[lock].lock;
        let handle = self.queue.handle();
        let role = lock.get_lock_surface(&surface, output, &handle, index);
        let scales = self.state.scales.as_ref();
        scales
            .expect("wp_fractional_scale_manager_v1")
            .get_fractional_scale(&surface, &handle, index);
        self.state.surfaces.push(LockSurface {
            surface,
            role,
            configures: Vec::new(),
            acknowledged: None,
            called_back: 0,
            shown: Vec::new(),
            scales: Vec::new(),
        });
        index
    }

    pub fn surface(&self, index: usize) -> &LockSurface {
        &self.state.surfaces[index]
    }

    /// The size last told to surface `index`.
    pub fn told_size(&self, index: usize) -> Option<(u32, u32)> {
        let configures = &self.state.surfaces[index].configures;
        configures.last().map(|&(_, width, height)| (width, height))
    }

    /// Acknowledges the last configure of surface `index`: its size.
    pub fn ack(&mut self, index: usize) -> (i32, i32) {
        let surface = &mut self.state.surfaces[index];
        let &(serial, width, height) = surface.configures.last().expect("a configure");
        surface.role.ack_configure(serial);
        surface.acknowledged = Some(serial);
        (width as i32, height as i32)
    }

    pub fn attach(&mut self, index: usize, (width, height): (i32, i32), colour: u32) {
        let surface = self.state.surfaces[index].surface.clone();
        let pixels = vec![colour; (width * height) as usize];
        self.input
            .client
            .attach_pixels_to(&surface, width, height, &pixels);
    }

    /// Asks a frame callback and presentation feedback with the next commit of surface `index`.
    pub fn ask_frame(&mut self, index: usize) {
        let handle = self.queue.handle();
        let surface = &self.state.surfaces[index].surface;
        surface.frame(&handle, index);
        let presentation = self.state.presentation.as_ref().expect("wp_presentation");
        presentation.feedback(surface, &handle, index);
    }

    /// Fills surface `index` with `colour`, at the size last told.
    pub fn show(&mut self, index: usize, colour: u32) {
        let size = self.ack(index);
        self.attach(index, size, colour);
        self.ask_frame(index);
        self.state.surfaces[index].surface.commit();
    }

    /// [`Locker::show`], whether its last size is already acknowledged or not.
    pub fn show_again(&mut self, index: usize, colour: u32) {
        let surface = &mut self.state.surfaces[index];
        let &(serial, width, height) = surface.configures.last().expect("a configure");
        if surface.acknowledged != Some(serial) {
            self.ack(index);
        }
        self.attach(index, (width as i32, height as i32), colour);
        self.state.surfaces[index].surface.commit();
    }

    /// The events of its pointer and its keyboard since the last call.
    pub fn take_events(&mut self) -> Vec<InputEvent> {
        self.input.take_events()
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for LockerState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name, interface, ..
        } = event
        else {
            return;
        };
        if interface == ExtSessionLockManagerV1::interface().name {
            state.manager = Some(registry.bind(name, 1, qh, ()));
        } else if interface == WpPresentation::interface().name {
            state.presentation = Some(registry.bind(name, 1, qh, ()));
        } else if interface == WpFractionalScaleManagerV1::interface().name {
            state.scales = Some(registry.bind(name, 1, qh, ()));
        }
    }
}

impl Dispatch<ExtSessionLockV1, usize> for LockerState {
    fn event(
        state: &mut Self,
        _: &ExtSessionLockV1,
        event: ext_session_lock_v1::Event,
        &index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_session_lock_v1::Event::Locked => state.locks[index].locked += 1,
            ext_session_lock_v1::Event::Finished => state.locks[index].finished += 1,
            _ => {}
        }
    }
}

impl Dispatch<ExtSessionLockSurfaceV1, usize> for LockerState {
    fn event(
        state: &mut Self,
        _: &ExtSessionLockSurfaceV1,
        event: ext_session_lock_surface_v1::Event,
        &index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_session_lock_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            let configures = &mut state.surfaces[index].configures;
            configures.push((serial, width, height));
        }
    }
}

impl Dispatch<wl_callback::WlCallback, usize> for LockerState {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        &index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.surfaces[index].called_back += 1;
    }
}

impl Dispatch<WpPresentationFeedback, usize> for LockerState {
    fn event(
        state: &mut Self,
        _: &WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        &index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let shown = match event {
            wp_presentation_feedback::Event::Presented { .. } => true,
            wp_presentation_feedback::Event::Discarded => false,
            _ => return,
        };
        state.surfaces[index].shown.push(shown);
    }
}

impl Dispatch<WpFractionalScaleV1, usize> for LockerState {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        &index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            state.surfaces[index].scales.push(scale);
        }
    }
}

delegate_noop!(LockerState: ExtSessionLockManagerV1);
delegate_noop!(LockerState: WpFractionalScaleManagerV1);
delegate_noop!(LockerState: ignore WpPresentation);
