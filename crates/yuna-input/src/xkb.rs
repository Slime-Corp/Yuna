//! libxkbcommon, as much of it as Yuna calls: a context, the keymaps it compiles, the state of a
//! keyboard, and the names of the keysyms
//! ([why it is kept](../../../docs/rules/independence.md)).
//!
//! The library counts the references to its objects without atomics: none of these types is sent to
//! another thread. A keymap never changes once it is compiled.

#![expect(
    unsafe_code,
    reason = "libxkbcommon is a C library: its calls that take a string or give a pointer"
)]

use std::cell::UnsafeCell;
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::fmt;
use std::marker::{PhantomData, PhantomPinned};
use std::path::PathBuf;
use std::ptr::NonNull;

/// The library's own objects, which Yuna only points to. The cell says that the library may write
/// there through a shared reference, the marker that they stay on their thread.
type Bytes = UnsafeCell<[u8; 0]>;
type Stays = PhantomData<(*mut u8, PhantomPinned)>;

#[repr(C)]
struct RawContext {
    _bytes: Bytes,
    _stays: Stays,
}

#[repr(C)]
struct RawKeymap {
    _bytes: Bytes,
    _stays: Stays,
}

#[repr(C)]
struct RawState {
    _bytes: Bytes,
    _stays: Stays,
}

/// `struct xkb_rule_names`.
#[repr(C)]
struct RuleNames {
    rules: *const c_char,
    model: *const c_char,
    layout: *const c_char,
    variant: *const c_char,
    options: *const c_char,
}

/// `XKB_CONTEXT_NO_ENVIRONMENT_NAMES`: a layout is named by Yuna, never by `XKB_DEFAULT_LAYOUT`.
const CONTEXT_NO_ENVIRONMENT_NAMES: c_uint = 1 << 1;
/// `XKB_LOG_LEVEL_CRITICAL`.
const LOG_CRITICAL: c_int = 10;
/// `XKB_KEYMAP_FORMAT_TEXT_V1`.
const FORMAT_TEXT_V1: c_uint = 1;
/// `XKB_KEYMAP_COMPILE_NO_FLAGS`.
const COMPILE_NO_FLAGS: c_uint = 0;

#[link(name = "xkbcommon")]
unsafe extern "C" {
    safe fn xkb_context_new(flags: c_uint) -> Option<NonNull<RawContext>>;
    fn xkb_context_unref(context: NonNull<RawContext>);
    safe fn xkb_context_set_log_level(context: &RawContext, level: c_int);
    safe fn xkb_context_num_include_paths(context: &RawContext) -> c_uint;
    safe fn xkb_context_include_path_get(context: &RawContext, index: c_uint) -> *const c_char;

    fn xkb_keymap_new_from_names(
        context: &RawContext,
        names: &RuleNames,
        flags: c_uint,
    ) -> Option<NonNull<RawKeymap>>;
    fn xkb_keymap_new_from_buffer(
        context: &RawContext,
        buffer: *const c_char,
        length: usize,
        format: c_uint,
        flags: c_uint,
    ) -> Option<NonNull<RawKeymap>>;
    safe fn xkb_keymap_ref(keymap: &RawKeymap) -> NonNull<RawKeymap>;
    fn xkb_keymap_unref(keymap: NonNull<RawKeymap>);
    safe fn xkb_keymap_get_as_string(keymap: &RawKeymap, format: c_uint) -> *mut c_char;
    safe fn xkb_keymap_min_keycode(keymap: &RawKeymap) -> u32;
    safe fn xkb_keymap_max_keycode(keymap: &RawKeymap) -> u32;
    safe fn xkb_keymap_key_get_name(keymap: &RawKeymap, key: u32) -> *const c_char;
    safe fn xkb_keymap_num_layouts(keymap: &RawKeymap) -> u32;
    safe fn xkb_keymap_num_layouts_for_key(keymap: &RawKeymap, key: u32) -> u32;
    safe fn xkb_keymap_num_levels_for_key(keymap: &RawKeymap, key: u32, layout: u32) -> u32;
    safe fn xkb_keymap_key_get_syms_by_level(
        keymap: &RawKeymap,
        key: u32,
        layout: u32,
        level: u32,
        syms: &mut *const Keysym,
    ) -> c_int;

    safe fn xkb_state_new(keymap: &RawKeymap) -> Option<NonNull<RawState>>;
    fn xkb_state_unref(state: NonNull<RawState>);
    safe fn xkb_state_update_key(state: &RawState, key: u32, direction: c_uint) -> c_uint;
    safe fn xkb_state_update_mask(
        state: &RawState,
        depressed: u32,
        latched: u32,
        locked: u32,
        depressed_layout: u32,
        latched_layout: u32,
        locked_layout: u32,
    ) -> c_uint;
    safe fn xkb_state_key_get_one_sym(state: &RawState, key: u32) -> Keysym;
    safe fn xkb_state_serialize_mods(state: &RawState, components: c_uint) -> u32;
    safe fn xkb_state_serialize_layout(state: &RawState, components: c_uint) -> u32;

    fn xkb_keysym_get_name(keysym: Keysym, buffer: *mut c_char, size: usize) -> c_int;
    fn xkb_keysym_from_name(name: *const c_char, flags: c_uint) -> Keysym;
    safe fn xkb_utf32_to_keysym(character: u32) -> Keysym;

    /// The C library's, which frees what the library above allocates for its caller.
    fn free(allocated: *mut c_void);
}

