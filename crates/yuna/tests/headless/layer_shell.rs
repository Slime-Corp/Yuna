//! `wlr-layer-shell-unstable-v1` (M2.21): bars and backgrounds, exclusive zones, visual z-order
//! against normal and fullscreen windows, keyboard interactivity (`Exclusive`, `OnDemand`, `None`),
//! pointer hit-testing and input regions, output resize and removal, and protocol errors that end
//! only the offending client.

mod popups;

use std::os::fd::AsFd;
use std::time::Duration;

use proptest::prelude::*;
use wayland_client::backend::WaylandError;
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_region,
    wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_subcompositor, wl_subsurface, wl_surface,
};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::presentation_time::client::{wp_presentation, wp_presentation_feedback};
use wayland_protocols::xdg::shell::client::{
    xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel, xdg_wm_base,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{self, Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};
use yuna_core::{AGENT_SEAT, BUTTON_LEFT, Compositor, OutputMode};
use yuna_ipc::Command;
use yuna_types::{OutputId, PixelRect, WindowId};

use crate::client::{Client, Feedback, ProtocolError, sealed_memory_file};
use crate::lock_client::Locker;
use crate::seats::settle;
use crate::{
    BLUE, OUTPUT, RED, agents_compositor, assert_rests, manual_compositor, open_and_commit, owner,
    run_armed_deadlines,
};

const GREEN: u32 = 0xFF_00_FF_00;
const YELLOW: u32 = 0xFF_FF_FF_00;
const CYAN: u32 = 0xFF_00_FF_FF;
const MAGENTA: u32 = 0xFF_FF_00_FF;
const KEY_A: u32 = 30;

/// One `zwlr_layer_surface_v1` and what the client received on it.
struct LayerSurfaceRecord {
    surface: wl_surface::WlSurface,
    layer_surface: ZwlrLayerSurfaceV1,
    configures: Vec<(u32, u32, u32)>,
    closed: bool,
}

/// Client state for a layer-shell test client.
#[derive(Default)]
struct LayerClientState {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    seat: Option<wl_seat::WlSeat>,
    layer_shell: Option<ZwlrLayerShellV1>,
    xdg_wm_base: Option<xdg_wm_base::XdgWmBase>,
    outputs: Vec<wl_output::WlOutput>,
    surfaces: Vec<LayerSurfaceRecord>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard_surface: Option<wl_surface::WlSurface>,
    keys_pressed: Vec<u32>,
    pointer_surface: Option<wl_surface::WlSurface>,
    pointer_buttons: Vec<(u32, bool)>,
    popup_done_count: u32,
    /// The place and the size of each `xdg_popup.configure`.
    popup_configures: Vec<(i32, i32, i32, i32)>,
    /// The serial of the last button pressed or let go, and of the last `xdg_surface.configure`.
    button_serial: u32,
    window_serial: Option<u32>,
    /// How many frame callbacks came.
    called_back: usize,
    presentation: Option<wp_presentation::WpPresentation>,
    subcompositor: Option<wl_subcompositor::WlSubcompositor>,
    /// Each frame's feedback: whether it showed.
    shown: Vec<bool>,
    /// Each `wl_surface.preferred_buffer_scale`, with how many configures came before it.
    scales: Vec<(i32, usize)>,
    /// How many times a surface entered an output, and left one.
    entered: usize,
    left: usize,
}

delegate_noop!(LayerClientState: ignore wl_compositor::WlCompositor);
delegate_noop!(LayerClientState: ignore wl_shm::WlShm);
delegate_noop!(LayerClientState: ignore wl_shm_pool::WlShmPool);
delegate_noop!(LayerClientState: ignore wl_buffer::WlBuffer);
delegate_noop!(LayerClientState: ignore wl_region::WlRegion);
delegate_noop!(LayerClientState: ignore wl_output::WlOutput);
delegate_noop!(LayerClientState: ignore wl_seat::WlSeat);
delegate_noop!(LayerClientState: ignore ZwlrLayerShellV1);
delegate_noop!(LayerClientState: ignore xdg_wm_base::XdgWmBase);
delegate_noop!(LayerClientState: ignore xdg_positioner::XdgPositioner);
delegate_noop!(LayerClientState: ignore xdg_toplevel::XdgToplevel);

delegate_noop!(LayerClientState: ignore wp_presentation::WpPresentation);
delegate_noop!(LayerClientState: ignore wl_subcompositor::WlSubcompositor);
delegate_noop!(LayerClientState: ignore wl_subsurface::WlSubsurface);

impl Dispatch<wp_presentation_feedback::WpPresentationFeedback, ()> for LayerClientState {
    fn event(
        state: &mut Self,
        _: &wp_presentation_feedback::WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wp_presentation_feedback::Event::Presented { .. } => state.shown.push(true),
            wp_presentation_feedback::Event::Discarded => state.shown.push(false),
            _ => {}
        }
    }
}

/// What tells a frame's callback from a roundtrip's.
struct OfAFrame;

delegate_noop!(LayerClientState: ignore wl_callback::WlCallback);

