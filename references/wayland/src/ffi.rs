//! What is used of libwayland 1.26's server interface (`wayland-server-core.h`, `wayland-util.h`).
#![allow(missing_docs, reason = "libwayland documents them")]

use std::ffi::{c_char, c_int, c_void};

/// Structures that libwayland alone reads.
macro_rules! opaque {
    ($($name:ident),*) => {$(
        #[repr(C)]
        pub struct $name { _private: [u8; 0] }
    )*};
}
opaque!(Display, Client, Resource, Global, EventLoop);

#[repr(C)]
pub struct Message {
    pub name: *const c_char,
    pub signature: *const c_char,
    pub types: *const *const Interface,
}

#[repr(C)]
pub struct Interface {
    pub name: *const c_char,
    pub version: c_int,
    pub method_count: c_int,
    pub methods: *const Message,
    pub event_count: c_int,
    pub events: *const Message,
}

#[repr(C)]
pub struct Array {
    pub size: usize,
    pub alloc: usize,
    pub data: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union Argument {
    pub i: i32,
    pub u: u32,
    pub f: i32,
    pub s: *const c_char,
    pub o: *mut Resource,
    pub n: u32,
    pub a: *mut Array,
    pub h: i32,
}

#[repr(C)]
pub struct List {
    pub prev: *mut List,
    pub next: *mut List,
}

#[repr(C)]
pub struct Listener {
    pub link: List,
    pub notify: unsafe extern "C" fn(*mut Listener, *mut c_void),
}

pub type Bind = unsafe extern "C" fn(*mut Client, *mut c_void, u32, u32);
pub type Dispatcher =
    unsafe extern "C" fn(*const c_void, *mut c_void, u32, *const Message, *mut Argument) -> c_int;
pub type ResourceDestroy = unsafe extern "C" fn(*mut Resource);
pub type Withdrawn = unsafe extern "C" fn(*mut Global);
/// Its second argument is a `va_list`, which nothing here reads.
pub type Log = unsafe extern "C" fn(*const c_char, *mut c_void);

/// An enumeration, and `wayland-scanner`'s function that says whether a number means something in a version.
#[repr(C)]
pub struct Enumeration {
    pub name: *const c_char,
    pub is_valid: unsafe extern "C" fn(u32, u32) -> bool,
}

unsafe extern "C" {
    // Written by `build.rs`.
    pub static yuna_interfaces: *const *const Interface;
    pub static yuna_interface_count: usize;
    pub static yuna_enumerations: *const Enumeration;
    pub static yuna_enumeration_count: usize;

    pub static wl_callback_interface: Interface;
    pub static wl_compositor_interface: Interface;
    pub static wl_surface_interface: Interface;

    pub fn wl_log_set_handler_server(handler: Log);
    pub fn wl_display_create() -> *mut Display;
    pub fn wl_display_destroy(display: *mut Display);
    pub fn wl_display_destroy_clients(display: *mut Display);
    pub fn wl_display_get_event_loop(display: *mut Display) -> *mut EventLoop;
    pub fn wl_display_add_socket(display: *mut Display, name: *const c_char) -> c_int;
    pub fn wl_display_flush_clients(display: *mut Display);
    pub fn wl_display_next_serial(display: *mut Display) -> u32;
    pub fn wl_display_set_default_max_buffer_size(display: *mut Display, size: usize);
    pub fn wl_event_loop_dispatch(events: *mut EventLoop, timeout: c_int) -> c_int;

    pub fn wl_client_create(display: *mut Display, fd: c_int) -> *mut Client;
    pub fn wl_client_get_object(client: *mut Client, id: u32) -> *mut Resource;
    pub fn wl_client_add_destroy_listener(client: *mut Client, listener: *mut Listener);

    pub fn wl_global_create(
        display: *mut Display,
        interface: *const Interface,
        version: c_int,
        data: *mut c_void,
        bind: Bind,
    ) -> *mut Global;
    pub fn wl_global_remove(global: *mut Global);
    pub fn wl_global_destroy(global: *mut Global);
    pub fn wl_global_set_withdrawn_listener(global: *mut Global, withdrawn: Withdrawn);
    pub fn wl_global_get_user_data(global: *const Global) -> *mut c_void;
    pub fn wl_fixes_handle_ack_global_remove(
        fixes: *mut Resource,
        registry: *mut Resource,
        name: u32,
    );

    pub fn wl_resource_create(
        client: *mut Client,
        interface: *const Interface,
        version: c_int,
        id: u32,
    ) -> *mut Resource;
    pub fn wl_resource_destroy(resource: *mut Resource);
    pub fn wl_resource_set_dispatcher(
        resource: *mut Resource,
        dispatcher: Dispatcher,
        implementation: *const c_void,
        data: *mut c_void,
        destroy: Option<ResourceDestroy>,
    );
    pub fn wl_resource_set_implementation(
        resource: *mut Resource,
        implementation: *const c_void,
        data: *mut c_void,
        destroy: Option<ResourceDestroy>,
    );
    pub fn wl_resource_get_id(resource: *mut Resource) -> u32;
    pub fn wl_resource_get_version(resource: *const Resource) -> c_int;
    pub fn wl_resource_get_client(resource: *mut Resource) -> *mut Client;
    pub fn wl_resource_get_user_data(resource: *mut Resource) -> *mut c_void;
    pub fn wl_resource_post_event_array(
        resource: *mut Resource,
        opcode: u32,
        arguments: *mut Argument,
    );
    pub fn wl_resource_post_error(resource: *mut Resource, code: u32, format: *const c_char, ...);
}