/// What a key types, as XKB numbers it: a character, or a key's function, such as Shift's.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(transparent)]
pub struct Keysym(u32);

impl Keysym {
    /// That of a key that types nothing.
    pub const NO_SYMBOL: Keysym = Keysym(0);
    /// Backspace.
    pub const BACKSPACE: Keysym = Keysym(0xff08);
    /// Tab.
    pub const TAB: Keysym = Keysym(0xff09);
    /// Enter.
    pub const RETURN: Keysym = Keysym(0xff0d);

    pub(crate) const ISO_LEVEL3_SHIFT: Keysym = Keysym(0xfe03);
    pub(crate) const ISO_GROUP_LOCK: Keysym = Keysym(0xfe07);
    pub(crate) const ISO_NEXT_GROUP: Keysym = Keysym(0xfe08);
    pub(crate) const ISO_NEXT_GROUP_LOCK: Keysym = Keysym(0xfe09);
    pub(crate) const ISO_PREV_GROUP: Keysym = Keysym(0xfe0a);
    pub(crate) const ISO_PREV_GROUP_LOCK: Keysym = Keysym(0xfe0b);
    pub(crate) const ISO_FIRST_GROUP: Keysym = Keysym(0xfe0c);
    pub(crate) const ISO_FIRST_GROUP_LOCK: Keysym = Keysym(0xfe0d);
    pub(crate) const ISO_LAST_GROUP: Keysym = Keysym(0xfe0e);
    pub(crate) const ISO_LAST_GROUP_LOCK: Keysym = Keysym(0xfe0f);
    pub(crate) const ISO_LEVEL5_SHIFT: Keysym = Keysym(0xfe11);
    pub(crate) const SHIFT_L: Keysym = Keysym(0xffe1);
    pub(crate) const SHIFT_R: Keysym = Keysym(0xffe2);
    pub(crate) const CONTROL_L: Keysym = Keysym(0xffe3);
    pub(crate) const CONTROL_R: Keysym = Keysym(0xffe4);
    pub(crate) const META_L: Keysym = Keysym(0xffe7);
    pub(crate) const META_R: Keysym = Keysym(0xffe8);
    pub(crate) const ALT_L: Keysym = Keysym(0xffe9);
    pub(crate) const ALT_R: Keysym = Keysym(0xffea);
    pub(crate) const SUPER_L: Keysym = Keysym(0xffeb);
    pub(crate) const SUPER_R: Keysym = Keysym(0xffec);
    pub(crate) const HYPER_L: Keysym = Keysym(0xffed);
    pub(crate) const HYPER_R: Keysym = Keysym(0xffee);

    /// Its number.
    pub fn raw(self) -> u32 {
        self.0
    }

    /// The one that types `character`; [`Keysym::NO_SYMBOL`] where XKB has none. A new line is typed
    /// by Return, as on a keyboard, where XKB has a line feed's own.
    pub fn of_char(character: char) -> Keysym {
        let typed = if character == '\n' { '\r' } else { character };
        xkb_utf32_to_keysym(u32::from(typed))
    }

    /// The one of this name: exactly as written, else whatever the case ("return").
    pub fn named(name: &str) -> Option<Keysym> {
        let name = CString::new(name).ok()?;
        // `XKB_KEYSYM_NO_FLAGS`, then `XKB_KEYSYM_CASE_INSENSITIVE`.
        [0, 1]
            .into_iter()
            // SAFETY: `name` is a string that ends with a NUL, and lives through the call.
            .map(|flags| unsafe { xkb_keysym_from_name(name.as_ptr(), flags) })
            .find(|&keysym| keysym != Keysym::NO_SYMBOL)
    }

    /// Its name; none for a number that is no keysym.
    pub fn name(self) -> Option<String> {
        // The longest name that the library documents has 27 bytes, its NUL included.
        let mut buffer = [0_u8; 64];
        // SAFETY: the library writes at most `buffer.len()` bytes there, its NUL included.
        let length = unsafe { xkb_keysym_get_name(self, buffer.as_mut_ptr().cast(), buffer.len()) };
        if length <= 0 {
            return None;
        }
        let name = CStr::from_bytes_until_nul(&buffer).ok()?;
        name.to_str().ok().map(str::to_owned)
    }
}