impl Dispatch<wl_callback::WlCallback, OfAFrame> for LayerClientState {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        _: &OfAFrame,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.called_back += 1;
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for LayerClientState {
    fn event(
        state: &mut Self,
        _: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            state.window_serial = Some(serial);
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for LayerClientState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        match interface.as_str() {
            "wl_compositor" => {
                state.compositor = Some(registry.bind(name, version.min(6), qh, ()));
            }
            "wl_shm" => {
                state.shm = Some(registry.bind(name, 1, qh, ()));
            }
            "wl_seat" => {
                state.seat = Some(registry.bind(name, version.min(9), qh, ()));
            }
            "wl_output" => {
                state
                    .outputs
                    .push(registry.bind(name, version.min(4), qh, ()));
            }
            "zwlr_layer_shell_v1" => {
                state.layer_shell = Some(registry.bind(name, version.min(5), qh, ()));
            }
            "wp_presentation" => {
                state.presentation = Some(registry.bind(name, 1, qh, ()));
            }
            "wl_subcompositor" => {
                state.subcompositor = Some(registry.bind(name, 1, qh, ()));
            }
            "xdg_wm_base" => {
                state.xdg_wm_base = Some(registry.bind(name, version.min(6), qh, ()));
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_surface::WlSurface, ()> for LayerClientState {
    fn event(
        state: &mut Self,
        _: &wl_surface::WlSurface,
        event: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_surface::Event::Enter { .. } => state.entered += 1,
            wl_surface::Event::Leave { .. } => state.left += 1,
            wl_surface::Event::PreferredBufferScale { factor } => {
                let configures = state.surfaces.iter().map(|s| s.configures.len()).sum();
                state.scales.push((factor, configures));
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, usize> for LayerClientState {
    fn event(
        state: &mut Self,
        _: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        &index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(record) = state.surfaces.get_mut(index) else {
            return;
        };
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => record.configures.push((serial, width, height)),
            zwlr_layer_surface_v1::Event::Closed => record.closed = true,
            _ => {}
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for LayerClientState {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Enter { surface, .. } => state.keyboard_surface = Some(surface),
            wl_keyboard::Event::Leave { surface, .. }
                if state.keyboard_surface.as_ref() == Some(&surface) =>
            {
                state.keyboard_surface = None;
            }
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(wl_keyboard::KeyState::Pressed),
                ..
            } => state.keys_pressed.push(key),
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for LayerClientState {
    fn event(
        state: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter { surface, .. } => state.pointer_surface = Some(surface),
            wl_pointer::Event::Leave { surface, .. }
                if state.pointer_surface.as_ref() == Some(&surface) =>
            {
                state.pointer_surface = None;
            }
            wl_pointer::Event::Button {
                serial,
                button,
                state: WEnum::Value(btn_state),
                ..
            } => {
                state.button_serial = serial;
                state
                    .pointer_buttons
                    .push((button, btn_state == wl_pointer::ButtonState::Pressed));
            }
            _ => {}
        }
    }
}

impl Dispatch<xdg_popup::XdgPopup, ()> for LayerClientState {
    fn event(
        state: &mut Self,
        _: &xdg_popup::XdgPopup,
        event: xdg_popup::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_popup::Event::Configure {
                x,
                y,
                width,
                height,
            } => state.popup_configures.push((x, y, width, height)),
            xdg_popup::Event::PopupDone => state.popup_done_count += 1,
            _ => {}
        }
    }
}

/// A Wayland client with `zwlr_layer_shell_v1` bound.
struct LayerClient {
    connection: Connection,
    queue: EventQueue<LayerClientState>,
    state: LayerClientState,
    /// The menu that the random steps opened last.
    menu: Option<popups::Menu>,
    _socket: std::os::unix::net::UnixStream,
}

impl LayerClient {
    fn connect(compositor: &mut Compositor) -> Self {
        let client = compositor.connect_client().expect("client connects");
        let keep = client.try_clone().expect("socket clone");
        let connection = Connection::from_socket(client).expect("wayland connection");
        let queue = connection.new_event_queue();
        let qh = queue.handle();
        let _registry = connection.display().get_registry(&qh, ());
        let mut this = Self {
            connection,
            queue,
            state: LayerClientState::default(),
            menu: None,
            _socket: keep,
        };
        this.roundtrip(compositor);
        assert!(
            this.state.layer_shell.is_some(),
            "zwlr_layer_shell_v1 should be announced to an unsandboxed client"
        );
        this
    }

    fn bind_seat_devices(&mut self, compositor: &mut Compositor) {
        let qh = self.queue.handle();
        let seat = self.state.seat.as_ref().expect("wl_seat");
        self.state.keyboard = Some(seat.get_keyboard(&qh, ()));
        self.state.pointer = Some(seat.get_pointer(&qh, ()));
        self.roundtrip(compositor);
    }

    fn roundtrip(&mut self, compositor: &mut Compositor) {
        self.connection.flush().expect("flush");
        let qh = self.queue.handle();
        let _sync = self.connection.display().sync(&qh, ());
        self.connection.flush().expect("flush sync");
        for _ in 0..8 {
            compositor
                .dispatch(Some(Duration::ZERO))
                .expect("compositor dispatch");
            if let Some(guard) = self.connection.prepare_read() {
                let _ = guard.read();
            }
            self.queue
                .dispatch_pending(&mut self.state)
                .expect("client dispatch");
        }
    }

    fn try_roundtrip(&mut self, compositor: &mut Compositor) -> Result<(), ProtocolError> {
        let _ = self.connection.flush();
        let qh = self.queue.handle();
        let _sync = self.connection.display().sync(&qh, ());
        let _ = self.connection.flush();
        for _ in 0..16 {
            compositor
                .dispatch(Some(Duration::ZERO))
                .expect("compositor dispatch");
            if let Some(guard) = self.connection.prepare_read()
                && let Err(WaylandError::Protocol(error)) = guard.read()
            {
                return Err(ProtocolError {
                    interface: error.object_interface,
                    code: error.code,
                });
            }
            if let Err(wayland_client::DispatchError::Backend(WaylandError::Protocol(error))) =
                self.queue.dispatch_pending(&mut self.state)
            {
                return Err(ProtocolError {
                    interface: error.object_interface,
                    code: error.code,
                });
            }
            if let Some(error) = self.connection.protocol_error() {
                return Err(ProtocolError {
                    interface: error.object_interface,
                    code: error.code,
                });
            }
        }
        Ok(())
    }

    fn create_layer_surface(
        &mut self,
        layer: Layer,
        output_index: Option<usize>,
        namespace: &str,
    ) -> usize {
        let qh = self.queue.handle();
        let surface = self
            .state
            .compositor
            .as_ref()
            .expect("wl_compositor")
            .create_surface(&qh, ());
        let output = output_index.map(|i| &self.state.outputs[i]);
        let index = self.state.surfaces.len();
        let layer_surface = self
            .state
            .layer_shell
            .as_ref()
            .expect("layer shell")
            .get_layer_surface(&surface, output, layer, namespace.to_owned(), &qh, index);
        self.state.surfaces.push(LayerSurfaceRecord {
            surface,
            layer_surface,
            configures: Vec::new(),
            closed: false,
        });
        index
    }

    fn attach(&self, index: usize, width: i32, height: i32, colour: u32) {
        self.attach_undamaged(index, width, height, colour);
        self.state.surfaces[index]
            .surface
            .damage_buffer(0, 0, width, height);
    }

    fn attach_undamaged(&self, index: usize, width: i32, height: i32, colour: u32) {
        let buffer = self.buffer(width, height, colour);
        self.state.surfaces[index]
            .surface
            .attach(Some(&buffer), 0, 0);
    }

    fn buffer(&self, width: i32, height: i32, colour: u32) -> wl_buffer::WlBuffer {
        let qh = self.queue.handle();
        let stride = width * 4;
        let byte_len = (stride * height) as usize;
        let pixels = vec![colour; (width * height) as usize];
        let file = sealed_memory_file(&pixels);
        let pool = self.state.shm.as_ref().expect("wl_shm").create_pool(
            file.as_fd(),
            byte_len as i32,
            &qh,
            (),
        );
        let buffer =
            pool.create_buffer(0, width, height, stride, wl_shm::Format::Argb8888, &qh, ());
        pool.destroy();
        buffer
    }

    fn ack_last(&self, index: usize) -> (u32, u32) {
        let record = &self.state.surfaces[index];
        let &(serial, w, h) = record.configures.last().expect("a configure");
        record.layer_surface.ack_configure(serial);
        (w, h)
    }

    fn set_empty_input_region(&self, index: usize) {
        let qh = self.queue.handle();
        let region = self
            .state
            .compositor
            .as_ref()
            .expect("wl_compositor")
            .create_region(&qh, ());
        self.state.surfaces[index]
            .surface
            .set_input_region(Some(&region));
        region.destroy();
    }
}

/// Reads a single physical pixel `(x, y)` from `output` as `0xAA_RR_GG_BB`.
fn pixel_at(compositor: &mut Compositor, output: OutputId, x: u32, y: u32) -> u32 {
    let bytes = compositor
        .read_pixels(output, PixelRect::pixel(x, y))
        .expect("read_pixels");
    assert_eq!(bytes.len(), 4);
    // `read_pixels` returns RGBA8.
    u32::from_be_bytes([bytes[3], bytes[0], bytes[1], bytes[2]])
}

/// Story 1: a top bar reserves its exclusive zone, shifting and shrinking a tiled window below it;
/// a fullscreen window still covers the whole output and hides the top bar; unmapping/destroying
/// the bar restores the full working area; and at rest nothing runs.
#[test]
fn top_bar_reserves_working_area_and_fullscreen_covers_it() {
    let mut compositor = manual_compositor();
    let mut bar_client = LayerClient::connect(&mut compositor);
    let mut app_client = Client::connect(&mut compositor);

    // Default output is 3840x2160 at scale 1.5 -> 2560x1440 logical.
    // Open a top bar 60 logical units tall with exclusive_zone = 60.
    let bar = bar_client.create_layer_surface(Layer::Top, None, "bar");
    let ls = &bar_client.state.surfaces[bar].layer_surface;
    ls.set_anchor(Anchor::Top | Anchor::Left | Anchor::Right);
    ls.set_size(0, 60);
    ls.set_exclusive_zone(60);
    bar_client.state.surfaces[bar].surface.commit();
    bar_client.roundtrip(&mut compositor);

    assert_eq!(bar_client.state.surfaces[bar].configures.len(), 1);
    let (_, w, h) = bar_client.state.surfaces[bar].configures[0];
    assert_eq!((w, h), (2560, 60));

    bar_client.ack_last(bar);
    bar_client.attach(bar, 2560, 60, GREEN);
    bar_client.state.surfaces[bar].surface.commit();
    bar_client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);

    // Working area is now y=60..1440 (height 1380).
    let working = compositor
        .layout()
        .working_area(OUTPUT)
        .expect("working area");
    assert_eq!(
        (working.x, working.y, working.w, working.h),
        (0.0, 60.0, 2560.0, 1380.0)
    );

    // A tiled window opens inside the reduced working area: height 1380 - 2*16 = 1348.
    let win = app_client.open_window(&mut compositor);
    let (first_w, first_h) = {
        let first = &app_client.window(win).configures[0];
        (first.width, first.height)
    };
    assert_eq!((first_w, first_h), (2528, 1348));
    app_client.ack(win);
    app_client.attach(win, first_w, first_h, RED);
    app_client.commit(win);
    app_client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);

    // Physical pixel at y=30 (logical y=20) shows the GREEN top bar; inside the window shows RED.
    assert_eq!(pixel_at(&mut compositor, OUTPUT, 100, 30), GREEN);
    assert_eq!(pixel_at(&mut compositor, OUTPUT, 100, 200), RED);

    // Making the window fullscreen covers the whole output (including y=30, above Layer::Top).
    compositor
        .command(
            owner(),
            Command::SetFullscreen {
                window: Some(WindowId(1)),
                on: true,
            },
        )
        .expect("fullscreen");
    run_armed_deadlines(&mut compositor);
    app_client.roundtrip(&mut compositor);
    let fs = app_client
        .window(win)
        .configures
        .last()
        .expect("fs configure");
    assert_eq!((fs.width, fs.height), (2560, 1440));
    app_client.ack(win);
    app_client.attach(win, 2560, 1440, BLUE);
    app_client.commit(win);
    app_client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    assert_eq!(pixel_at(&mut compositor, OUTPUT, 100, 30), BLUE);

    // Leaving fullscreen shows the top bar again.
    compositor
        .command(
            owner(),
            Command::SetFullscreen {
                window: Some(WindowId(1)),
                on: false,
            },
        )
        .expect("unfullscreen");
    run_armed_deadlines(&mut compositor);
    app_client.roundtrip(&mut compositor);
    let (back_w, back_h) = {
        let back = app_client
            .window(win)
            .configures
            .last()
            .expect("back configure");
        (back.width, back.height)
    };
    assert_eq!((back_w, back_h), (2528, 1348));
    app_client.ack(win);
    app_client.attach(win, back_w, back_h, RED);
    app_client.commit(win);
    app_client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    assert_eq!(pixel_at(&mut compositor, OUTPUT, 100, 30), GREEN);

    // Destroying the bar restores the full working area (height 1440, tile 1408).
    bar_client.state.surfaces[bar].layer_surface.destroy();
    bar_client.state.surfaces[bar].surface.destroy();
    bar_client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    app_client.roundtrip(&mut compositor);

    let working_after = compositor
        .layout()
        .working_area(OUTPUT)
        .expect("working area");
    assert_eq!(
        (
            working_after.x,
            working_after.y,
            working_after.w,
            working_after.h
        ),
        (0.0, 0.0, 2560.0, 1440.0)
    );
    let restored = app_client
        .window(win)
        .configures
        .last()
        .expect("restored configure");
    assert_eq!((restored.width, restored.height), (2528, 1408));
    app_client.ack(win);
    app_client.attach(win, 2528, 1408, RED);
    app_client.commit(win);
    app_client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    assert_rests(&mut compositor);
}

/// Story 2: visual z-order matches the layer-shell contract:
/// Background < Bottom < normal windows < Top < fullscreen windows < Overlay,
/// and a Background with `exclusive_zone = -1` spans the full output ignoring a bar's inset.
#[test]
fn visual_z_order_across_all_four_layers_and_fullscreen() {
    let mut compositor = manual_compositor();
    let mut lc = LayerClient::connect(&mut compositor);
    let mut app = Client::connect(&mut compositor);

    // 1. Background covering the whole output (exclusive_zone = -1 -> ignores bar).
    let bg = lc.create_layer_surface(Layer::Background, None, "wallpaper");
    let ls = &lc.state.surfaces[bg].layer_surface;
    ls.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
    ls.set_exclusive_zone(-1);
    lc.state.surfaces[bg].surface.commit();

    // 2. Bottom surface at top-left (300x300) anchored Top|Left.
    let bottom = lc.create_layer_surface(Layer::Bottom, None, "bottom-widget");
    let ls = &lc.state.surfaces[bottom].layer_surface;
    ls.set_anchor(Anchor::Top | Anchor::Left);
    ls.set_size(300, 300);
    lc.state.surfaces[bottom].surface.commit();

    // 3. Top surface at top-left (200x200) anchored Top|Left (exclusive_zone = 0).
    let top = lc.create_layer_surface(Layer::Top, None, "top-panel");
    let ls = &lc.state.surfaces[top].layer_surface;
    ls.set_anchor(Anchor::Top | Anchor::Left);
    ls.set_size(200, 200);
    lc.state.surfaces[top].surface.commit();

    // 4. Overlay surface at top-left (100x100) anchored Top|Left.
    let overlay = lc.create_layer_surface(Layer::Overlay, None, "overlay-osd");
    let ls = &lc.state.surfaces[overlay].layer_surface;
    ls.set_anchor(Anchor::Top | Anchor::Left);
    ls.set_size(100, 100);
    lc.state.surfaces[overlay].surface.commit();

    lc.roundtrip(&mut compositor);

    assert_eq!(lc.ack_last(bg), (2560, 1440));
    lc.attach(bg, 2560, 1440, CYAN);
    lc.state.surfaces[bg].surface.commit();

    assert_eq!(lc.ack_last(bottom), (300, 300));
    lc.attach(bottom, 300, 300, YELLOW);
    lc.state.surfaces[bottom].surface.commit();

    assert_eq!(lc.ack_last(top), (200, 200));
    lc.attach(top, 200, 200, GREEN);
    lc.state.surfaces[top].surface.commit();

    assert_eq!(lc.ack_last(overlay), (100, 100));
    lc.attach(overlay, 100, 100, MAGENTA);
    lc.state.surfaces[overlay].surface.commit();

    lc.roundtrip(&mut compositor);

    // Open a normal window (starts at logical (16, 16) with size 2528x1408).
    let win = open_and_commit(&mut compositor, &mut app, RED);
    run_armed_deadlines(&mut compositor);

    // Scale is 1.5, so logical (x, y) -> physical (x*1.5, y*1.5):
    // - logical (50, 50) -> phys (75, 75): Overlay (MAGENTA) on top of Top, Window, Bottom, Background
    assert_eq!(pixel_at(&mut compositor, OUTPUT, 75, 75), MAGENTA);
    // - logical (150, 150) -> phys (225, 225): Top (GREEN) on top of Window, Bottom, Background
    assert_eq!(pixel_at(&mut compositor, OUTPUT, 225, 225), GREEN);
    // - logical (250, 250) -> phys (375, 375): Window (RED) on top of Bottom, Background
    assert_eq!(pixel_at(&mut compositor, OUTPUT, 375, 375), RED);
    // - logical (250, 8) -> phys (375, 12) (in the outer gap of the tiled window!): Bottom (YELLOW) on top of Background
    assert_eq!(pixel_at(&mut compositor, OUTPUT, 375, 12), YELLOW);
    // - logical (2000, 1000) -> phys (3000, 1500): Background (CYAN) where nothing else is
    assert_eq!(pixel_at(&mut compositor, OUTPUT, 3000, 1500), CYAN);

    // Fullscreen window sits ABOVE Top (GREEN) and BELOW Overlay (MAGENTA)!
    compositor
        .command(
            owner(),
            Command::SetFullscreen {
                window: Some(WindowId(1)),
                on: true,
            },
        )
        .expect("fullscreen");
    app.roundtrip(&mut compositor);
    app.ack(win);
    app.attach(win, 2560, 1440, BLUE);
    app.commit(win);
    app.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);

    assert_eq!(pixel_at(&mut compositor, OUTPUT, 75, 75), MAGENTA);
    assert_eq!(pixel_at(&mut compositor, OUTPUT, 225, 225), BLUE);
    assert_eq!(pixel_at(&mut compositor, OUTPUT, 3000, 1500), BLUE);
}

/// Story 3: keyboard interactivity (`Exclusive`, `OnDemand`, `None`) and pointer hit-testing
/// (including empty input region passthrough).
#[test]
fn keyboard_interactivity_and_pointer_hit_testing() {
    let mut compositor = agents_compositor();
    let output = compositor
        .add_output(OutputMode::new(1920, 1080, 60.0, 1.0).expect("mode"))
        .expect("output");
    settle(&mut compositor);

    // Connect a normal app client and open a window.
    let mut app = Client::connect(&mut compositor);
    app.bind_keyboard(&mut compositor);
    let win = app.open_window(&mut compositor);
    let cfg = app.window(win).configures[0].clone();
    app.ack(win);
    app.attach(win, cfg.width, cfg.height, RED);
    app.commit(win);
    app.roundtrip(&mut compositor);
    settle(&mut compositor);
    app.roundtrip(&mut compositor);
    assert_eq!(
        app.keyboard_focus().surface.as_ref(),
        Some(&app.window(win).surface)
    );

    // Connect a layer-shell client with keyboard & pointer bound.
    let mut lc = LayerClient::connect(&mut compositor);
    lc.bind_seat_devices(&mut compositor);

    // 1. Exclusive keyboard interactivity on Top takes focus immediately on map and gets keys.
    let launcher = lc.create_layer_surface(Layer::Top, None, "launcher");
    let ls = &lc.state.surfaces[launcher].layer_surface;
    ls.set_anchor(Anchor::Top | Anchor::Left);
    ls.set_size(400, 100);
    ls.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
    lc.state.surfaces[launcher].surface.commit();
    lc.roundtrip(&mut compositor);
    lc.ack_last(launcher);
    lc.attach(launcher, 400, 100, GREEN);
    lc.state.surfaces[launcher].surface.commit();
    lc.roundtrip(&mut compositor);
    settle(&mut compositor);
    lc.roundtrip(&mut compositor);
    app.roundtrip(&mut compositor);

    assert_eq!(
        lc.state.keyboard_surface.as_ref(),
        Some(&lc.state.surfaces[launcher].surface)
    );
    assert_eq!(app.keyboard_focus().surface, None);

    // Pressing a key delivers it to the exclusive layer surface.
    compositor.key("a", true).expect("press");
    compositor.key("a", false).expect("release");
    lc.roundtrip(&mut compositor);
    assert_eq!(lc.state.keys_pressed, vec![KEY_A]);

    // Clicking the window below cannot steal keyboard focus while an Exclusive layer holds it.
    compositor
        .pointer_move(Some(output), 500.0, 500.0)
        .expect("move");
    compositor.pointer_button(BUTTON_LEFT, true).expect("down");
    compositor.pointer_button(BUTTON_LEFT, false).expect("up");
    lc.roundtrip(&mut compositor);
    app.roundtrip(&mut compositor);
    assert_eq!(
        lc.state.keyboard_surface.as_ref(),
        Some(&lc.state.surfaces[launcher].surface)
    );

    // 2. Switching interactivity to OnDemand yields exclusive focus back to the window until clicked.
    lc.state.surfaces[launcher]
        .layer_surface
        .set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
    lc.state.surfaces[launcher].surface.commit();
    lc.roundtrip(&mut compositor);
    settle(&mut compositor);
    lc.roundtrip(&mut compositor);
    app.roundtrip(&mut compositor);
    assert_eq!(lc.state.keyboard_surface, None);
    assert_eq!(
        app.keyboard_focus().surface.as_ref(),
        Some(&app.window(win).surface)
    );

    // Clicking the OnDemand layer surface gives it keyboard focus and delivers pointer button.
    compositor
        .pointer_move(Some(output), 50.0, 50.0)
        .expect("move onto bar");
    compositor
        .pointer_button(BUTTON_LEFT, true)
        .expect("click bar down");
    compositor
        .pointer_button(BUTTON_LEFT, false)
        .expect("click bar up");
    lc.roundtrip(&mut compositor);
    app.roundtrip(&mut compositor);
    assert_eq!(
        lc.state.keyboard_surface.as_ref(),
        Some(&lc.state.surfaces[launcher].surface)
    );
    assert_eq!(
        lc.state.pointer_surface.as_ref(),
        Some(&lc.state.surfaces[launcher].surface)
    );
    assert!(lc.state.pointer_buttons.contains(&(BUTTON_LEFT, true)));

    // Clicking the window behind clears on-demand focus and returns keyboard focus to the window.
    compositor
        .pointer_move(Some(output), 500.0, 500.0)
        .expect("move onto window");
    compositor
        .pointer_button(BUTTON_LEFT, true)
        .expect("click window");
    compositor
        .pointer_button(BUTTON_LEFT, false)
        .expect("release window");
    lc.roundtrip(&mut compositor);
    app.roundtrip(&mut compositor);
    assert_eq!(lc.state.keyboard_surface, None);
    assert_eq!(
        app.keyboard_focus().surface.as_ref(),
        Some(&app.window(win).surface)
    );

    // 3. Switching to KeyboardInteractivity::None never takes keyboard focus on click,
    // and an empty input region lets pointer motion pass straight through to the window.
    lc.state.surfaces[launcher]
        .layer_surface
        .set_keyboard_interactivity(KeyboardInteractivity::None);
    lc.set_empty_input_region(launcher);
    lc.state.surfaces[launcher].surface.commit();
    lc.roundtrip(&mut compositor);
    settle(&mut compositor);

    lc.state.pointer_buttons.clear();
    compositor
        .pointer_move(Some(output), 50.0, 50.0)
        .expect("move over click-through layer");
    compositor
        .pointer_button(BUTTON_LEFT, true)
        .expect("click through");
    compositor
        .pointer_button(BUTTON_LEFT, false)
        .expect("release through");
    lc.roundtrip(&mut compositor);
    app.roundtrip(&mut compositor);

    assert_eq!(lc.state.keyboard_surface, None);
    assert!(
        lc.state.pointer_buttons.is_empty(),
        "empty input region should pass clicks through to the window behind"
    );
    assert_eq!(
        app.keyboard_focus().surface.as_ref(),
        Some(&app.window(win).surface)
    );
}

/// Story 4: output resize reconfigures anchored layer surfaces; output removal sends `closed`;
/// the popup it had is dismissed.
#[test]
fn output_resize_output_removal_and_popup_dismissal() {
    let mut compositor = agents_compositor();
    let out_a = compositor
        .add_output(OutputMode::new(1920, 1080, 60.0, 1.0).expect("mode"))
        .expect("out_a");
    let out_b = compositor
        .add_output(OutputMode::new(1280, 720, 60.0, 1.0).expect("mode"))
        .expect("out_b");
    settle(&mut compositor);

    let mut lc = LayerClient::connect(&mut compositor);
    assert_eq!(lc.state.outputs.len(), 2);

    // Pin a top bar to output B (index 1, 1280x720).
    let bar = lc.create_layer_surface(Layer::Top, Some(1), "bar-b");
    let ls = &lc.state.surfaces[bar].layer_surface;
    ls.set_anchor(Anchor::Top | Anchor::Left | Anchor::Right);
    ls.set_size(0, 40);
    ls.set_exclusive_zone(40);
    lc.state.surfaces[bar].surface.commit();
    lc.roundtrip(&mut compositor);
    assert_eq!(lc.ack_last(bar), (1280, 40));
    lc.attach(bar, 1280, 40, GREEN);
    lc.state.surfaces[bar].surface.commit();
    lc.roundtrip(&mut compositor);

    // Resize output B to 1600x900: bar receives a new configure with width 1600.
    compositor
        .configure_output(out_b, OutputMode::new(1600, 900, 60.0, 1.0).expect("mode"))
        .expect("configure_output");
    lc.roundtrip(&mut compositor);
    let last = *lc.state.surfaces[bar]
        .configures
        .last()
        .expect("reconfigured");
    assert_eq!((last.1, last.2), (1600, 40));

    let qh = lc.queue.handle();
    let wm_base = lc.state.xdg_wm_base.as_ref().expect("xdg_wm_base");
    let pos = wm_base.create_positioner(&qh, ());
    pos.set_size(100, 50);
    pos.set_anchor_rect(0, 0, 10, 10);
    let popup_wl = lc
        .state
        .compositor
        .as_ref()
        .expect("wl_compositor")
        .create_surface(&qh, ());
    let popup_xdg = wm_base.get_xdg_surface(&popup_wl, &qh, ());
    let popup = popup_xdg.get_popup(None, &pos, &qh, ());
    lc.state.surfaces[bar].layer_surface.get_popup(&popup);
    popup_wl.commit();
    lc.roundtrip(&mut compositor);
    assert_eq!(lc.state.popup_configures.len(), 1);
    assert_eq!(lc.state.popup_done_count, 0);

    // Removing output B sends `closed` to the bar on output B.
    let _ = out_a;
    compositor.remove_output(out_b).expect("remove_output");
    lc.roundtrip(&mut compositor);
    assert!(lc.state.surfaces[bar].closed);
    assert_eq!(lc.state.popup_done_count, 1);
}

/// Story 5: every layer-shell protocol error ends only the offending client; a healthy client
/// stays connected and continues to receive configures and draw.
#[test]
fn protocol_errors_end_only_the_offending_client() {
    let mut compositor = manual_compositor();
    let mut healthy = Client::connect(&mut compositor);
    let win = open_and_commit(&mut compositor, &mut healthy, RED);
    run_armed_deadlines(&mut compositor);

    // Case 1: buffer attached on initial commit before initial configure (InvalidSurfaceState = 0).
    {
        let mut bad = LayerClient::connect(&mut compositor);
        let idx = bad.create_layer_surface(Layer::Top, None, "early-buffer");
        bad.state.surfaces[idx].layer_surface.set_size(100, 50);
        bad.attach(idx, 100, 50, GREEN);
        bad.state.surfaces[idx].surface.commit();
        let err = bad
            .try_roundtrip(&mut compositor)
            .expect_err("early buffer must fail");
        assert_eq!(err.interface, "zwlr_layer_surface_v1");
        assert_eq!(
            err.code,
            zwlr_layer_surface_v1::Error::InvalidSurfaceState as u32
        );
    }

    // Case 2: zero width without Left|Right anchors (InvalidSize = 1).
    {
        let mut bad = LayerClient::connect(&mut compositor);
        let idx = bad.create_layer_surface(Layer::Top, None, "zero-width");
        bad.state.surfaces[idx]
            .layer_surface
            .set_anchor(Anchor::Top);
        bad.state.surfaces[idx].layer_surface.set_size(0, 50);
        bad.state.surfaces[idx].surface.commit();
        let err = bad
            .try_roundtrip(&mut compositor)
            .expect_err("zero width without opposite anchors must fail");
        assert_eq!(err.interface, "zwlr_layer_surface_v1");
        assert_eq!(err.code, zwlr_layer_surface_v1::Error::InvalidSize as u32);
    }

    // Case 3: surface already has another role (xdg_surface) -> ShellError::Role (0).
    {
        let mut bad = LayerClient::connect(&mut compositor);
        let qh = bad.queue.handle();
        let surface = bad
            .state
            .compositor
            .as_ref()
            .expect("wl_compositor")
            .create_surface(&qh, ());
        let xdg = bad
            .state
            .xdg_wm_base
            .as_ref()
            .expect("xdg_wm_base")
            .get_xdg_surface(&surface, &qh, ());
        let _toplevel = xdg.get_toplevel(&qh, ());
        let _ls = bad
            .state
            .layer_shell
            .as_ref()
            .expect("layer_shell")
            .get_layer_surface(&surface, None, Layer::Top, "conflict".to_owned(), &qh, 99);
        let err = bad
            .try_roundtrip(&mut compositor)
            .expect_err("conflicting role must fail");
        assert_eq!(err.interface, "zwlr_layer_shell_v1");
        assert_eq!(err.code, zwlr_layer_shell_v1::Error::Role as u32);
    }

    // Case 4: surface already had a buffer committed before get_layer_surface -> AlreadyConstructed (2).
    {
        let mut bad = LayerClient::connect(&mut compositor);
        let qh = bad.queue.handle();
        let surface = bad
            .state
            .compositor
            .as_ref()
            .expect("wl_compositor")
            .create_surface(&qh, ());
        let pixels = vec![0xFF_FF_FF_FF_u32; 4 * 4];
        let file = sealed_memory_file(&pixels);
        let pool = bad.state.shm.as_ref().expect("wl_shm").create_pool(
            file.as_fd(),
            (pixels.len() * 4) as i32,
            &qh,
            (),
        );
        let buf = pool.create_buffer(0, 4, 4, 16, wl_shm::Format::Argb8888, &qh, ());
        surface.attach(Some(&buf), 0, 0);
        surface.commit();
        bad.roundtrip(&mut compositor);
        let _ls = bad
            .state
            .layer_shell
            .as_ref()
            .expect("layer_shell")
            .get_layer_surface(
                &surface,
                None,
                Layer::Top,
                "already-buf".to_owned(),
                &qh,
                99,
            );
        let err = bad
            .try_roundtrip(&mut compositor)
            .expect_err("already constructed surface must fail");
        assert_eq!(err.interface, "zwlr_layer_shell_v1");
        assert_eq!(
            err.code,
            zwlr_layer_shell_v1::Error::AlreadyConstructed as u32
        );
    }

    // Case 5: exclusive edge set to an edge not in anchor -> InvalidExclusiveEdge (4).
    {
        let mut bad = LayerClient::connect(&mut compositor);
        let idx = bad.create_layer_surface(Layer::Top, None, "bad-edge");
        let ls = &bad.state.surfaces[idx].layer_surface;
        ls.set_anchor(Anchor::Top | Anchor::Left | Anchor::Right);
        ls.set_size(0, 40);
        ls.set_exclusive_edge(Anchor::Bottom);
        bad.state.surfaces[idx].surface.commit();
        let err = bad
            .try_roundtrip(&mut compositor)
            .expect_err("unanchored exclusive edge must fail");
        assert_eq!(err.interface, "zwlr_layer_surface_v1");
        assert_eq!(
            err.code,
            zwlr_layer_surface_v1::Error::InvalidExclusiveEdge as u32
        );
    }

    // The healthy client is completely unaffected and still draws frames.
    healthy.attach(win, 1256, 1408, BLUE);
    healthy.commit(win);
    healthy.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    assert_eq!(pixel_at(&mut compositor, OUTPUT, 100, 100), BLUE);
    assert_rests(&mut compositor);
}

/// Story 6: a client may attach its first buffer only once it has acknowledged a configure of this
/// mapping; an acknowledgement of a serial never sent counts for nothing.
#[test]
fn a_buffer_before_the_configure_is_acknowledged_is_an_error() {
    let mut compositor = manual_compositor();
    for told in [None, Some(0xDEAD_BEEF)] {
        let mut bad = LayerClient::connect(&mut compositor);
        let bar = bad.create_layer_surface(Layer::Top, None, "unacknowledged");
        bad.state.surfaces[bar].layer_surface.set_size(100, 50);
        bad.state.surfaces[bar].surface.commit();
        bad.roundtrip(&mut compositor);
        assert_eq!(bad.state.surfaces[bar].configures.len(), 1);
        if let Some(serial) = told {
            bad.state.surfaces[bar].layer_surface.ack_configure(serial);
        }
        bad.attach(bar, 100, 50, GREEN);
        bad.state.surfaces[bar].surface.commit();
        let error = bad
            .try_roundtrip(&mut compositor)
            .expect_err("a buffer before the acknowledgement must fail");
        assert_eq!(error.interface, "zwlr_layer_surface_v1");
        assert_eq!(
            error.code,
            zwlr_layer_surface_v1::Error::InvalidSurfaceState as u32
        );
    }
}

/// Story 7: a surface enters its output when it is shown, not before, and leaves it when it is
/// taken off; shown again, it is configured, acknowledged and entered anew.
#[test]
fn a_surface_enters_its_output_only_while_it_is_shown() {
    let mut compositor = manual_compositor();
    let mut client = LayerClient::connect(&mut compositor);
    let bar = client.create_layer_surface(Layer::Top, None, "bar");
    for shown in 1..=2 {
        client.state.surfaces[bar].layer_surface.set_size(100, 50);
        client.state.surfaces[bar].surface.commit();
        client.roundtrip(&mut compositor);
        assert_eq!(client.state.surfaces[bar].configures.len(), shown);
        assert_eq!(client.state.entered, shown - 1);
        client.ack_last(bar);
        client.attach(bar, 100, 50, GREEN);
        client.state.surfaces[bar].surface.commit();
        client.roundtrip(&mut compositor);
        assert_eq!(
            (client.state.entered, client.state.left),
            (shown, shown - 1)
        );
        client.state.surfaces[bar].surface.attach(None, 0, 0);
        client.state.surfaces[bar].surface.commit();
        client.roundtrip(&mut compositor);
        assert_eq!((client.state.entered, client.state.left), (shown, shown));
        run_armed_deadlines(&mut compositor);
    }
}

/// Story 8: a surface taller than the room left on its output, pushed down by a bar, takes a
/// smaller buffer without telling damage: what is drawn agrees with what the client told.
#[test]
fn a_surface_past_the_outputs_edge_takes_a_smaller_buffer_undamaged() {
    let mut compositor = manual_compositor();
    let mut client = LayerClient::connect(&mut compositor);
    let panel = client.create_layer_surface(Layer::Top, None, "panel");
    let layer_surface = &client.state.surfaces[panel].layer_surface;
    layer_surface.set_anchor(Anchor::Top | Anchor::Bottom);
    layer_surface.set_size(200, 0);
    client.state.surfaces[panel].surface.commit();
    client.roundtrip(&mut compositor);
    assert_eq!(client.ack_last(panel), (200, 1440));
    client.attach(panel, 200, 1440, GREEN);
    client.state.surfaces[panel].surface.commit();
    client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);

    let bar = client.create_layer_surface(Layer::Top, None, "bar");
    let layer_surface = &client.state.surfaces[bar].layer_surface;
    layer_surface.set_anchor(Anchor::Top);
    layer_surface.set_size(12, 12);
    layer_surface.set_exclusive_zone(12);
    client.state.surfaces[bar].surface.commit();
    client.roundtrip(&mut compositor);
    client.ack_last(bar);
    client.attach(bar, 12, 12, RED);
    client.state.surfaces[bar].surface.commit();
    client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);

    assert_eq!(client.ack_last(panel), (200, 1428));
    client.attach_undamaged(panel, 200, 1428, GREEN);
    client.state.surfaces[panel].surface.commit();
    client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    // The panel's middle, at its last row.
    assert_eq!(pixel_at(&mut compositor, OUTPUT, 1920, 2159), GREEN);
}

/// One random step of a layer-shell client, or of what happens around it.
#[derive(Debug, Clone)]
enum Step {
    Create(Layer),
    SetSize(u32, u32),
    SetAnchor(u32),
    SetExclusiveZone(i32),
    SetExclusiveEdge(u32),
    SetMargin([i32; 4]),
    SetInteractivity(u32),
    SetLayer(Layer),
    Acknowledge,
    Draw { size: (i32, i32), damaged: bool },
    Unmap,
    Commit,
    Menu { grabs: bool },
    DrawMenu,
    Destroy { with_surface: bool },
    Disconnect,
    Click(f64, f64),
    Fullscreen(bool),
    ResizeOutput { large: bool },
    Advance(u64),
}

fn random_layer() -> impl Strategy<Value = Layer> {
    prop_oneof![
        Just(Layer::Background),
        Just(Layer::Bottom),
        Just(Layer::Top),
        Just(Layer::Overlay),
    ]
}

/// A length a bar may ask or draw: small ones most often, some past the output's edges.
fn length() -> impl Strategy<Value = i32> {
    prop_oneof![4 => 1..200, 2 => 200..1000, 1 => Just(1500)]
}

fn random_step() -> impl Strategy<Value = Step> {
    let asked = || prop_oneof![1 => Just(0u32), 4 => length().prop_map(|side| side as u32)];
    let margin = || prop_oneof![4 => -20..60, 1 => any::<i32>()];
    prop_oneof![
        3 => random_layer().prop_map(Step::Create),
        3 => (asked(), asked()).prop_map(|(w, h)| Step::SetSize(w, h)),
        4 => prop_oneof![9 => 0..16u32, 1 => any::<u32>()].prop_map(Step::SetAnchor),
        3 => prop_oneof![4 => -1..100, 1 => any::<i32>()].prop_map(Step::SetExclusiveZone),
        1 => prop_oneof![Just(0u32), Just(1), Just(2), Just(4), Just(8), Just(3)]
            .prop_map(Step::SetExclusiveEdge),
        2 => [margin(), margin(), margin(), margin()].prop_map(Step::SetMargin),
        2 => prop_oneof![9 => 0..3u32, 1 => Just(3)].prop_map(Step::SetInteractivity),
        1 => random_layer().prop_map(Step::SetLayer),
        8 => Just(Step::Acknowledge),
        10 => ((length(), length()), any::<bool>())
            .prop_map(|(size, damaged)| Step::Draw { size, damaged }),
        1 => Just(Step::Unmap),
        8 => Just(Step::Commit),
        3 => any::<bool>().prop_map(|grabs| Step::Menu { grabs }),
        3 => Just(Step::DrawMenu),
        1 => any::<bool>().prop_map(|with_surface| Step::Destroy { with_surface }),
        1 => Just(Step::Disconnect),
        2 => (0.0..720.0, 0.0..400.0).prop_map(|(x, y)| Step::Click(x, y)),
        1 => any::<bool>().prop_map(Step::Fullscreen),
        1 => any::<bool>().prop_map(|large| Step::ResizeOutput { large }),
        5 => (0..40u64).prop_map(Step::Advance),
    ]
}

/// The output of the random steps, at a scale that rounds.
fn random_output(large: bool) -> OutputMode {
    let (width, height) = if large { (1280, 720) } else { (900, 500) };
    OutputMode::new(width, height, 60.0, 1.25).expect("a mode")
}

/// Sends `step` for the surface `which` names among those `client` has, if it needs one and there
/// is one. A step may break the protocol.
fn send_step(client: &mut LayerClient, which: usize, step: &Step) {
    if let Step::Create(layer) = step {
        client.create_layer_surface(*layer, None, "random");
        return;
    }
    let count = client.state.surfaces.len();
    if count == 0 {
        return;
    }
    let index = which % count;
    let record = &client.state.surfaces[index];
    let layer_surface = &record.layer_surface;
    match *step {
        Step::SetSize(width, height) => layer_surface.set_size(width, height),
        Step::SetAnchor(edges) => layer_surface.set_anchor(Anchor::from_bits_retain(edges)),
        Step::SetExclusiveZone(zone) => layer_surface.set_exclusive_zone(zone),
        Step::SetExclusiveEdge(edge) => {
            layer_surface.set_exclusive_edge(Anchor::from_bits_retain(edge));
        }
        Step::SetMargin([top, right, bottom, left]) => {
            layer_surface.set_margin(top, right, bottom, left);
        }
        Step::SetInteractivity(raw) => {
            if let Ok(interactivity) = KeyboardInteractivity::try_from(raw) {
                layer_surface.set_keyboard_interactivity(interactivity);
            }
        }
        Step::SetLayer(layer) => layer_surface.set_layer(layer),
        Step::Acknowledge => {
            if let Some(&(serial, ..)) = record.configures.last() {
                layer_surface.ack_configure(serial);
            }
        }
        Step::Draw {
            size: (width, height),
            damaged,
        } => {
            if damaged {
                client.attach(index, width, height, GREEN);
            } else {
                client.attach_undamaged(index, width, height, GREEN);
            }
            client.state.surfaces[index].surface.commit();
        }
        Step::Unmap => {
            record.surface.attach(None, 0, 0);
            record.surface.commit();
        }
        Step::Commit => record.surface.commit(),
        Step::Menu { grabs } => {
            let press = client.state.button_serial;
            let of = (index, (0, 0, 40, 10));
            client.menu = Some(client.ask_menu(of, grabs.then_some(press)));
        }
        Step::DrawMenu => client.draw_menu(),
        Step::Destroy { with_surface } => {
            layer_surface.destroy();
            if with_surface {
                record.surface.destroy();
            }
            client.state.surfaces.clear();
        }
        _ => {}
    }
}

/// Runs `steps` beside a window of another client: Yuna stays up, its picture agrees with what
/// the clients told (the scene's check), the window's client is never ended, and once the
/// layer-shell client is gone the window has the whole output again and Yuna rests.
fn run_random_steps(steps: &[(usize, Step)]) {
    let seat = AGENT_SEAT;
    let mut compositor = agents_compositor();
    let output = compositor
        .add_output(random_output(true))
        .expect("an output");
    let mut app = Client::connect(&mut compositor);
    let window = app.open_window(&mut compositor);
    let asked = app.window(window).configures[0].clone();
    app.ack(window);
    app.attach(window, asked.width, asked.height, RED);
    app.commit(window);
    app.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    let mut client = LayerClient::connect(&mut compositor);
    client.bind_seat_devices(&mut compositor);
    for (which, step) in steps {
        match *step {
            Step::Click(x, y) => {
                compositor.pointer_move(Some(output), x, y).expect("moved");
                for pressed in [true, false] {
                    compositor
                        .pointer_button(BUTTON_LEFT, pressed)
                        .expect("clicked");
                }
            }
            Step::Fullscreen(on) => {
                let window = Some(WindowId(1));
                compositor
                    .command(
                        yuna_ipc::Caller::on_seat(seat),
                        Command::SetFullscreen { window, on },
                    )
                    .expect("fullscreen");
            }
            Step::ResizeOutput { large } => compositor
                .configure_output(output, random_output(large))
                .expect("resized"),
            Step::Advance(ms) => compositor
                .advance(Duration::from_millis(ms))
                .expect("the manual clock moves"),
            _ => send_step(&mut client, *which, step),
        }
        let ended = client.try_roundtrip(&mut compositor).is_err();
        if ended || matches!(step, Step::Disconnect) {
            client = LayerClient::connect(&mut compositor);
            client.bind_seat_devices(&mut compositor);
        }
        app.roundtrip(&mut compositor);
        compositor
            .layout()
            .check_invariants()
            .expect("the layout holds");
        compositor.check_popups_and_keyboard().expect("they agree");
    }
    drop(client);
    app.roundtrip(&mut compositor);
    while compositor.next_deadline().is_some() {
        run_armed_deadlines(&mut compositor);
        app.roundtrip(&mut compositor);
    }
    let layout = compositor.layout();
    let whole = layout.output_rect(output).expect("the output's rectangle");
    assert_eq!(layout.working_area(output), Ok(whole));
    assert_rests(&mut compositor);
}

const EVERY_EDGE: Anchor = Anchor::Top
    .union(Anchor::Bottom)
    .union(Anchor::Left)
    .union(Anchor::Right);
const TOP_LEFT: Anchor = Anchor::Top.union(Anchor::Left);

/// A compositor with an agent's seat, whose input tests may send, and an output of `mode`.
fn agents_output(mode: OutputMode) -> (Compositor, OutputId) {
    let mut compositor = agents_compositor();
    let output = compositor.add_output(mode).expect("the output fits");
    settle(&mut compositor);
    (compositor, output)
}

fn full_hd() -> OutputMode {
    OutputMode::new(1920, 1080, 60.0, 1.0).expect("a usual mode")
}

/// Opens a window of `app` and shows it, `colour` at the size it is asked.
fn show_window(compositor: &mut Compositor, app: &mut Client, colour: u32) -> usize {
    let window = app.open_window(compositor);
    let asked = app.window(window).configures[0].clone();
    app.ack(window);
    app.attach(window, asked.width.max(300), asked.height.max(300), colour);
    app.commit(window);
    app.roundtrip(compositor);
    settle(compositor);
    app.roundtrip(compositor);
    window
}

/// Makes `app`'s `window`, `id` for Yuna, fullscreen, showing `size` pixels of `colour`.
fn show_fullscreen(
    compositor: &mut Compositor,
    app: &mut Client,
    (window, id): (usize, WindowId),
    (width, height): (i32, i32),
    colour: u32,
) {
    let on = Command::SetFullscreen {
        window: Some(id),
        on: true,
    };
    command(compositor, on);
    app.roundtrip(compositor);
    app.ack(window);
    app.attach(window, width, height, colour);
    app.commit(window);
    app.roundtrip(compositor);
    settle(compositor);
    app.roundtrip(compositor);
}

/// Shows a layer surface of `client`, of `size`, or of what it is asked where that is 0.
fn show_layer(
    compositor: &mut Compositor,
    client: &mut LayerClient,
    (layer, anchor, size): (Layer, Anchor, (u32, u32)),
    keyboard: KeyboardInteractivity,
    colour: u32,
) -> usize {
    let index = client.create_layer_surface(layer, None, "test");
    set_layer(client, index, (anchor, size), keyboard);
    client.state.surfaces[index].surface.commit();
    client.roundtrip(compositor);
    let (width, height) = client.ack_last(index);
    client.attach(index, width as i32, height as i32, colour);
    client.state.surfaces[index].surface.commit();
    client.roundtrip(compositor);
    settle(compositor);
    client.roundtrip(compositor);
    index
}

fn set_layer(
    client: &LayerClient,
    index: usize,
    (anchor, size): (Anchor, (u32, u32)),
    keyboard: KeyboardInteractivity,
) {
    let layer_surface = &client.state.surfaces[index].layer_surface;
    layer_surface.set_anchor(anchor);
    layer_surface.set_size(size.0, size.1);
    layer_surface.set_keyboard_interactivity(keyboard);
}

fn command(compositor: &mut Compositor, command: Command) {
    compositor
        .command(yuna_ipc::Caller::on_seat(AGENT_SEAT), command)
        .expect("the command is applied");
    settle(compositor);
    settle(compositor);
}

fn move_to(compositor: &mut Compositor, output: OutputId, (x, y): (f64, f64)) {
    compositor
        .pointer_move(Some(output), x, y)
        .expect("on the output");
}

fn click(compositor: &mut Compositor, output: OutputId, at: (f64, f64)) {
    move_to(compositor, output, at);
    for pressed in [true, false] {
        compositor
            .pointer_button(BUTTON_LEFT, pressed)
            .expect("the button moves");
    }
}

/// A fullscreen window hides the layers under it, around it and through it too, as `xdg-shell`
/// asks: around a film smaller than the output is an
/// empty screen, and neither the picture nor the
/// pointer finds the bar and the wallpaper there. They show again once it leaves fullscreen.
#[test]
fn a_fullscreen_window_hides_what_is_around_it_too() {
    let (mut compositor, output) = agents_output(full_hd());
    let empty = pixel_at(&mut compositor, output, 50, 50);
    let mut app = Client::connect(&mut compositor);
    let window = show_window(&mut compositor, &mut app, RED);
    let mut shell = LayerClient::connect(&mut compositor);
    shell.bind_seat_devices(&mut compositor);
    let none = KeyboardInteractivity::None;
    let wallpaper = (Layer::Background, EVERY_EDGE, (0, 0));
    show_layer(&mut compositor, &mut shell, wallpaper, none, CYAN);
    let panel = (Layer::Top, TOP_LEFT, (400, 100));
    let panel = show_layer(&mut compositor, &mut shell, panel, none, GREEN);
    assert_eq!(pixel_at(&mut compositor, output, 50, 50), GREEN);

    show_fullscreen(
        &mut compositor,
        &mut app,
        (window, WindowId(1)),
        (1000, 600),
        BLUE,
    );
    assert_eq!(pixel_at(&mut compositor, output, 960, 540), BLUE);
    assert_eq!(pixel_at(&mut compositor, output, 50, 50), empty);
    assert_eq!(pixel_at(&mut compositor, output, 1900, 1060), empty);
    move_to(&mut compositor, output, (50.0, 50.0));
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.state.pointer_surface, None);

    let off = Command::SetFullscreen {
        window: Some(WindowId(1)),
        on: false,
    };
    command(&mut compositor, off);
    assert_eq!(pixel_at(&mut compositor, output, 50, 50), GREEN);
    move_to(&mut compositor, output, (51.0, 50.0));
    shell.roundtrip(&mut compositor);
    assert_eq!(
        shell.state.pointer_surface.as_ref(),
        Some(&shell.state.surfaces[panel].surface)
    );
}

/// A fullscreen window scrolled out of view changes nothing to what is in view: the panel drawn
/// over a window is what the pointer is on.
#[test]
fn the_pointer_follows_the_picture_beside_a_fullscreen_window_scrolled_away() {
    let (mut compositor, output) = agents_output(full_hd());
    command(
        &mut compositor,
        Command::SetTiling(yuna_types::Tiling::Scrolling),
    );
    let mut app = Client::connect(&mut compositor);
    let first = show_window(&mut compositor, &mut app, RED);
    show_fullscreen(
        &mut compositor,
        &mut app,
        (first, WindowId(1)),
        (1920, 1080),
        RED,
    );
    show_window(&mut compositor, &mut app, BLUE);
    show_window(&mut compositor, &mut app, CYAN);
    command(&mut compositor, Command::FocusWindow(WindowId(2)));
    let mut shell = LayerClient::connect(&mut compositor);
    shell.bind_seat_devices(&mut compositor);
    let panel = (Layer::Top, TOP_LEFT, (400, 200));
    let none = KeyboardInteractivity::None;
    let panel = show_layer(&mut compositor, &mut shell, panel, none, GREEN);
    assert_eq!(pixel_at(&mut compositor, output, 100, 100), GREEN);
    move_to(&mut compositor, output, (100.0, 100.0));
    shell.roundtrip(&mut compositor);
    assert_eq!(
        shell.state.pointer_surface.as_ref(),
        Some(&shell.state.surfaces[panel].surface)
    );
}

/// How long after its commit each of 60 frames of a fullscreen game shows, one every 11.3 ms, on a
/// panel of 120 Hz with a variable rate; and how many callbacks a wallpaper it hides, drawn again at
/// each one, gets meanwhile.
fn game_over_a_wallpaper(animated: bool) -> (Vec<Duration>, usize) {
    let mode = OutputMode::new(1920, 1080, 120.0, 1.0).expect("a usual mode");
    let (mut compositor, _) = agents_output(mode.with_vrr(48.0).expect("within its rate"));
    let mut game = Client::connect(&mut compositor);
    let window = show_window(&mut compositor, &mut game, RED);
    let mut shell = LayerClient::connect(&mut compositor);
    let wallpaper = (Layer::Background, EVERY_EDGE, (0, 0));
    let none = KeyboardInteractivity::None;
    let wallpaper = show_layer(&mut compositor, &mut shell, wallpaper, none, CYAN);
    let shown = (window, WindowId(1));
    show_fullscreen(&mut compositor, &mut game, shown, (1920, 1080), BLUE);
    let before = game.window(window).feedback.len();
    let (mut next, mut committed, mut asked) = (compositor.now(), Vec::new(), 0);
    while committed.len() < 60 {
        if compositor.now() >= next {
            next += Duration::from_micros(11_300);
            game.request_feedback(window);
            let colour = if committed.len() % 2 == 0 { RED } else { BLUE };
            game.attach(window, 1920, 1080, colour);
            game.commit(window);
            game.roundtrip(&mut compositor);
            committed.push(compositor.now());
        }
        if animated && shell.state.called_back == asked {
            let surface = &shell.state.surfaces[wallpaper].surface;
            surface.frame(&shell.queue.handle(), OfAFrame);
            let colour = if asked % 2 == 0 { YELLOW } else { CYAN };
            shell.attach(wallpaper, 1920, 1080, colour);
            surface.commit();
            asked += 1;
        }
        if animated {
            shell.roundtrip(&mut compositor);
        }
        compositor
            .advance(Duration::from_micros(100))
            .expect("the clock moves");
    }
    settle(&mut compositor);
    game.roundtrip(&mut compositor);
    let feedback = &game.window(window).feedback[before..];
    let late = feedback.iter().zip(&committed).map(|(shown, at)| {
        let Feedback::Presented { time, .. } = shown else {
            panic!("a frame of the game never showed");
        };
        time.saturating_sub(*at)
    });
    (late.collect(), shell.state.called_back)
}

/// Games come first: an animated wallpaper that a fullscreen game hides moves none of its frames,
/// and is called back once a second at most, as a hidden window is.
#[test]
fn a_wallpaper_under_a_game_delays_none_of_its_frames() {
    let (alone, _) = game_over_a_wallpaper(false);
    let (beside, called_back) = game_over_a_wallpaper(true);
    assert_eq!(alone.len(), 60);
    assert_eq!(beside, alone);
    assert!(called_back <= 2, "{called_back} callbacks in 0.7 s");
}

/// A client cannot tell a `configure` sent before it unmapped its surface from the first one of its
/// next mapping: it may answer either.
#[test]
fn a_configure_on_its_way_across_an_unmap_ends_nobody() {
    let (mut compositor, output) = agents_output(full_hd());
    let mut shell = LayerClient::connect(&mut compositor);
    let bar = (
        Layer::Top,
        Anchor::Top | Anchor::Left | Anchor::Right,
        (0, 40),
    );
    let none = KeyboardInteractivity::None;
    let index = show_layer(&mut compositor, &mut shell, bar, none, GREEN);
    let seen = shell.state.surfaces[index].configures.len();
    let smaller = OutputMode::new(1600, 900, 60.0, 1.0).expect("a usual mode");
    compositor
        .configure_output(output, smaller)
        .expect("the output fits");
    // The client has not read that one yet: it hides its bar, then shows it again.
    shell.state.surfaces[index].surface.attach(None, 0, 0);
    shell.state.surfaces[index].surface.commit();
    set_layer(&shell, index, (bar.1, bar.2), none);
    shell.state.surfaces[index].surface.commit();
    shell.roundtrip(&mut compositor);
    let sent = shell.state.surfaces[index].configures[seen..].to_vec();
    assert_eq!(sent.len(), 2, "{sent:?}");
    let layer_surface = &shell.state.surfaces[index].layer_surface;
    layer_surface.ack_configure(sent[0].0);
    shell.attach(index, 1600, 40, GREEN);
    shell.state.surfaces[index].surface.commit();
    shell
        .try_roundtrip(&mut compositor)
        .expect("the client is not ended");
    settle(&mut compositor);
    assert_eq!(pixel_at(&mut compositor, output, 800, 20), GREEN);
}

/// An unmapped surface is again as it was created: in its first layer, without the keyboard nor
/// anything else it had asked.
#[test]
fn an_unmapped_surface_starts_again_from_its_creation() {
    let (mut compositor, output) = agents_output(full_hd());
    let mut shell = LayerClient::connect(&mut compositor);
    shell.bind_seat_devices(&mut compositor);
    let panel = (Layer::Top, TOP_LEFT, (400, 100));
    let exclusive = KeyboardInteractivity::Exclusive;
    let index = show_layer(&mut compositor, &mut shell, panel, exclusive, GREEN);
    assert!(shell.state.keyboard_surface.is_some());
    let surface = shell.state.surfaces[index].surface.clone();
    // What the unmapping commit itself sets goes too.
    let layer_surface = shell.state.surfaces[index].layer_surface.clone();
    layer_surface.set_margin(500, 0, 0, 500);
    surface.attach(None, 0, 0);
    surface.commit();
    layer_surface.set_size(300, 50);
    surface.commit();
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.ack_last(index), (300, 50));
    shell.attach(index, 300, 50, GREEN);
    surface.commit();
    shell.roundtrip(&mut compositor);
    settle(&mut compositor);
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.state.keyboard_surface, None);
    // Without its anchors and margins: centred.
    assert_eq!(pixel_at(&mut compositor, output, 960, 540), GREEN);
    assert_ne!(pixel_at(&mut compositor, output, 50, 50), GREEN);
}

