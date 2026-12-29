//! A compositor on libwayland that offers the tests' interface and notes what it is told, as the tests'
//! compositor on Yuna's wire does.

use std::cell::{Cell, RefCell};
use std::ffi::{CStr, CString, c_int, c_void};
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd};
use std::ptr;

use yuna_wayland::wire::{Argument, Interface, Kind, Sent};

use crate::ffi;

/// Arguments that no longer borrow anything, as an event of the judge takes them. An object is a number.
pub enum Value<'a> {
    /// One that names no object.
    Plain(&'a Sent<'a>),
    /// An object, by its number.
    Object(u32),
}

/// What the compositor was told.
#[derive(Default)]
struct Notes {
    requests: RefCell<Vec<(u32, String, Vec<String>)>>,
    descriptors: RefCell<Vec<OwnedFd>>,
    destroyed: RefCell<Vec<u32>>,
    clients_ended: Cell<u32>,
    /// The code of the error that the next request gets.
    refuse_next: Cell<Option<u32>>,
}

/// A client's end, told by libwayland. `listener` comes first, so that a pointer to it is one to the whole.
#[repr(C)]
struct Watch {
    listener: ffi::Listener,
    gone: Cell<bool>,
    notes: *const Notes,
}

/// A client of the judge's.
#[derive(Clone, Copy)]
pub struct JudgedClient {
    client: *mut ffi::Client,
    watch: *const Watch,
}

/// A global of the judge's.
#[derive(Clone, Copy)]
pub struct JudgedGlobal(*mut ffi::Global);

/// The server.
pub struct Libwayland {
    display: *mut ffi::Display,
    notes: Box<Notes>,
    interface: *const ffi::Interface,
    watches: Vec<*mut Watch>,
}

impl Libwayland {
    /// A server that offers nothing yet. `interface` is that of its globals. A client may leave `unread_limit` bytes
    /// of events unread.
    pub fn new(interface: &'static Interface, unread_limit: usize) -> Self {
        // SAFETY: the handler ignores its arguments.
        unsafe { ffi::wl_log_set_handler_server(keep_quiet) };
        // SAFETY: it takes nothing.
        let display = unsafe { ffi::wl_display_create() };
        assert!(!display.is_null(), "no display");
        // SAFETY: the display was just made.
        unsafe { ffi::wl_display_set_default_max_buffer_size(display, unread_limit) };
        Self {
            display,
            notes: Box::default(),
            interface: described(interface),
            watches: Vec::new(),
        }
    }

    /// Offers the interface in this version.
    pub fn offer(&mut self, version: u32) -> JudgedGlobal {
        let notes = ptr::from_ref(&*self.notes).cast_mut().cast();
        let version = c_int::try_from(version).expect("a small version");
        // SAFETY: the display lives; the interface is leaked and the notes are boxed, which both outlive it.
        // `bind` reads its data as these notes.
        let global =
            unsafe { ffi::wl_global_create(self.display, self.interface, version, notes, bind) };
        assert!(!global.is_null(), "no global");
        JudgedGlobal(global)
    }

    /// Tells the clients that a global is gone.
    pub fn withdraw(&mut self, global: JudgedGlobal) {
        // SAFETY: the caller has not forgotten the global.
        unsafe { ffi::wl_global_remove(global.0) }
    }

    /// Forgets a global, never used again.
    pub fn forget(&mut self, global: JudgedGlobal) {
        // SAFETY: as above.
        unsafe { ffi::wl_global_destroy(global.0) }
    }

    /// Takes a client's connected socket.
    pub fn connect(&mut self, socket: OwnedFd) -> JudgedClient {
        // SAFETY: the display lives, and takes the descriptor.
        let client = unsafe { ffi::wl_client_create(self.display, socket.into_raw_fd()) };
        assert!(!client.is_null(), "no client");
        let watch = Box::into_raw(Box::new(Watch {
            listener: ffi::Listener {
                link: ffi::List {
                    prev: ptr::null_mut(),
                    next: ptr::null_mut(),
                },
                notify: client_gone,
            },
            gone: Cell::new(false),
            notes: &raw const *self.notes,
        }));
        self.watches.push(watch);
        // SAFETY: the client was just made; the listener is freed after the display's end alone.
        unsafe { ffi::wl_client_add_destroy_listener(client, watch.cast()) };
        JudgedClient { client, watch }
    }