impl fmt::Debug for Keysym {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.name() {
            Some(name) => write!(f, "Keysym({name})"),
            None => write!(f, "Keysym({:#x})", self.0),
        }
    }
}

/// Where the library reads its files, and what it is told once for all the keymaps of a context.
pub(crate) struct Context(NonNull<RawContext>);

impl Context {
    /// None when the library cannot start: no memory, or none of its folders.
    pub fn new() -> Option<Context> {
        xkb_context_new(CONTEXT_NO_ENVIRONMENT_NAMES).map(Context)
    }

    /// Has it write only its own failures on the standard error, not each fault of a text, which
    /// has as many as it likes.
    pub fn quiet(self) -> Context {
        xkb_context_set_log_level(self.raw(), LOG_CRITICAL);
        self
    }

    /// The folders where it looks for its files, in order.
    pub fn include_paths(&self) -> impl Iterator<Item = PathBuf> {
        (0..xkb_context_num_include_paths(self.raw())).filter_map(|index| {
            let path = xkb_context_include_path_get(self.raw(), index);
            // SAFETY: the context keeps the names of its folders as long as it lives.
            let path = unsafe { string(self, path) }?;
            path.to_str().ok().map(PathBuf::from)
        })
    }

    fn raw(&self) -> &RawContext {
        // SAFETY: the pointer came from `xkb_context_new`, and holds a reference until `drop`.
        unsafe { self.0.as_ref() }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: it gives back the one reference that `xkb_context_new` gave.
        unsafe { xkb_context_unref(self.0) }
    }
}

/// A keymap, compiled.
pub(crate) struct Keymap(NonNull<RawKeymap>);

impl Keymap {
    /// That of XKB's names. None when one is unknown, or holds a NUL.
    pub fn from_names(
        context: &Context,
        [rules, model, layout, variant, options]: [&str; 5],
    ) -> Option<Keymap> {
        let (rules, model) = (CString::new(rules).ok()?, CString::new(model).ok()?);
        let (layout, variant) = (CString::new(layout).ok()?, CString::new(variant).ok()?);
        let options = CString::new(options).ok()?;
        let names = RuleNames {
            rules: rules.as_ptr(),
            model: model.as_ptr(),
            layout: layout.as_ptr(),
            variant: variant.as_ptr(),
            options: options.as_ptr(),
        };
        // SAFETY: each name is a string that ends with a NUL, and lives through the call.
        unsafe { xkb_keymap_new_from_names(context.raw(), &names, COMPILE_NO_FLAGS) }.map(Keymap)
    }

    /// That of a text. None when XKB does not compile it.
    pub fn from_text(context: &Context, text: &[u8]) -> Option<Keymap> {
        // SAFETY: the library reads `text.len()` bytes there, and keeps none of them.
        unsafe {
            xkb_keymap_new_from_buffer(
                context.raw(),
                text.as_ptr().cast(),
                text.len(),
                FORMAT_TEXT_V1,
                COMPILE_NO_FLAGS,
            )
        }
        .map(Keymap)
    }

    /// It written out, as clients are given it. None when the library cannot.
    ///
    /// The library cuts a section's name past ASCII into bytes that are no text: they are replaced, as the
    /// name says nothing to who reads the keymap.
    pub fn text(&self) -> Option<String> {
        let written = NonNull::new(xkb_keymap_get_as_string(self.raw(), FORMAT_TEXT_V1))?;
        // SAFETY: the library gives a string that ends with a NUL, which is the caller's.
        let text = unsafe { CStr::from_ptr(written.as_ptr()) };
        let text = text.to_string_lossy().into_owned();
        // SAFETY: the library allocated it with `malloc` for its caller, who has read it.
        unsafe { free(written.as_ptr().cast()) };
        Some(text)
    }

    /// Every number between that of its first key and that of its last.
    pub fn keys(&self) -> impl Iterator<Item = Keycode> + use<> {
        let (first, last) = (
            xkb_keymap_min_keycode(self.raw()),
            xkb_keymap_max_keycode(self.raw()),
        );
        (first..=last).map(Keycode)
    }

    /// The name of `key`, four letters at most in a layout of XKB's; none for one that it does not
    /// have.
    pub fn key_name(&self, key: Keycode) -> Option<&CStr> {
        let name = xkb_keymap_key_get_name(self.raw(), key.0);
        // SAFETY: the keymap keeps the names of its keys as long as it lives.
        unsafe { string(self, name) }
    }

    /// How many groups it has.
    pub fn groups(&self) -> u32 {
        xkb_keymap_num_layouts(self.raw())
    }

