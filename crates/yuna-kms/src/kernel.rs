//! What Yuna asks of the kernel's display, in types of its own: [`Kernel`].
//!
//! # The kernel's objects
//!
//! - A *connector* is a socket of the card, and the monitor plugged in it.
//! - A *CRTC* gives one monitor its pictures, at a mode: a card drives as many monitors at once as it has of
//!   them. An *encoder* only says which of them can drive a connector.
//! - A *plane* is what a CRTC reads a picture from: its primary one, a cursor's, others.
//! - A *framebuffer* is a picture in memory, as a plane shows it.
//! - A *property* is a setting of one of the first three, by a name that all drivers share; a *blob* is the
//!   bytes that some of them point to.

use std::os::fd::BorrowedFd;
use std::time::Duration;

use rustix::io::Result;

use crate::uapi::{
    DRM_MODE_OBJECT_CONNECTOR, DRM_MODE_OBJECT_CRTC, DRM_MODE_OBJECT_PLANE,
    DRM_MODE_PROP_IMMUTABLE, ModeInfo,
};

macro_rules! ids {
    ($($(#[$doc:meta])* $name:ident,)*) => {
        $($(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub u32);)*
    };
}

ids! {
    /// A connector, by the kernel's number.
    ConnectorId,
    /// A CRTC, by the kernel's number.
    CrtcId,
    /// An encoder, by the kernel's number.
    EncoderId,
    /// A plane, by the kernel's number.
    PlaneId,
    /// A property, by the kernel's number: the same one for every object that has it.
    PropertyId,
    /// A blob, by the kernel's number.
    BlobId,
    /// A framebuffer, by the kernel's number.
    FramebufferId,
    /// A buffer that the display's file holds: one for a buffer, however many times it is imported.
    BufferHandle,
}

/// An object that has properties.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Object {
    /// A connector.
    Connector(ConnectorId),
    /// A CRTC.
    Crtc(CrtcId),
    /// A plane.
    Plane(PlaneId),
}

impl Object {
    /// Its number, one object's alone whatever its kind.
    pub fn id(self) -> u32 {
        match self {
            Object::Connector(ConnectorId(id))
            | Object::Crtc(CrtcId(id))
            | Object::Plane(PlaneId(id)) => id,
        }
    }

    /// Its kind, by the kernel's number.
    pub(crate) fn kind(self) -> u32 {
        match self {
            Object::Connector(_) => DRM_MODE_OBJECT_CONNECTOR,
            Object::Crtc(_) => DRM_MODE_OBJECT_CRTC,
            Object::Plane(_) => DRM_MODE_OBJECT_PLANE,
        }
    }
}

/// What a device has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resources {
    /// Its CRTCs, in the order that [`Crtcs`] counts them.
    pub crtcs: Vec<CrtcId>,
    /// Its connectors: a monitor's hub may add and remove some.
    pub connectors: Vec<ConnectorId>,
    /// The widest and the highest framebuffer that it takes, in pixels.
    pub largest: (u32, u32),
}

/// Some of a device's CRTCs, a bit each, in the order of [`Resources::crtcs`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crtcs(pub u32);

impl Crtcs {
    /// Whether the CRTC at `index` of [`Resources::crtcs`] is one of them.
    pub fn has(self, index: usize) -> bool {
        u32::try_from(index).is_ok_and(|index| self.0.checked_shr(index).unwrap_or(0) & 1 != 0)
    }
}

/// Whether a monitor is plugged in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connection {
    /// One is.
    Connected,
    /// None is.
    Disconnected,
    /// The driver cannot tell.
    Unknown,
}

/// A connector, as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connector {
    /// Its name, one connector's alone on a device: `DP-1`.
    pub name: String,
    /// Whether a monitor is plugged in.
    pub connection: Connection,
    /// The modes of its monitor, the driver's own order.
    pub modes: Vec<ModeInfo>,
    /// Its monitor's size in millimetres; zeros when it tells none.
    pub millimetres: (u32, u32),
    /// The encoders that can drive it.
    pub encoders: Vec<EncoderId>,
}

/// A plane, but for its properties.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plane {
    /// The CRTCs that can show it.
    pub crtcs: Crtcs,
    /// The formats it takes, by their four characters, without a word of their modifiers.
    pub formats: Vec<u32>,
}

/// A property, as the driver declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    /// Its name, the same whatever the driver: `CRTC_ID`.
    pub name: String,
    /// The kernel's `DRM_MODE_PROP_` flags.
    pub flags: u32,
    /// For a range, its least and its greatest value; for a list, its values; for a bitmask, the places of its
    /// bits, not what they are worth, which `names` gives.
    pub values: Vec<u64>,
    /// For one whose values have names, each name with the value to set; a bitmask's are its bits, to be joined.
    pub names: Vec<(String, u64)>,
}