    /// Whether the client ended.
    pub fn is_gone(&self, client: JudgedClient) -> bool {
        // SAFETY: a watch lives as long as the server.
        unsafe { (*client.watch).gone.get() }
    }

    /// One round of its loop, which never waits, then the flush.
    pub fn round(&mut self) {
        // SAFETY: the display lives.
        unsafe {
            ffi::wl_event_loop_dispatch(ffi::wl_display_get_event_loop(self.display), 0);
            ffi::wl_display_flush_clients(self.display);
        }
    }

    /// Writes what waits for the clients.
    pub fn flush(&mut self) {
        // SAFETY: the display lives.
        unsafe { ffi::wl_display_flush_clients(self.display) }
    }

    /// The next serial.
    pub fn next_serial(&mut self) -> u32 {
        // SAFETY: the display lives.
        unsafe { ffi::wl_display_next_serial(self.display) }
    }

    fn resource(&self, client: JudgedClient, number: u32) -> Option<*mut ffi::Resource> {
        if self.is_gone(client) {
            return None;
        }
        // SAFETY: the client has not ended.
        let resource = unsafe { ffi::wl_client_get_object(client.client, number) };
        (!resource.is_null()).then_some(resource)
    }

    /// The version of the client's object of this number.
    pub fn version(&self, client: JudgedClient, number: u32) -> Option<u32> {
        let resource = self.resource(client, number)?;
        // SAFETY: the resource lives.
        let version = unsafe { ffi::wl_resource_get_version(resource) };
        Some(version.cast_unsigned())
    }

    /// Makes an object, whose number is the server's.
    pub fn create(&mut self, client: JudgedClient, version: u32) -> Option<u32> {
        if self.is_gone(client) {
            return None;
        }
        let version = c_int::try_from(version).expect("a small version");
        let notes = &raw const *self.notes;
        // SAFETY: the client has not ended; the interface and the notes outlive its resources.
        let made = unsafe { make(client.client, self.interface, version, 0, notes) };
        // SAFETY: the resource was just made.
        Some(unsafe { ffi::wl_resource_get_id(made) })
    }

    /// Ends the client's object of this number. Whether it lived.
    pub fn destroy(&mut self, client: JudgedClient, number: u32) -> bool {
        let Some(resource) = self.resource(client, number) else {
            return false;
        };
        // SAFETY: the resource lives.
        unsafe { ffi::wl_resource_destroy(resource) };
        // As Yuna's wire: what the compositor ends itself is not told.
        self.notes.destroyed.borrow_mut().pop();
        true
    }

    /// Tells an error of the client's object of this number.
    pub fn error(&mut self, client: JudgedClient, number: u32, code: u32, text: &str) {
        if let Some(resource) = self.resource(client, number) {
            let text = CString::new(text).expect("no zero");
            // SAFETY: the resource lives; the format takes one text, which is given.
            unsafe { ffi::wl_resource_post_error(resource, code, c"%s".as_ptr(), text.as_ptr()) }
        }
    }

    /// Has the next request, of any client, answered by an error of its object.
    pub fn refuse_next(&mut self, code: u32) {
        self.notes.refuse_next.set(Some(code));
    }

    /// Forgets [`Self::refuse_next`], if no request came.
    pub fn forget_refusal(&mut self) {
        self.notes.refuse_next.set(None);
    }

