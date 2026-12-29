//! On libwayland, as a compositor in C uses it: a table of functions for each interface.

use std::cell::Cell;
use std::ffi::{c_int, c_void};
use std::os::fd::{IntoRawFd, OwnedFd};
use std::ptr;

use yuna_wayland_reference::ffi::{self, Argument, Client, Display, Resource};

use crate::{Compositor, VERSION};

type AnyRequest = Option<unsafe extern "C" fn()>;

#[repr(C)]
struct CompositorRequests {
    create_surface: unsafe extern "C" fn(*mut Client, *mut Resource, u32),
    create_region: AnyRequest,
    release: AnyRequest,
}

#[repr(C)]
struct SurfaceRequests {
    destroy: AnyRequest,
    attach: AnyRequest,
    damage: unsafe extern "C" fn(*mut Client, *mut Resource, i32, i32, i32, i32),
    frame: unsafe extern "C" fn(*mut Client, *mut Resource, u32),
    /// Those that this client never makes.
    others: [AnyRequest; 12],
}

static COMPOSITOR: CompositorRequests = CompositorRequests {
    create_surface,
    create_region: None,
    release: None,
};

static SURFACE: SurfaceRequests = SurfaceRequests {
    destroy: None,
    attach: None,
    damage,
    frame,
    others: [None; 12],
};

#[derive(Default)]
struct State {
    surface: Cell<Option<*mut Resource>>,
    handled: Cell<u32>,
}

/// The state that a resource was given.
///
/// # Safety
///
/// The resource lives, and is one that `bind` or `create_surface` made.
unsafe fn state_of<'a>(resource: *mut Resource) -> &'a State {
    // SAFETY: as promised; the state outlives the display.
    unsafe { &*ffi::wl_resource_get_user_data(resource).cast() }
}

unsafe extern "C" fn bind(client: *mut Client, state: *mut c_void, version: u32, number: u32) {
    // SAFETY: libwayland gives a client that lives, and the global's own state.
    unsafe {
        let interface = &raw const ffi::wl_compositor_interface;
        let made = ffi::wl_resource_create(client, interface, version.cast_signed(), number);
        let requests = (&raw const COMPOSITOR).cast();
        ffi::wl_resource_set_implementation(made, requests, state, None);
    }
}

unsafe extern "C" fn create_surface(client: *mut Client, compositor: *mut Resource, number: u32) {
    // SAFETY: libwayland gives a client and a resource that live.
    unsafe {
        let state = state_of(compositor);
        let version = ffi::wl_resource_get_version(compositor);
        let interface = &raw const ffi::wl_surface_interface;
        let made = ffi::wl_resource_create(client, interface, version, number);
        let data = ptr::from_ref(state).cast_mut().cast();
        ffi::wl_resource_set_implementation(made, (&raw const SURFACE).cast(), data, None);
        state.surface.set(Some(made));
    }
}

unsafe extern "C" fn damage(
    _: *mut Client,
    surface: *mut Resource,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) {
    std::hint::black_box((x, y, width, height));
    // SAFETY: libwayland gives a resource that lives.
    let state = unsafe { state_of(surface) };
    state.handled.set(state.handled.get() + 1);
}

unsafe extern "C" fn frame(client: *mut Client, surface: *mut Resource, number: u32) {
    // SAFETY: libwayland gives a client and a resource that live; `done` takes one number.
    unsafe {
        let state = state_of(surface);
        state.handled.set(state.handled.get() + 1);
        let interface = &raw const ffi::wl_callback_interface;
        let callback = ffi::wl_resource_create(client, interface, 1, number);
        let mut done = [Argument {
            u: state.handled.get(),
        }];
        ffi::wl_resource_post_event_array(callback, 0, done.as_mut_ptr());
        ffi::wl_resource_destroy(callback);
    }
}

pub struct OnLibwayland {
    display: *mut Display,
    state: Box<State>,
}

impl OnLibwayland {
    pub fn new() -> Self {
        let state = Box::<State>::default();
        let version = c_int::try_from(VERSION).expect("small");
        // SAFETY: the display was just made; the state outlives it, as both live to the program's end.
        let display = unsafe {
            let display = ffi::wl_display_create();
            ffi::wl_display_set_default_max_buffer_size(display, 1 << 20);
            let interface = &raw const ffi::wl_compositor_interface;
            let data = ptr::from_ref(&*state).cast_mut().cast();
            ffi::wl_global_create(display, interface, version, data, bind);
            display
        };
        Self { display, state }
    }
}

impl Compositor for OnLibwayland {
    fn connect(&mut self, socket: OwnedFd) {
        // SAFETY: the display lives, and takes the descriptor.
        let client = unsafe { ffi::wl_client_create(self.display, socket.into_raw_fd()) };
        assert!(!client.is_null(), "no client");
    }

    fn round(&mut self) {
        // SAFETY: the display lives.
        unsafe {
            ffi::wl_event_loop_dispatch(ffi::wl_display_get_event_loop(self.display), 0);
            ffi::wl_display_flush_clients(self.display);
        }
    }

    fn tell_scale(&mut self) {
        let surface = self.state.surface.get().expect("a surface");
        let mut scale = [Argument { i: 2 }];
        // SAFETY: the surface lives as long as its client; the event takes one number.
        unsafe { ffi::wl_resource_post_event_array(surface, 2, scale.as_mut_ptr()) };
    }

    fn handled(&self) -> u32 {
        self.state.handled.get()
    }
}