impl Property {
    /// Whether only the driver sets it.
    pub fn is_immutable(&self) -> bool {
        self.flags & DRM_MODE_PROP_IMMUTABLE != 0
    }

    /// The value named `name`.
    pub fn value(&self, name: &str) -> Option<u64> {
        let found = self.names.iter().find(|(theirs, _)| theirs == name);
        found.map(|(_, value)| *value)
    }
}

/// One of the buffers that a [`Framebuffer`] is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaneLayout {
    /// The buffer.
    pub buffer: BufferHandle,
    /// How many bytes from a row to the next.
    pub pitch: u32,
    /// Where its first row begins, in bytes.
    pub offset: u32,
}

/// A picture in memory, to be shown by a plane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Framebuffer {
    /// Its width and height, in pixels.
    pub size: (u32, u32),
    /// Its format, by its four characters.
    pub format: u32,
    /// How its pixels lie, all its buffers alike; none when only the driver knows.
    pub modifier: Option<u64>,
    /// Its buffers, one to four.
    pub layouts: Vec<PlaneLayout>,
}

/// A change of the display: properties set together, all or none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Request {
    /// The object's number, the property's and the value, ordered by the first two.
    settings: Vec<(u32, PropertyId, u64)>,
}

impl Request {
    /// One that sets nothing.
    pub fn new() -> Request {
        Request::default()
    }

    /// Sets `property` of `object`. Set twice, the last counts.
    pub fn set(&mut self, object: Object, property: PropertyId, value: u64) {
        let key = (object.id(), property);
        match self
            .settings
            .binary_search_by_key(&key, |(object, property, _)| (*object, *property))
        {
            Ok(at) => self.settings[at].2 = value,
            Err(at) => self.settings.insert(at, (key.0, property, value)),
        }
    }

    /// What it sets: an object's number, a property, its value, ordered by object.
    pub fn settings(&self) -> &[(u32, PropertyId, u64)] {
        &self.settings
    }
}

/// What to do with a [`Request`].
///
/// Neither waits for the flip, but both may block: on older commits that the kernel still finishes, for seconds
/// when its driver is stuck.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Commit {
    /// Say whether it would be taken. Nothing changes. [`Commit::Show`] may still refuse what passes: by `EBUSY`, for
    /// want of memory, or for a token that no flip would give back.
    Test {
        /// As [`Commit::Show`] has it.
        may_go_dark: bool,
    },
    /// Show it at the next refresh of each CRTC that it changes: by its own properties, or by those of a plane or a
    /// connector attached to it.
    Show {
        /// Given back by a [`Event::Flipped`] of each CRTC that it changes, one that it turns off included. The
        /// kernel then refuses, by `EINVAL`, a request that changes no CRTC, and one that changes a CRTC which is
        /// off and stays so. Without a token, it takes both, and tells nothing once done: the next commit of the
        /// same planes and connectors may find it under way, and has only to be tried again.
        token: Option<u64>,
        /// Whether the screens may go dark for a while, as a change of mode asks. Without it, a request that
        /// needs it is refused by `EINVAL`.
        may_go_dark: bool,
    },
    /// Show it, the screens going dark for it if it asks so, and return once they do: a second and more, most often.
    /// Older commits are waited for first, never `EBUSY`. A played kernel, whose time it cannot move, returns at once.
    Settle,
}

/// What the kernel tells of a display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A CRTC shows what it was given.
    Flipped {
        /// The CRTC.
        crtc: CrtcId,
        /// The token of the commit.
        token: u64,
        /// The CRTC's refresh that shows it first. It counts round past 32 bits.
        refresh: u32,
        /// When that refresh began, on the monotonic clock, to the microsecond below.
        at: Duration,
    },
}

/// The kernel's calls on one display device.
///
/// Each fails with the kernel's own error. Two tell more than a fault: `EACCES`, the display is another
/// program's for now, and `EBUSY`, an older commit of the same objects is not done yet, most often a CRTC's last
/// frame. Three may be Yuna's own: `EAGAIN`, the kernel never settled, asked as often as is sensible; `E2BIG`, an
/// array longer than the kernel counts; `EINVAL`, a framebuffer of more than four buffers.
pub trait Kernel {
    /// The file to watch: readable when [`Kernel::events`] has some. None for one that is played.
    fn file(&self) -> Option<BorrowedFd<'_>>;

    /// When it will have events, on the monotonic clock: what a played one foresees. None from a real one, whose file
    /// says it once they are there.
    fn next_event(&self) -> Option<Duration> {
        None
    }

    /// The driver's name: `amdgpu`.
    fn driver(&self) -> Result<String>;