/// A surface that a fullscreen window hides does not take its keys, which nothing on the screen
/// would explain; it has them once it shows.
#[test]
fn a_surface_hidden_by_a_game_leaves_it_the_keyboard() {
    let (mut compositor, _) = agents_output(full_hd());
    let mut game = Client::connect(&mut compositor);
    game.bind_keyboard(&mut compositor);
    let window = show_window(&mut compositor, &mut game, RED);
    let shown = (window, WindowId(1));
    show_fullscreen(&mut compositor, &mut game, shown, (1920, 1080), BLUE);
    let mut shell = LayerClient::connect(&mut compositor);
    shell.bind_seat_devices(&mut compositor);
    let launcher = (Layer::Top, TOP_LEFT, (400, 100));
    let exclusive = KeyboardInteractivity::Exclusive;
    let launcher = show_layer(&mut compositor, &mut shell, launcher, exclusive, GREEN);
    game.roundtrip(&mut compositor);
    assert_eq!(
        game.keyboard_focus().surface.as_ref(),
        Some(&game.window(window).surface)
    );
    assert_eq!(shell.state.keyboard_surface, None);

    let off = Command::SetFullscreen {
        window: Some(WindowId(1)),
        on: false,
    };
    command(&mut compositor, off);
    shell.roundtrip(&mut compositor);
    assert_eq!(
        shell.state.keyboard_surface.as_ref(),
        Some(&shell.state.surfaces[launcher].surface)
    );
}