    /// Queues an event of the client's object of this number. The arguments must be the event's own: C checks
    /// nothing.
    pub fn send(&mut self, client: JudgedClient, number: u32, opcode: u16, values: &[Value<'_>]) {
        let Some(resource) = self.resource(client, number) else {
            return;
        };
        // What the arguments point to, kept until the event is written.
        let mut texts = Vec::new();
        let mut arrays: Vec<Box<ffi::Array>> = Vec::new();
        let mut arguments: Vec<_> = values
            .iter()
            .map(|value| match value {
                Value::Object(number) => ffi::Argument {
                    o: self.resource(client, *number).unwrap_or(ptr::null_mut()),
                },
                Value::Plain(Argument::Int(number)) => ffi::Argument { i: *number },
                Value::Plain(Argument::Uint(number)) => ffi::Argument { u: *number },
                Value::Plain(Argument::Fixed(number)) => ffi::Argument {
                    f: number.to_bits(),
                },
                Value::Plain(Argument::Text(None)) => ffi::Argument { s: ptr::null() },
                Value::Plain(Argument::Text(Some(text))) => {
                    let text = CString::new(*text).expect("no zero");
                    let start = text.as_ptr();
                    texts.push(text);
                    ffi::Argument { s: start }
                }
                Value::Plain(Argument::Array(array)) => {
                    arrays.push(Box::new(ffi::Array {
                        size: array.len(),
                        alloc: 0,
                        data: array.as_ptr().cast_mut().cast(),
                    }));
                    let last = arrays.last_mut().expect("just pushed");
                    ffi::Argument { a: &raw mut **last }
                }
                Value::Plain(Argument::Descriptor(descriptor)) => ffi::Argument {
                    h: descriptor.as_raw_fd(),
                },
                Value::Plain(Argument::Object(None)) => ffi::Argument { o: ptr::null_mut() },
                Value::Plain(Argument::Object(Some(_)) | Argument::NewObject(_)) => {
                    panic!("an object is given by its number")
                }
            })
            .collect();
        // SAFETY: the resource lives; the arguments are those of the event, as the caller promises, and what they point
        // to is kept above until the call returns.
        unsafe {
            ffi::wl_resource_post_event_array(resource, u32::from(opcode), arguments.as_mut_ptr());
        }
    }

    /// The requests noted since the last call.
    pub fn take_requests(&mut self) -> Vec<(u32, String, Vec<String>)> {
        self.notes.requests.take()
    }

    /// The descriptors received since the last call.
    pub fn take_descriptors(&mut self) -> Vec<OwnedFd> {
        self.notes.descriptors.take()
    }

    /// The numbers of the objects that ended since the last call, by a request or with their client.
    pub fn take_destroyed(&mut self) -> Vec<u32> {
        self.notes.destroyed.take()
    }

    /// How many clients ended.
    pub fn clients_ended(&self) -> u32 {
        self.notes.clients_ended.get()
    }
}

impl Drop for Libwayland {
    fn drop(&mut self) {
        // SAFETY: the display lives until here. Its clients go first, while their listeners and the notes
        // live.
        unsafe {
            ffi::wl_display_destroy_clients(self.display);
            ffi::wl_display_destroy(self.display);
        }
        for watch in self.watches.drain(..) {
            // SAFETY: each was made by `Box::into_raw`, and nothing uses it once the display has ended.
            drop(unsafe { Box::from_raw(watch) });
        }
    }
}

unsafe extern "C" fn keep_quiet(_: *const std::ffi::c_char, _: *mut c_void) {}

unsafe extern "C" fn client_gone(listener: *mut ffi::Listener, _: *mut c_void) {
    let watch = listener.cast::<Watch>();
    // SAFETY: the listener is the first field of a `Watch`, which lives as long as the server, as its notes do.
    unsafe {
        (*watch).gone.set(true);
        let ended = &(*(*watch).notes).clients_ended;
        ended.set(ended.get() + 1);
    }
}

/// Makes an object that notes its requests and its end.
///
/// # Safety
///
/// The client lives, and `interface` and `notes` outlive its resources.
unsafe fn make(
    client: *mut ffi::Client,
    interface: *const ffi::Interface,
    version: c_int,
    number: u32,
    notes: *const Notes,
) -> *mut ffi::Resource {
    // SAFETY: as promised. The resource keeps its interface as its implementation, which `note_request` reads.
    unsafe {
        let resource = ffi::wl_resource_create(client, interface, version, number);
        assert!(!resource.is_null(), "no resource");
        let data = notes.cast_mut().cast();
        ffi::wl_resource_set_dispatcher(
            resource,
            note_request,
            interface.cast(),
            data,
            Some(note_end),
        );
        resource
    }
}

unsafe extern "C" fn bind(client: *mut ffi::Client, notes: *mut c_void, version: u32, number: u32) {
    let interface = THING_IN_C.get().expect("described before it is offered").0;
    // SAFETY: libwayland gives a client that lives, and the notes that the global was given.
    unsafe {
        make(
            client,
            interface,
            version.cast_signed(),
            number,
            notes.cast(),
        )
    };
}

unsafe extern "C" fn note_end(resource: *mut ffi::Resource) {
    // SAFETY: libwayland gives a resource that lives until this returns, whose data are the notes.
    unsafe {
        let notes = &*ffi::wl_resource_get_user_data(resource).cast::<Notes>();
        let number = ffi::wl_resource_get_id(resource);
        notes.destroyed.borrow_mut().push(number);
    }
}

unsafe extern "C" fn note_request(
    interface: *const c_void,
    resource: *mut c_void,
    _: u32,
    message: *const ffi::Message,
    arguments: *mut ffi::Argument,
) -> c_int {
    let resource = resource.cast::<ffi::Resource>();
    // SAFETY: libwayland gives a resource that lives, whose data are the notes, the message of its request, and an argument
    // for each letter of the signature, of the kind that the letter says.
    unsafe {
        let notes = &*ffi::wl_resource_get_user_data(resource).cast::<Notes>();
        let name = CStr::from_ptr((*message).name).to_string_lossy();
        let signature = CStr::from_ptr((*message).signature).to_bytes();
        let kinds = signature
            .iter()
            .filter(|letter| letter.is_ascii_alphabetic());
        let mut said = Vec::new();
        for (at, kind) in kinds.enumerate() {
            let argument = *arguments.add(at);
            said.push(match kind {
                b'i' => argument.i.to_string(),
                b'u' => argument.u.to_string(),
                b'f' => (f64::from(argument.f) / 256.0).to_string(),
                b's' => {
                    let text = (!argument.s.is_null()).then(|| CStr::from_ptr(argument.s));
                    format!("{:?}", text.map(CStr::to_string_lossy))
                }
                b'o' => {
                    let object = argument.o;
                    let number = (!object.is_null()).then(|| ffi::wl_resource_get_id(object));
                    format!("{number:?}")
                }
                b'n' => {
                    let client = ffi::wl_resource_get_client(resource);
                    let version = ffi::wl_resource_get_version(resource);
                    make(client, interface.cast(), version, argument.n, notes);
                    argument.n.to_string()
                }
                b'a' => {
                    let array = &*argument.a;
                    let bytes = std::slice::from_raw_parts(array.data.cast::<u8>(), array.size);
                    format!("{bytes:?}")
                }
                b'h' => {
                    let descriptor = OwnedFd::from_raw_fd(argument.h);
                    notes.descriptors.borrow_mut().push(descriptor);
                    "a descriptor".to_owned()
                }
                other => panic!("the kind {other}"),
            });
        }
        let number = ffi::wl_resource_get_id(resource);
        notes
            .requests
            .borrow_mut()
            .push((number, name.clone().into_owned(), said));
        if let Some(code) = notes.refuse_next.take() {
            ffi::wl_resource_post_error(resource, code, c"refused".as_ptr());
        }
        if name == "destroy" {
            ffi::wl_resource_destroy(resource);
        }
    }
    0
}

/// The tests' interface as C's structures, made once.
struct InC(*const ffi::Interface);

// SAFETY: what it points to is leaked, and never written once it is made.
unsafe impl Send for InC {}
// SAFETY: as above.
unsafe impl Sync for InC {}

static THING_IN_C: std::sync::OnceLock<InC> = std::sync::OnceLock::new();

/// The interface as C's structures, whose messages name no interface but itself.
fn described(interface: &'static Interface) -> *const ffi::Interface {
    THING_IN_C
        .get_or_init(|| {
            let text = |text: &str| CString::new(text).expect("no zero").into_raw().cast_const();
            let described = Box::into_raw(Box::new(ffi::Interface {
                name: text(interface.name),
                version: interface.version.cast_signed(),
                method_count: 0,
                methods: ptr::null(),
                event_count: 0,
                events: ptr::null(),
            }));
            let itself = described.cast_const();
            let messages = |messages: &[yuna_wayland::wire::Message]| {
                let described: Vec<_> = messages
                    .iter()
                    .map(|message| {
                        let types: Vec<_> = message
                            .arguments
                            .iter()
                            .map(|kind| match kind {
                                Kind::Object { interface, .. } | Kind::NewObject { interface } => {
                                    interface.map_or(ptr::null(), |_| itself)
                                }
                                _ => ptr::null(),
                            })
                            .collect();
                        ffi::Message {
                            name: text(message.name),
                            signature: text(&signature(message)),
                            types: types.leak().as_ptr(),
                        }
                    })
                    .collect();
                &*described.leak()
            };
            let (methods, events) = (messages(interface.requests), messages(interface.events));
            // SAFETY: the structure was made above, and nothing reads it yet.
            unsafe {
                (*described).methods = methods.as_ptr();
                (*described).method_count = c_int::try_from(methods.len()).expect("a few");
                (*described).events = events.as_ptr();
                (*described).event_count = c_int::try_from(events.len()).expect("a few");
            }
            InC(itself)
        })
        .0
}

/// A message's arguments, in libwayland's letters.
pub fn signature(message: &yuna_wayland::wire::Message) -> String {
    let mut signature = String::new();
    if message.since > 1 {
        signature += &message.since.to_string();
    }
    for kind in message.arguments {
        signature += match kind {
            Kind::Int => "i",
            Kind::Uint => "u",
            Kind::Fixed => "f",
            Kind::Text { nullable: false } => "s",
            Kind::Text { nullable: true } => "?s",
            Kind::Object {
                nullable: false, ..
            } => "o",
            Kind::Object { nullable: true, .. } => "?o",
            Kind::NewObject { .. } => "n",
            Kind::Array => "a",
            Kind::Descriptor => "h",
        };
    }
    signature
}

/// What libwayland says of an interface: its name, its version, and the name and the signature of each request and
/// each event.
pub type Description = (String, u32, Vec<(String, String)>, Vec<(String, String)>);

/// libwayland's own descriptions of `wl_display`, `wl_registry` and `wl_callback`.
pub fn the_wires_own() -> [Description; 3] {
    // SAFETY: libwayland's constants, whose texts end with a zero and whose counts are those of their arrays.
    unsafe {
        [
            description(&raw const ffi::wl_display_interface),
            description(&raw const ffi::wl_registry_interface),
            description(&raw const ffi::wl_callback_interface),
        ]
    }
}

/// # Safety
///
/// `interface` is one of libwayland's constants.
unsafe fn description(interface: *const ffi::Interface) -> Description {
    let messages = |first: *const ffi::Message, count: c_int| {
        (0..usize::try_from(count).expect("a count"))
            .map(|at| {
                // SAFETY: as promised, `first` begins an array of `count`.
                let message = unsafe { &*first.add(at) };
                (text(message.name), text(message.signature))
            })
            .collect()
    };
    // SAFETY: as promised.
    let interface = unsafe { &*interface };
    (
        text(interface.name),
        interface.version.cast_unsigned(),
        messages(interface.methods, interface.method_count),
        messages(interface.events, interface.event_count),
    )
}

fn text(start: *const std::ffi::c_char) -> String {
    // SAFETY: given by `description` alone, a text of libwayland's constants.
    unsafe { CStr::from_ptr(start) }
        .to_string_lossy()
        .into_owned()
}
