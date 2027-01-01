//! The structures and numbers of the kernel's `drm.h` and `drm_mode.h`, as much of them as Yuna calls.
//!
//! Written by hand, each under the kernel's own names. [`STRUCTURES`] and [`NUMBERS`] say them as data, which
//! `references/kms` compares with what C makes of the headers.

use rustix::ioctl::{Opcode, opcode};

/// A structure of the kernel's, as Yuna lays it out.
#[derive(Debug, Clone, Copy)]
pub struct Structure {
    /// The kernel's name, without `struct`.
    pub name: &'static str,
    /// How many bytes it takes.
    pub size: usize,
    /// Its fields, in order.
    pub fields: &'static [Field],
}

/// A field of a [`Structure`].
#[derive(Debug, Clone, Copy)]
pub struct Field {
    /// The kernel's name.
    pub name: &'static str,
    /// Where it begins, in bytes.
    pub offset: usize,
    /// How many bytes it takes.
    pub size: usize,
}

macro_rules! structures {
    ($($(#[$doc:meta])* $name:ident is $theirs:ident { $($field:ident: $type:ty,)* })*) => {
        $(
            $(#[$doc])*
            #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
            #[repr(C)]
            #[allow(missing_docs, reason = "the kernel's headers say what each field is")]
            pub struct $name {
                $(pub $field: $type,)*
            }
        )*

        /// Every structure of this module.
        pub const STRUCTURES: &[Structure] = &[$(Structure {
            name: stringify!($theirs),
            size: size_of::<$name>(),
            fields: &[$(Field {
                name: stringify!($field),
                offset: std::mem::offset_of!($name, $field),
                size: size_of::<$type>(),
            },)*],
        },)*];
    };
}

// An address is a `u64` here, as in the headers, but in `drm_version`, which has C's own pointers.
structures! {
    /// Which driver answers.
    Version is drm_version {
        version_major: i32,
        version_minor: i32,
        version_patchlevel: i32,
        name_len: usize,
        name: usize,
        date_len: usize,
        date: usize,
        desc_len: usize,
        desc: usize,
    }
    /// A capability of the driver's, asked.
    GetCap is drm_get_cap { capability: u64, value: u64, }
    /// A capability of the caller's, told.
    SetClientCap is drm_set_client_cap { capability: u64, value: u64, }
    /// A handle of a buffer, closed.
    GemClose is drm_gem_close { handle: u32, pad: u32, }
    /// A handle of a buffer, from its descriptor or the reverse.
    PrimeHandle is drm_prime_handle { handle: u32, flags: u32, fd: i32, }
    /// The header of an event.
    EventHeader is drm_event { r#type: u32, length: u32, }
    /// What a flip's event holds.
    EventVblank is drm_event_vblank {
        base: EventHeader,
        user_data: u64,
        tv_sec: u32,
        tv_usec: u32,
        sequence: u32,
        crtc_id: u32,
    }
    /// A mode: a size and when the monitor is given each line, which sets its rate.
    ModeInfo is drm_mode_modeinfo {
        clock: u32,
        hdisplay: u16,
        hsync_start: u16,
        hsync_end: u16,
        htotal: u16,
        hskew: u16,
        vdisplay: u16,
        vsync_start: u16,
        vsync_end: u16,
        vtotal: u16,
        vscan: u16,
        vrefresh: u32,
        flags: u32,
        r#type: u32,
        name: [u8; 32],
    }
    /// The device's CRTCs, connectors and encoders.
    CardResources is drm_mode_card_res {
        fb_id_ptr: u64,
        crtc_id_ptr: u64,
        connector_id_ptr: u64,
        encoder_id_ptr: u64,
        count_fbs: u32,
        count_crtcs: u32,
        count_connectors: u32,
        count_encoders: u32,
        min_width: u32,
        max_width: u32,
        min_height: u32,
        max_height: u32,
    }
    /// A connector, and the monitor plugged in it.
    GetConnector is drm_mode_get_connector {
        encoders_ptr: u64,
        modes_ptr: u64,
        props_ptr: u64,
        prop_values_ptr: u64,
        count_modes: u32,
        count_props: u32,
        count_encoders: u32,
        encoder_id: u32,
        connector_id: u32,
        connector_type: u32,
        connector_type_id: u32,
        connection: u32,
        mm_width: u32,
        mm_height: u32,
        subpixel: u32,
        pad: u32,
    }
    /// An encoder: which CRTCs can drive a connector.
    GetEncoder is drm_mode_get_encoder {
        encoder_id: u32,
        encoder_type: u32,
        crtc_id: u32,
        possible_crtcs: u32,
        possible_clones: u32,
    }
    /// The device's planes.
    PlaneResources is drm_mode_get_plane_res { plane_id_ptr: u64, count_planes: u32, }
    /// A plane.
    GetPlane is drm_mode_get_plane {
        plane_id: u32,
        crtc_id: u32,
        fb_id: u32,
        possible_crtcs: u32,
        gamma_size: u32,
        count_format_types: u32,
        format_type_ptr: u64,
    }
    /// An object's properties, and the value of each.
    ObjectProperties is drm_mode_obj_get_properties {
        props_ptr: u64,
        prop_values_ptr: u64,
        count_props: u32,
        obj_id: u32,
        obj_type: u32,
    }
    /// A property: its name, and the values it may have.
    GetProperty is drm_mode_get_property {
        values_ptr: u64,
        enum_blob_ptr: u64,
        prop_id: u32,
        flags: u32,
        name: [u8; 32],
        count_values: u32,
        count_enum_blobs: u32,
    }
    /// A value that a property may have, by its name.
    PropertyEnum is drm_mode_property_enum { value: u64, name: [u8; 32], }
    /// The bytes that a property points to.
    GetBlob is drm_mode_get_blob { blob_id: u32, length: u32, data: u64, }
    /// Bytes given to the kernel for a property to point to.
    CreateBlob is drm_mode_create_blob { data: u64, length: u32, blob_id: u32, }
    /// Bytes given to the kernel, let go.
    DestroyBlob is drm_mode_destroy_blob { blob_id: u32, }
    /// A framebuffer: a picture's buffers, as a plane shows them.
    FramebufferCommand is drm_mode_fb_cmd2 {
        fb_id: u32,
        width: u32,
        height: u32,
        pixel_format: u32,
        flags: u32,
        handles: [u32; 4],
        pitches: [u32; 4],
        offsets: [u32; 4],
        modifier: [u64; 4],
    }
    /// A framebuffer, let go; a plane that shows it keeps it.
    CloseFramebuffer is drm_mode_closefb { fb_id: u32, pad: u32, }
    /// A change of the display, whole.
    Atomic is drm_mode_atomic {
        flags: u32,
        count_objs: u32,
        objs_ptr: u64,
        count_props_ptr: u64,
        props_ptr: u64,
        prop_values_ptr: u64,
        reserved: u64,
        user_data: u64,
    }
}

/// What one of the kernel's calls takes.
pub(crate) trait Argument: Copy {
    /// The call's number.
    const OPCODE: Opcode;
}

macro_rules! numbers {
    (
        calls { $($argument:ident: $call:ident = $way:ident($number:literal),)* }
        constants { $($(#[$doc:meta])* $constant:ident: $type:ty = $value:expr,)* }
    ) => {
        $(impl Argument for $argument {
            const OPCODE: Opcode = opcode::$way::<$argument>(b'd', $number);
        })*
        $($(#[$doc])* pub const $constant: $type = $value;)*

        /// Every number of this module, by the kernel's name: its calls, then the rest.
        pub const NUMBERS: &[(&str, u64)] = &[
            $((stringify!($call), <$argument as Argument>::OPCODE as u64),)*
            $((stringify!($constant), $constant as u64),)*
        ];
    };
}

numbers! {
    calls {
        Version: DRM_IOCTL_VERSION = read_write(0x00),
        GemClose: DRM_IOCTL_GEM_CLOSE = write(0x09),
        GetCap: DRM_IOCTL_GET_CAP = read_write(0x0c),
        SetClientCap: DRM_IOCTL_SET_CLIENT_CAP = write(0x0d),
        PrimeHandle: DRM_IOCTL_PRIME_FD_TO_HANDLE = read_write(0x2e),
        CardResources: DRM_IOCTL_MODE_GETRESOURCES = read_write(0xa0),
        GetEncoder: DRM_IOCTL_MODE_GETENCODER = read_write(0xa6),
        GetConnector: DRM_IOCTL_MODE_GETCONNECTOR = read_write(0xa7),
        GetProperty: DRM_IOCTL_MODE_GETPROPERTY = read_write(0xaa),
        GetBlob: DRM_IOCTL_MODE_GETPROPBLOB = read_write(0xac),
        PlaneResources: DRM_IOCTL_MODE_GETPLANERESOURCES = read_write(0xb5),
        GetPlane: DRM_IOCTL_MODE_GETPLANE = read_write(0xb6),
        FramebufferCommand: DRM_IOCTL_MODE_ADDFB2 = read_write(0xb8),
        ObjectProperties: DRM_IOCTL_MODE_OBJ_GETPROPERTIES = read_write(0xb9),
        Atomic: DRM_IOCTL_MODE_ATOMIC = read_write(0xbc),
        CreateBlob: DRM_IOCTL_MODE_CREATEPROPBLOB = read_write(0xbd),
        DestroyBlob: DRM_IOCTL_MODE_DESTROYPROPBLOB = read_write(0xbe),
        CloseFramebuffer: DRM_IOCTL_MODE_CLOSEFB = read_write(0xd0),
    }
    constants {
        /// Has a file give up the display, if it has it: a call without an argument.
        DRM_IOCTL_DROP_MASTER: Opcode = opcode::none(b'd', 0x1f),
        /// Whether [`FramebufferCommand`] takes modifiers.
        DRM_CAP_ADDFB2_MODIFIERS: u64 = 0x10,
        /// Asks for the atomic calls, and for every plane with them.
        DRM_CLIENT_CAP_ATOMIC: u64 = 3,
        /// Asks for the property of a plane that is its chain of colour operations.
        DRM_CLIENT_CAP_PLANE_COLOR_PIPELINE: u64 = 7,
        /// A flip is done.
        DRM_EVENT_FLIP_COMPLETE: u32 = 2,
        /// The mode that the monitor prefers, in `type`.
        DRM_MODE_TYPE_PREFERRED: u32 = 1 << 3,
        /// Each refresh shows one line in two, in `flags`.
        DRM_MODE_FLAG_INTERLACE: u32 = 1 << 4,
        /// Each line is shown twice, in `flags`.
        DRM_MODE_FLAG_DBLSCAN: u32 = 1 << 5,
        /// A property that no request may set.
        DRM_MODE_PROP_IMMUTABLE: u32 = 1 << 2,
        /// A property whose values have names.
        DRM_MODE_PROP_ENUM: u32 = 1 << 3,
        /// A property whose bits have names.
        DRM_MODE_PROP_BITMASK: u32 = 1 << 5,
        /// An object that is a CRTC.
        DRM_MODE_OBJECT_CRTC: u32 = 0xcccc_cccc,
        /// An object that is a connector.
        DRM_MODE_OBJECT_CONNECTOR: u32 = 0xc0c0_c0c0,
        /// An object that is a plane.
        DRM_MODE_OBJECT_PLANE: u32 = 0xeeee_eeee,
        /// The framebuffer's `modifier` counts.
        DRM_MODE_FB_MODIFIERS: u32 = 1 << 1,
        /// Tells the flip once it is done.
        DRM_MODE_PAGE_FLIP_EVENT: u32 = 0x01,
        /// Only says whether the change would be taken.
        DRM_MODE_ATOMIC_TEST_ONLY: u32 = 0x0100,
        /// Returns before the change shows.
        DRM_MODE_ATOMIC_NONBLOCK: u32 = 0x0200,
        /// The screens may go dark for a while.
        DRM_MODE_ATOMIC_ALLOW_MODESET: u32 = 0x0400,
    }
}

impl ModeInfo {
    /// The size of its pictures, in pixels.
    pub fn size(&self) -> (u16, u16) {
        (self.hdisplay, self.vdisplay)
    }

    /// The same bytes as the kernel reads, for the blob that a CRTC's `MODE_ID` points to.
    pub fn to_bytes(&self) -> [u8; size_of::<ModeInfo>()] {
        let mut bytes = [0; size_of::<ModeInfo>()];
        let mut at = 0;
        let mut put = |field: &[u8]| {
            bytes[at..at + field.len()].copy_from_slice(field);
            at += field.len();
        };
        put(&self.clock.to_ne_bytes());
        for short in [
            self.hdisplay,
            self.hsync_start,
            self.hsync_end,
            self.htotal,
            self.hskew,
            self.vdisplay,
            self.vsync_start,
            self.vsync_end,
            self.vtotal,
            self.vscan,
        ] {
            put(&short.to_ne_bytes());
        }
        for long in [self.vrefresh, self.flags, self.r#type] {
            put(&long.to_ne_bytes());
        }
        put(&self.name);
        bytes
    }

    /// The mode of such bytes; none for bytes of another length.
    pub(crate) fn from_bytes(bytes: &[u8]) -> Option<ModeInfo> {
        fn first<const N: usize>(rest: &mut &[u8]) -> Option<[u8; N]> {
            let (field, after) = rest.split_first_chunk()?;
            *rest = after;
            Some(*field)
        }
        let long = |rest: &mut &[u8]| first(rest).map(u32::from_ne_bytes);
        let short = |rest: &mut &[u8]| first(rest).map(u16::from_ne_bytes);
        let mut rest = bytes;
        let mode = ModeInfo {
            clock: long(&mut rest)?,
            hdisplay: short(&mut rest)?,
            hsync_start: short(&mut rest)?,
            hsync_end: short(&mut rest)?,
            htotal: short(&mut rest)?,
            hskew: short(&mut rest)?,
            vdisplay: short(&mut rest)?,
            vsync_start: short(&mut rest)?,
            vsync_end: short(&mut rest)?,
            vtotal: short(&mut rest)?,
            vscan: short(&mut rest)?,
            vrefresh: long(&mut rest)?,
            flags: long(&mut rest)?,
            r#type: long(&mut rest)?,
            name: first(&mut rest)?,
        };
        rest.is_empty().then_some(mode)
    }

    /// How many times a second it refreshes, in millihertz, from its clock: `vrefresh` is rounded to whole
    /// hertz. None for a mode whose numbers give no rate.
    pub fn refresh_millihertz(&self) -> Option<u32> {
        let has = |flag| self.flags & flag != 0;
        let mut pixels = u64::from(self.htotal) * u64::from(self.vtotal);
        if has(DRM_MODE_FLAG_DBLSCAN) {
            pixels *= 2;
        }
        pixels *= u64::from(self.vscan.max(1));
        // The clock is in kilohertz.
        let mut per_second = u64::from(self.clock) * 1_000_000;
        if has(DRM_MODE_FLAG_INTERLACE) {
            per_second *= 2;
        }
        let rate = (per_second + pixels / 2).checked_div(pixels)?;
        u32::try_from(rate).ok().filter(|rate| *rate > 0)
    }

    /// Whether the monitor prefers it.
    pub fn is_preferred(&self) -> bool {
        self.r#type & DRM_MODE_TYPE_PREFERRED != 0
    }
}

/// The text of a name that the kernel ends with a zero, if it does; what is not UTF-8 is replaced.
pub(crate) fn text(name: &[u8]) -> String {
    let end = name.iter().position(|byte| *byte == 0);
    String::from_utf8_lossy(&name[..end.unwrap_or(name.len())]).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 3840 × 2160 at 240 Hz, as a monitor of that kind tells it.
    fn fast() -> ModeInfo {
        ModeInfo {
            clock: 2_333_250,
            hdisplay: 3840,
            hsync_start: 3888,
            hsync_end: 3920,
            htotal: 4000,
            vdisplay: 2160,
            vsync_start: 2163,
            vsync_end: 2168,
            vtotal: 2431,
            vrefresh: 240,
            r#type: DRM_MODE_TYPE_PREFERRED,
            ..ModeInfo::default()
        }
    }

    #[test]
    fn a_modes_rate_comes_from_its_clock() {
        assert_eq!(fast().refresh_millihertz(), Some(239_948));
        // 1080i: 30 whole pictures, 60 refreshes.
        let television = ModeInfo {
            clock: 74_176,
            htotal: 2200,
            vtotal: 1125,
            flags: DRM_MODE_FLAG_INTERLACE,
            ..ModeInfo::default()
        };
        assert_eq!(television.refresh_millihertz(), Some(59_940));
        let doubled = ModeInfo {
            clock: 12_587,
            htotal: 400,
            vtotal: 262,
            flags: DRM_MODE_FLAG_DBLSCAN,
            ..ModeInfo::default()
        };
        assert_eq!(doubled.refresh_millihertz(), Some(60_052));
        assert_eq!(ModeInfo::default().refresh_millihertz(), None);
    }

    /// Each field holds another number, and each byte of one: exchanged, they would be seen.
    #[test]
    fn a_modes_bytes_lie_where_the_kernel_reads_them() {
        let mode = ModeInfo {
            clock: 0x0102_0304,
            hdisplay: 0x1121,
            hsync_start: 0x1222,
            hsync_end: 0x1323,
            htotal: 0x1424,
            hskew: 0x1525,
            vdisplay: 0x1626,
            vsync_start: 0x1727,
            vsync_end: 0x1828,
            vtotal: 0x1929,
            vscan: 0x1a2a,
            vrefresh: 0x2b3b_4b5b,
            flags: 0x2c3c_4c5c,
            r#type: 0x2d3d_4d5d,
            name: std::array::from_fn(|at| at as u8 + 0x40),
        };
        let long = |value: u32| value.to_ne_bytes().to_vec();
        let short = |value: u16| value.to_ne_bytes().to_vec();
        let wanted = [
            ("clock", long(mode.clock)),
            ("hdisplay", short(mode.hdisplay)),
            ("hsync_start", short(mode.hsync_start)),
            ("hsync_end", short(mode.hsync_end)),
            ("htotal", short(mode.htotal)),
            ("hskew", short(mode.hskew)),
            ("vdisplay", short(mode.vdisplay)),
            ("vsync_start", short(mode.vsync_start)),
            ("vsync_end", short(mode.vsync_end)),
            ("vtotal", short(mode.vtotal)),
            ("vscan", short(mode.vscan)),
            ("vrefresh", long(mode.vrefresh)),
            ("flags", long(mode.flags)),
            ("r#type", long(mode.r#type)),
            ("name", mode.name.to_vec()),
        ];
        let bytes = mode.to_bytes();
        let theirs = STRUCTURES
            .iter()
            .find(|structure| structure.name == "drm_mode_modeinfo")
            .expect("it is listed");
        assert_eq!(theirs.fields.len(), wanted.len());
        for (field, (name, value)) in theirs.fields.iter().zip(wanted) {
            assert_eq!(field.name, name);
            assert_eq!(bytes[field.offset..][..field.size], value, "{name}");
        }
        assert_eq!(ModeInfo::from_bytes(&bytes), Some(mode));
        assert_eq!(ModeInfo::from_bytes(&bytes[1..]), None);
        assert_eq!(ModeInfo::from_bytes(&[&bytes[..], &[0]].concat()), None);
    }
}