/// An `on_demand` bar has the keyboard once clicked, or once it maps where no window has it, and lets
/// it go to a window that opens, and at a click on a wallpaper that takes none; it does not take it
/// again by itself.
#[test]
fn a_clicked_bar_lets_the_keyboard_go() {
    let (mut compositor, output) = agents_output(full_hd());
    let mut shell = LayerClient::connect(&mut compositor);
    shell.bind_seat_devices(&mut compositor);
    let wallpaper = (Layer::Background, EVERY_EDGE, (0, 0));
    let none = KeyboardInteractivity::None;
    show_layer(&mut compositor, &mut shell, wallpaper, none, CYAN);
    let bar = (Layer::Top, TOP_LEFT, (400, 100));
    let on_demand = KeyboardInteractivity::OnDemand;
    let bar = show_layer(&mut compositor, &mut shell, bar, on_demand, GREEN);
    let bar = shell.state.surfaces[bar].surface.clone();
    assert_eq!(shell.state.keyboard_surface.as_ref(), Some(&bar));
    click(&mut compositor, output, (900.0, 900.0));
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.state.keyboard_surface, None);

    click(&mut compositor, output, (50.0, 50.0));
    let mut app = Client::connect(&mut compositor);
    app.bind_keyboard(&mut compositor);
    let window = show_window(&mut compositor, &mut app, BLUE);
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.state.keyboard_surface, None);
    assert_eq!(
        app.keyboard_focus().surface.as_ref(),
        Some(&app.window(window).surface)
    );

    // Beside a window, one that maps takes nothing; and the window that closes gives it nothing.
    let other = (Layer::Top, Anchor::Top | Anchor::Right, (400, 100));
    show_layer(&mut compositor, &mut shell, other, on_demand, GREEN);
    assert_eq!(shell.state.keyboard_surface, None);
    drop(app);
    settle(&mut compositor);
    settle(&mut compositor);
    shell.roundtrip(&mut compositor);
    assert!(compositor.windows().is_empty());
    assert_eq!(shell.state.keyboard_surface, None);
}