    /// Asks for the atomic calls, and that every plane be told, with its chain of colour operations where the kernel has
    /// them: `EOPNOTSUPP` from a driver without the atomic calls. To be
    /// called before any other: [`Kernel::planes`] and [`Kernel::properties`] tell less without it, and
    /// [`Kernel::commit`] is refused. A virtual machine's card whose cursor has a hot spot still hides its
    /// cursor's plane.
    fn ask_for_atomic(&self) -> Result<()>;

    /// Whether a framebuffer may say its modifier.
    fn takes_modifiers(&self) -> Result<bool>;

    /// What the device has.
    fn resources(&self) -> Result<Resources>;

    /// Connector `id`, as the kernel last saw it, or with `probe` as its monitor answers now, which may take
    /// a tenth of a second. While the display is another program's, the kernel does not ask the monitor, and
    /// says nothing of it: the answer is as without `probe`. `ENOENT` for one that left.
    fn connector(&self, id: ConnectorId, probe: bool) -> Result<Connector>;

    /// The CRTCs that can drive encoder `id`.
    fn encoder(&self, id: EncoderId) -> Result<Crtcs>;

    /// The device's planes.
    fn planes(&self) -> Result<Vec<PlaneId>>;

    /// Plane `id`.
    fn plane(&self, id: PlaneId) -> Result<Plane>;

    /// The properties of `object`, each with its value now.
    fn properties(&self, object: Object) -> Result<Vec<(PropertyId, u64)>>;

    /// What property `id` is.
    fn property(&self, id: PropertyId) -> Result<Property>;

    /// The bytes of blob `id`.
    fn blob(&self, id: BlobId) -> Result<Vec<u8>>;

    /// Gives the kernel `bytes`, one at least, for a property to point to. It keeps them until
    /// [`Kernel::destroy_blob`], and as long as a property points to them.
    fn create_blob(&self, bytes: &[u8]) -> Result<BlobId>;

    /// Lets go of a blob of this file's.
    fn destroy_blob(&self, id: BlobId) -> Result<()>;

    /// The display's handle of the buffer that `descriptor` names, another device's or its own.
    fn import(&self, descriptor: BorrowedFd<'_>) -> Result<BufferHandle>;

    /// Closes a handle. A framebuffer made of its buffer keeps the buffer.
    fn close_buffer(&self, buffer: BufferHandle) -> Result<()>;

    /// Makes a framebuffer.
    fn add_framebuffer(&self, framebuffer: &Framebuffer) -> Result<FramebufferId>;

    /// Lets go of a framebuffer. A plane that shows it goes on.
    fn close_framebuffer(&self, id: FramebufferId) -> Result<()>;

    /// Does `commit` with `request`.
    fn commit(&self, request: &Request, commit: Commit) -> Result<()>;

    /// The events come since the last call, oldest first; none when there are none. Never waits. What comes
    /// without end is left for the next call, [`Kernel::file`] still readable.
    fn events(&self) -> Result<Vec<Event>>;
}

/// The name of a connector of the kernel's `kind`, the `number`th of that kind: `DP-1`.
pub fn connector_name(kind: u32, number: u32) -> String {
    const KINDS: [&str; 21] = [
        "Unknown",
        "VGA",
        "DVI-I",
        "DVI-D",
        "DVI-A",
        "Composite",
        "SVIDEO",
        "LVDS",
        "Component",
        "DIN",
        "DP",
        "HDMI-A",
        "HDMI-B",
        "TV",
        "eDP",
        "Virtual",
        "DSI",
        "DPI",
        "Writeback",
        "SPI",
        "USB",
    ];
    let known = usize::try_from(kind).ok().and_then(|kind| KINDS.get(kind));
    format!("{}-{number}", known.unwrap_or(&KINDS[0]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_holds_each_property_once_grouped_by_object() {
        let plane = Object::Plane(PlaneId(40));
        let crtc = Object::Crtc(CrtcId(7));
        let mut request = Request::new();
        request.set(plane, PropertyId(3), 1);
        request.set(crtc, PropertyId(9), 2);
        request.set(plane, PropertyId(1), 3);
        request.set(plane, PropertyId(3), 4);
        let all = [
            (7, PropertyId(9), 2),
            (40, PropertyId(1), 3),
            (40, PropertyId(3), 4),
        ];
        assert_eq!(request.settings(), all);
    }

    #[test]
    fn crtcs_are_counted_by_their_place() {
        let some = Crtcs(0b101);
        assert!(some.has(0) && !some.has(1) && some.has(2));
        assert!(!some.has(32) && !some.has(usize::MAX));
    }

    #[test]
    fn a_connector_of_a_kind_not_known_yet_has_a_name() {
        assert_eq!(connector_name(10, 1), "DP-1");
        assert_eq!(connector_name(21, 2), "Unknown-2");
    }
}