    /// How many groups `key` has.
    pub fn groups_of(&self, key: Keycode) -> u32 {
        xkb_keymap_num_layouts_for_key(self.raw(), key.0)
    }

    /// How many levels `key` has in `group`.
    pub fn levels_of(&self, key: Keycode, group: u32) -> u32 {
        xkb_keymap_num_levels_for_key(self.raw(), key.0, group)
    }

    /// What `key` types at `level` of `group`.
    pub fn keysyms_at(&self, key: Keycode, group: u32, level: u32) -> &[Keysym] {
        let mut syms = std::ptr::null();
        let count = xkb_keymap_key_get_syms_by_level(self.raw(), key.0, group, level, &mut syms);
        match usize::try_from(count) {
            Ok(count) if count > 0 && !syms.is_null() => {
                // SAFETY: the library gives an array of `count` keysyms of the keymap's, which stay
                // as they are for as long as it lives.
                unsafe { std::slice::from_raw_parts(syms, count) }
            }
            _ => &[],
        }
    }

    fn raw(&self) -> &RawKeymap {
        // SAFETY: the pointer came from the library, and holds a reference until `drop`.
        unsafe { self.0.as_ref() }
    }
}

impl Clone for Keymap {
    fn clone(&self) -> Keymap {
        Keymap(xkb_keymap_ref(self.raw()))
    }
}

impl Drop for Keymap {
    fn drop(&mut self) {
        // SAFETY: each `Keymap` holds one reference, which it gives back once.
        unsafe { xkb_keymap_unref(self.0) }
    }
}

/// A key, as XKB numbers it: 8 higher than Linux does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Keycode(u32);

impl Keycode {
    /// The key of this number.
    pub const fn new(raw: u32) -> Keycode {
        Keycode(raw)
    }

    /// Its number.
    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// A part of a state, as `enum xkb_state_component` has them.
#[derive(Debug, Clone, Copy)]
#[repr(u32)]
pub(crate) enum Mods {
    Depressed = 1 << 0,
    Latched = 1 << 1,
    Locked = 1 << 2,
}

/// The group's parts, as [`Mods`].
#[derive(Debug, Clone, Copy)]
#[repr(u32)]
pub(crate) enum Group {
    Depressed = 1 << 4,
    Latched = 1 << 5,
    Locked = 1 << 6,
    Effective = 1 << 7,
}

/// The modifiers and the group that a keyboard's keys have put in effect. It keeps its keymap.
pub(crate) struct State(NonNull<RawState>);

impl State {
    /// One with no key held.
    ///
    /// # Panics
    ///
    /// When there is no memory left for it.
    pub fn new(keymap: &Keymap) -> State {
        State(xkb_state_new(keymap.raw()).expect("memory for a keyboard's state"))
    }

    /// Presses or releases `key`.
    pub fn press(&mut self, key: Keycode, pressed: bool) {
        // `XKB_KEY_UP` is 0, `XKB_KEY_DOWN` 1.
        xkb_state_update_key(self.raw(), key.0, c_uint::from(pressed));
    }

    /// Sets the modifiers and the group, as a client does from `wl_keyboard.modifiers`: each
    /// depressed, latched, then locked.
    pub fn set(&mut self, mods: [u32; 3], group: [u32; 3]) {
        let ([depressed, latched, locked], [over, once, group]) = (mods, group);
        xkb_state_update_mask(self.raw(), depressed, latched, locked, over, once, group);
    }

    /// The one keysym that `key` types; [`Keysym::NO_SYMBOL`] for none, or several.
    pub fn keysym_of(&self, key: Keycode) -> Keysym {
        xkb_state_key_get_one_sym(self.raw(), key.0)
    }

    /// A part of the modifiers in effect.
    pub fn mods(&self, part: Mods) -> u32 {
        xkb_state_serialize_mods(self.raw(), part as c_uint)
    }

    /// A part of the group in effect.
    pub fn group(&self, part: Group) -> u32 {
        xkb_state_serialize_layout(self.raw(), part as c_uint)
    }

    fn raw(&self) -> &RawState {
        // SAFETY: the pointer came from `xkb_state_new`, and holds the one reference until `drop`.
        unsafe { self.0.as_ref() }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        // SAFETY: it gives back the one reference that `xkb_state_new` gave.
        unsafe { xkb_state_unref(self.0) }
    }
}

/// The string at `at`; none for a null pointer.
///
/// # Safety
///
/// Any other pointer is to a string that ends with a NUL, and that stays as it is for as long as
/// `_owner` lives.
unsafe fn string<T>(_owner: &T, at: *const c_char) -> Option<&CStr> {
    // SAFETY: the caller promises it.
    (!at.is_null()).then(|| unsafe { CStr::from_ptr(at) })
}