/// A bar is clicked, then a launcher takes the keyboard alone, and a window is clicked meanwhile: once
/// the launcher goes, the keyboard is the window's, not the bar's.
#[test]
fn a_window_clicked_under_a_launcher_has_the_keyboard_after_it() {
    let (mut compositor, output) = agents_output(full_hd());
    let mut app = Client::connect(&mut compositor);
    app.bind_keyboard(&mut compositor);
    let window = show_window(&mut compositor, &mut app, BLUE);
    let mut shell = LayerClient::connect(&mut compositor);
    shell.bind_seat_devices(&mut compositor);
    let bar = (Layer::Top, TOP_LEFT, (400, 100));
    let on_demand = KeyboardInteractivity::OnDemand;
    show_layer(&mut compositor, &mut shell, bar, on_demand, GREEN);
    click(&mut compositor, output, (50.0, 50.0));
    let corner = Anchor::Bottom | Anchor::Right;
    let launcher = (Layer::Overlay, corner, (200, 100));
    let exclusive = KeyboardInteractivity::Exclusive;
    let launcher = show_layer(&mut compositor, &mut shell, launcher, exclusive, YELLOW);
    let held = shell.state.surfaces[launcher].surface.clone();
    click(&mut compositor, output, (900.0, 500.0));
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.state.keyboard_surface.as_ref(), Some(&held));
    shell.state.surfaces[launcher].layer_surface.destroy();
    shell.roundtrip(&mut compositor);
    app.roundtrip(&mut compositor);
    assert_eq!(shell.state.keyboard_surface, None);
    assert_eq!(
        app.keyboard_focus().surface.as_ref(),
        Some(&app.window(window).surface)
    );
}

