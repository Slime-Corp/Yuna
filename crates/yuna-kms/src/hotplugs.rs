//! What tells that a monitor was plugged in or out: udev's events, by libudev, which libinput needs anyway.

#![expect(
    unsafe_code,
    reason = "libudev is a C library: its calls that take and give pointers"
)]

use std::ffi::{CStr, c_char, c_int, c_void};
use std::fmt;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::ptr::NonNull;

use rustix::io::Errno;
use yuna_output::Refused;

use crate::library::{Function, library};

/// How many events are read at once: more wait for the next time, as a flood must not hold the loop.
const EVENTS_AT_ONCE: usize = 100;

/// `struct udev`, `struct udev_monitor` and `struct udev_device`, which Yuna only points to.
type Context = c_void;
type Monitor = c_void;
type Device = c_void;

/// The functions below, for `references/kms` to compare with the header's.
pub const UDEV_FUNCTIONS: &[Function] = Udev::FUNCTIONS;

library! {
    /// What Yuna calls of libudev.
    struct Udev = "libudev.so.1" {
        new: "udev_new" = unsafe extern "C" fn() -> *mut Context,
        unref: "udev_unref" = unsafe extern "C" fn(*mut Context) -> *mut Context,
        monitor: "udev_monitor_new_from_netlink" = unsafe extern "C" fn(*mut Context, *const c_char) -> *mut Monitor,
        monitor_unref: "udev_monitor_unref" = unsafe extern "C" fn(*mut Monitor) -> *mut Monitor,
        filter: "udev_monitor_filter_add_match_subsystem_devtype" = unsafe extern "C" fn(*mut Monitor, *const c_char, *const c_char) -> c_int,
        listen: "udev_monitor_enable_receiving" = unsafe extern "C" fn(*mut Monitor) -> c_int,
        file: "udev_monitor_get_fd" = unsafe extern "C" fn(*mut Monitor) -> c_int,
        receive: "udev_monitor_receive_device" = unsafe extern "C" fn(*mut Monitor) -> *mut Device,
        device_unref: "udev_device_unref" = unsafe extern "C" fn(*mut Device) -> *mut Device,
        number: "udev_device_get_devnum" = unsafe extern "C" fn(*mut Device) -> u64,
        property: "udev_device_get_property_value" = unsafe extern "C" fn(*mut Device, *const c_char) -> *const c_char,
    }
}

/// What tells that a card's connectors changed.
pub trait Hotplugs: fmt::Debug {
    /// The file that is readable when there is something to read.
    fn file(&self) -> BorrowedFd<'_>;

    /// Reads what there is, and says whether the connectors changed.
    fn have_come(&mut self) -> bool;
}

/// Those that udev tells of one card.
pub struct UdevHotplugs {
    udev: Udev,
    context: NonNull<Context>,
    monitor: NonNull<Monitor>,
    /// A copy of the monitor's file, which the library keeps.
    file: OwnedFd,
    /// The number of the card's display device.
    card: u64,
}

impl fmt::Debug for UdevHotplugs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut f = f.debug_struct("UdevHotplugs");
        f.field("card", &self.card).finish_non_exhaustive()
    }
}

impl UdevHotplugs {
    /// Those of the card whose display device is `display`. What changed before this call is not told: the monitors are to
    /// be looked at after it. Where no `udevd` runs, nothing ever comes, and nothing says so.
    pub fn of(display: BorrowedFd<'_>) -> Result<UdevHotplugs, Refused> {
        let refused = || Refused("udev does not tell of the monitors plugged in".to_owned());
        let card = rustix::fs::fstat(display).map_err(|_| refused())?.st_rdev;
        let udev = Udev::load()?;
        // SAFETY: it takes nothing.
        let context = NonNull::new(unsafe { (udev.new)() }).ok_or_else(refused)?;
        // SAFETY: the context is alive, the name ends with a zero.
        let monitor = unsafe { (udev.monitor)(context.as_ptr(), c"udev".as_ptr()) };
        let Some(monitor) = NonNull::new(monitor) else {
            // SAFETY: it is the one reference, given back once.
            unsafe { (udev.unref)(context.as_ptr()) };
            return Err(refused());
        };
        // SAFETY: the monitor is alive, the name ends with a zero, and no kind of device is asked. The file is the
        // monitor's, which outlives the borrow: it is copied at once.
        let file = unsafe {
            let listens = (udev.filter)(monitor.as_ptr(), c"drm".as_ptr(), std::ptr::null()) >= 0
                && (udev.listen)(monitor.as_ptr()) >= 0;
            let file = (udev.file)(monitor.as_ptr());
            (listens && file >= 0).then(|| BorrowedFd::borrow_raw(file).try_clone_to_owned())
        };
        let Some(Ok(file)) = file else {
            // SAFETY: each is the one reference, given back once, the monitor before its context.
            unsafe {
                (udev.monitor_unref)(monitor.as_ptr());
                (udev.unref)(context.as_ptr());
            }
            return Err(refused());
        };
        Ok(UdevHotplugs {
            udev,
            context,
            monitor,
            file,
            card,
        })
    }
}

impl Drop for UdevHotplugs {
    fn drop(&mut self) {
        // SAFETY: each is the one reference, given back once, the monitor before its context.
        unsafe {
            (self.udev.monitor_unref)(self.monitor.as_ptr());
            (self.udev.unref)(self.context.as_ptr());
        }
    }
}

impl Hotplugs for UdevHotplugs {
    fn file(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }

    fn have_come(&mut self) -> bool {
        let mut has_changed = false;
        for _ in 0..EVENTS_AT_ONCE {
            // SAFETY: the monitor is alive, and its file never waits.
            let device = unsafe { (self.udev.receive)(self.monitor.as_ptr()) };
            if device.is_null() {
                // Nothing more, or events that were lost, more than the kernel keeps: one of them may have been ours.
                let why = std::io::Error::last_os_error().raw_os_error();
                has_changed |= why == Some(Errno::NOBUFS.raw_os_error());
                break;
            }
            // SAFETY: the device is alive until it is given back, below, and the name ends with a zero. The value, if any,
            // is a text of the device's.
            let is_ours = unsafe {
                let value = (self.udev.property)(device, c"HOTPLUG".as_ptr());
                let is_hotplug = !value.is_null() && CStr::from_ptr(value) == c"1";
                is_hotplug && (self.udev.number)(device) == self.card
            };
            has_changed |= is_ours;
            // SAFETY: it is the one reference, given back once.
            unsafe { (self.udev.device_unref)(device) };
        }
        has_changed
    }
}