/// A client that asks when its image shows is always answered: when it showed, or that it did not,
/// once its surface is unmapped, hidden by a fullscreen window, or its output removed.
#[test]
fn a_layer_surfaces_image_is_told_shown_or_not() {
    let (mut compositor, output) = agents_output(full_hd());
    let mut app = Client::connect(&mut compositor);
    let window = show_window(&mut compositor, &mut app, RED);
    let mut shell = LayerClient::connect(&mut compositor);
    let bar = (Layer::Top, TOP_LEFT, (400, 100));
    let none = KeyboardInteractivity::None;
    let index = show_layer(&mut compositor, &mut shell, bar, none, GREEN);
    let draw = |shell: &LayerClient, colour| {
        let surface = &shell.state.surfaces[index].surface;
        let presentation = shell.state.presentation.as_ref().expect("wp_presentation");
        presentation.feedback(surface, &shell.queue.handle(), ());
        shell.attach(index, 400, 100, colour);
        surface.commit();
    };
    draw(&shell, YELLOW);
    shell.roundtrip(&mut compositor);
    settle(&mut compositor);
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.state.shown, [true]);

    // Unmapped before any frame shows its image.
    draw(&shell, GREEN);
    shell.state.surfaces[index].surface.attach(None, 0, 0);
    shell.state.surfaces[index].surface.commit();
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.state.shown, [true, false]);

    set_layer(&shell, index, (bar.1, bar.2), none);
    shell.state.surfaces[index].surface.commit();
    shell.roundtrip(&mut compositor);
    shell.ack_last(index);
    draw(&shell, GREEN);
    shell.roundtrip(&mut compositor);
    settle(&mut compositor);
    let shown = (window, WindowId(1));
    show_fullscreen(&mut compositor, &mut app, shown, (1920, 1080), BLUE);
    draw(&shell, YELLOW);
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.state.shown, [true, false, true, false]);

    let off = Command::SetFullscreen {
        window: Some(WindowId(1)),
        on: false,
    };
    command(&mut compositor, off);
    compositor
        .add_output(full_hd())
        .expect("a second output, for a seat keeps one");
    draw(&shell, GREEN);
    shell.roundtrip(&mut compositor);
    compositor.remove_output(output).expect("the output goes");
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.state.shown, [true, false, true, false, false]);
}

/// A bar knows its output's scale before it draws, and a new one before the size that comes with it,
/// so that it draws once; its subsurfaces are drawn and clicked with it.
#[test]
fn a_bar_is_told_its_scale_first_and_shows_its_subsurfaces() {
    let mode = |scale| OutputMode::new(1920, 1080, 60.0, scale).expect("a usual mode");
    let (mut compositor, output) = agents_output(mode(2.0));
    let mut shell = LayerClient::connect(&mut compositor);
    shell.bind_seat_devices(&mut compositor);
    let bar = (
        Layer::Top,
        Anchor::Top | Anchor::Left | Anchor::Right,
        (0, 40),
    );
    let none = KeyboardInteractivity::None;
    let index = show_layer(&mut compositor, &mut shell, bar, none, GREEN);
    assert_eq!(shell.state.scales, [(2, 0)]);
    assert_eq!(shell.state.surfaces[index].configures.len(), 1);
    compositor
        .configure_output(output, mode(1.0))
        .expect("the output fits");
    settle(&mut compositor);
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.state.scales, [(2, 0), (1, 1)]);
    assert_eq!(shell.ack_last(index), (1920, 40));

    let handle = shell.queue.handle();
    let globals = shell.state.compositor.clone().expect("wl_compositor");
    let child = globals.create_surface(&handle, ());
    let parent = shell.state.surfaces[index].surface.clone();
    let subcompositor = shell.state.subcompositor.as_ref();
    let subcompositor = subcompositor.expect("wl_subcompositor");
    let role = subcompositor.get_subsurface(&child, &parent, &handle, ());
    role.set_position(100, 10);
    let file = sealed_memory_file(&[YELLOW; 20 * 20]);
    let shm = shell.state.shm.as_ref().expect("wl_shm");
    let pool = shm.create_pool(file.as_fd(), 20 * 20 * 4, &handle, ());
    let format = wl_shm::Format::Argb8888;
    let buffer = pool.create_buffer(0, 20, 20, 20 * 4, format, &handle, ());
    child.attach(Some(&buffer), 0, 0);
    child.damage_buffer(0, 0, 20, 20);
    child.commit();
    shell.attach(index, 1920, 40, GREEN);
    parent.commit();
    shell.roundtrip(&mut compositor);
    settle(&mut compositor);
    assert_eq!(pixel_at(&mut compositor, output, 110, 20), YELLOW);
    assert_eq!(pixel_at(&mut compositor, output, 90, 20), GREEN);
    move_to(&mut compositor, output, (110.0, 20.0));
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.state.pointer_surface.as_ref(), Some(&child));
}

/// A window's menu asks a grab, which would take the keyboard from the surface that holds it
/// alone: the menu is dismissed.
#[test]
fn a_menu_does_not_take_the_keyboard_from_an_exclusive_surface() {
    let (mut compositor, output) = agents_output(full_hd());
    let mut app = LayerClient::connect(&mut compositor);
    app.bind_seat_devices(&mut compositor);
    let handle = app.queue.handle();
    let globals = app.state.compositor.clone().expect("wl_compositor");
    let shell = app.state.xdg_wm_base.clone().expect("xdg_wm_base");
    let window = globals.create_surface(&handle, ());
    let window_role = shell.get_xdg_surface(&window, &handle, ());
    let _toplevel = window_role.get_toplevel(&handle, ());
    window.commit();
    app.roundtrip(&mut compositor);
    window_role.ack_configure(app.state.window_serial.expect("a configure"));
    let file = sealed_memory_file(&[RED; 800 * 800]);
    let shm = app.state.shm.as_ref().expect("wl_shm");
    let pool = shm.create_pool(file.as_fd(), 800 * 800 * 4, &handle, ());
    let format = wl_shm::Format::Argb8888;
    let buffer = pool.create_buffer(0, 800, 800, 800 * 4, format, &handle, ());
    window.attach(Some(&buffer), 0, 0);
    window.damage_buffer(0, 0, 800, 800);
    window.commit();
    app.roundtrip(&mut compositor);
    settle(&mut compositor);

    let mut holder = LayerClient::connect(&mut compositor);
    holder.bind_seat_devices(&mut compositor);
    let corner = Anchor::Bottom | Anchor::Right;
    let exclusive = KeyboardInteractivity::Exclusive;
    let prompt = (Layer::Overlay, corner, (200, 100));
    let prompt = show_layer(&mut compositor, &mut holder, prompt, exclusive, GREEN);
    let prompt = holder.state.surfaces[prompt].surface.clone();
    let placed = compositor.layout().arrange(output).expect("the output")[0].rect;
    move_to(
        &mut compositor,
        output,
        (placed.x + 100.0, placed.y + 100.0),
    );
    compositor
        .pointer_button(BUTTON_LEFT, true)
        .expect("the button moves");
    app.roundtrip(&mut compositor);
    let pressed = app.state.button_serial;
    assert_ne!(pressed, 0, "the window was not clicked");

    let positioner = shell.create_positioner(&handle, ());
    positioner.set_size(100, 50);
    positioner.set_anchor_rect(0, 0, 10, 10);
    let menu = globals.create_surface(&handle, ());
    let menu_role = shell.get_xdg_surface(&menu, &handle, ());
    let popup = menu_role.get_popup(Some(&window_role), &positioner, &handle, ());
    popup.grab(app.state.seat.as_ref().expect("wl_seat"), pressed);
    menu.commit();
    app.roundtrip(&mut compositor);
    settle(&mut compositor);
    holder.roundtrip(&mut compositor);
    assert_eq!(app.state.popup_done_count, 1);
    assert_eq!(holder.state.keyboard_surface.as_ref(), Some(&prompt));
}

/// While the session is locked, a bar shows nowhere, neither the pointer nor the keyboard finds it,
/// though it asks the keyboard alone, and what it draws is told not shown; it comes back as it was.
#[test]
fn a_bar_is_behind_the_sessions_lock() {
    let (mut compositor, output) = agents_output(full_hd());
    let mut shell = LayerClient::connect(&mut compositor);
    shell.bind_seat_devices(&mut compositor);
    let bar = (Layer::Overlay, Anchor::Top | Anchor::Left, (400, 100));
    let exclusive = KeyboardInteractivity::Exclusive;
    let index = show_layer(&mut compositor, &mut shell, bar, exclusive, GREEN);
    let surface = shell.state.surfaces[index].surface.clone();
    assert_eq!(shell.state.keyboard_surface.as_ref(), Some(&surface));
    move_to(&mut compositor, output, (50.0, 50.0));
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.state.pointer_surface.as_ref(), Some(&surface));

    let mut locker = Locker::connect(&mut compositor);
    let draw = |shell: &LayerClient| {
        let presentation = shell.state.presentation.as_ref().expect("wp_presentation");
        presentation.feedback(&surface, &shell.queue.handle(), ());
        surface.frame(&shell.queue.handle(), OfAFrame);
        shell.attach(index, 400, 100, YELLOW);
        surface.commit();
    };
    // One image that no frame showed yet as the session locks, one drawn since.
    draw(&shell);
    shell.roundtrip(&mut compositor);
    let lock = locker.lock();
    let covering = locker.add_surface(lock, "HEADLESS-1");
    locker.roundtrip(&mut compositor);
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.state.shown, [false]);
    settle(&mut compositor);
    shell.roundtrip(&mut compositor);
    let called_back = shell.state.called_back;
    draw(&shell);
    shell.roundtrip(&mut compositor);
    locker.show(covering, 0xFF_00_00_00);
    locker.roundtrip(&mut compositor);
    let by = Duration::from_millis(100);
    compositor.advance(by).expect("the clock moves");
    locker.roundtrip(&mut compositor);
    shell.roundtrip(&mut compositor);
    assert_eq!(locker.surface(covering).called_back, 1);
    let own = shell.state.called_back;
    assert_eq!(
        own, called_back,
        "the locker's frame calls back nobody else"
    );
    settle(&mut compositor);
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.state.called_back, called_back + 1);
    click(&mut compositor, output, (60.0, 60.0));
    compositor.tap_keys("a").expect("a key");
    shell.roundtrip(&mut compositor);
    assert_eq!(pixel_at(&mut compositor, output, 50, 50), 0xFF_00_00_00);
    assert_eq!(shell.state.keyboard_surface, None);
    assert_eq!(shell.state.pointer_surface, None);
    assert!(shell.state.keys_pressed.is_empty());
    assert!(shell.state.pointer_buttons.is_empty());
    assert_eq!(shell.state.shown, [false, false]);
    assert_rests(&mut compositor);

    locker.unlock(lock);
    locker.roundtrip(&mut compositor);
    settle(&mut compositor);
    move_to(&mut compositor, output, (50.0, 50.0));
    shell.roundtrip(&mut compositor);
    assert_eq!(pixel_at(&mut compositor, output, 50, 50), YELLOW);
    assert_eq!(shell.state.keyboard_surface.as_ref(), Some(&surface));
    assert_eq!(shell.state.pointer_surface.as_ref(), Some(&surface));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    /// Story 9: whatever a layer-shell client asks, in whatever order, valid or not.
    #[test]
    fn random_layer_surfaces_keep_yuna_up(
        steps in prop::collection::vec((0..8usize, random_step()), 1..60),
    ) {
        run_random_steps(&steps);
    }
}
