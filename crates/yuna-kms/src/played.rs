//! The kernel's side of a display, played for the tests: [`PlayedKernel`], as its [`Player`] says.
//!
//! It answers as the kernel does, read at 7.4 in its `drm_atomic.c`, `drm_atomic_uapi.c` and `drm_atomic_helper.c`: what is
//! refused, by which error, when a CRTC is busy, which commits tell a flip. Where drivers differ, it is as strict as the
//! strictest: a CRTC that is on has a picture over the whole of its primary plane, as amdgpu asks, and nothing is
//! scaled, as VKMS asks. `crates/yuna-kms/tests/calls.rs` runs the same steps on it and, in the test machine, on VKMS.
//!
//! It has no timer, thread or clock: the time is the one that the function it is made with gives, and
//! [`Kernel::next_event`] says when it will have something to tell. No shipped program runs on it.

use std::cell::{RefCell, RefMut};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::os::fd::BorrowedFd;
use std::rc::Rc;
use std::time::Duration;

use rustix::io::{Errno, Result};

use yuna_output::Refused;

use crate::display::{Buffer, Buffers};
use crate::kernel::{
    BlobId, BufferHandle, Commit, Connection, Connector, ConnectorId, CrtcId, Crtcs, EncoderId,
    Event, Framebuffer, FramebufferId, Kernel, Object, Plane, PlaneId, Property, PropertyId,
    Request, Resources,
};
use crate::uapi::{
    DRM_MODE_PROP_BITMASK, DRM_MODE_PROP_ENUM, DRM_MODE_PROP_IMMUTABLE, DRM_MODE_TYPE_PREFERRED,
    ModeInfo,
};

/// How long a change of mode keeps the screen dark.
pub const DARK_FOR: Duration = Duration::from_micros(53_210);
/// How long a commit that changes no CRTC takes, in the kernel's own thread.
const SETTLES_IN: Duration = Duration::from_micros(200);

/// The format that its planes take: `XR24`, and `AR24`, which has an alpha channel.
const FORMATS: [u32; 2] = [0x3432_5258, 0x3432_5241];
/// The only way that a picture lies in its buffers: row after row.
const LINEAR: u64 = 0;
/// The largest framebuffer.
const LARGEST: (u32, u32) = (16_384, 16_384);

/// The display device, played. Its clones are the same one.
#[derive(Clone)]
pub struct PlayedKernel {
    device: Rc<RefCell<Device>>,
    clock: Rc<dyn Fn() -> Duration>,
}

/// What a test makes of the device. Its clones command the same one.
#[derive(Debug, Clone)]
pub struct Player {
    device: Rc<RefCell<Device>>,
}

/// A monitor to plug in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayedMonitor {
    /// Its modes, the one it prefers first.
    pub modes: Vec<ModeInfo>,
    /// Its EDID; none for a monitor that gives none.
    pub edid: Vec<u8>,
    /// Whether it is a headset, which says that no desktop is to be shown on it.
    pub is_headset: bool,
}

impl PlayedMonitor {
    /// One of `width` by `height` pixels at each of `rates`, in hertz, the preferred one first.
    pub fn new(width: u16, height: u16, rates: &[u32]) -> PlayedMonitor {
        let modes = rates.iter().enumerate().map(|(at, rate)| {
            let (htotal, vtotal) = (width + 160, height + 40);
            let pixels = u64::from(htotal) * u64::from(vtotal) * u64::from(*rate);
            ModeInfo {
                // In kilohertz.
                clock: u32::try_from(pixels / 1000).expect("a monitor's rate"),
                hdisplay: width,
                hsync_start: width + 48,
                hsync_end: width + 80,
                htotal,
                vdisplay: height,
                vsync_start: height + 3,
                vsync_end: height + 8,
                vtotal,
                vrefresh: *rate,
                r#type: if at == 0 { DRM_MODE_TYPE_PREFERRED } else { 0 },
                ..ModeInfo::default()
            }
        });
        PlayedMonitor {
            modes: modes.collect(),
            edid: Vec::new(),
            is_headset: false,
        }
    }

    /// The same one, with an EDID.
    pub fn with_edid(self, edid: Vec<u8>) -> PlayedMonitor {
        PlayedMonitor { edid, ..self }
    }
}

/// A property that the device declares, and the value that it has at first.
struct Declared {
    property: Property,
    first: u64,
}

struct Device {
    crtcs: Vec<CrtcNow>,
    connectors: Vec<ConnectorNow>,
    planes: Vec<PlaneNow>,
    /// Every property, by its number.
    properties: BTreeMap<PropertyId, Property>,
    /// What each object's properties are worth: an object's number, a property's.
    values: BTreeMap<(u32, PropertyId), u64>,
    blobs: BTreeMap<BlobId, Blob>,
    /// The buffers imported, by what names a file: its device and its number there.
    buffers: BTreeMap<BufferHandle, (u64, u64)>,
    framebuffers: BTreeMap<FramebufferId, Framebuffer>,
    /// The next number of a blob, a buffer or a framebuffer.
    next: u32,
    events: Vec<(Duration, Event)>,
    /// When the objects that a commit changed without a CRTC may be changed again.
    settling: BTreeMap<u32, Duration>,
    orders: Orders,
}

/// What of a played card gives an error when it is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unreadable {
    /// What its objects are.
    Card,
    /// Each connector.
    Connectors,
    /// Each monitor's EDID, which the kernel has just replaced.
    Edids,
}

/// What the player asked.
#[derive(Default)]
struct Orders {
    /// How many of the next commits are refused though their test passes.
    refuse: u32,
    /// What gives an error when it is read.
    unreadable: Option<Unreadable>,
    /// Another program has the display.
    taken_back: bool,
    /// The most pixels a second, in thousands, that the CRTCs give together.
    most: Option<u64>,
    /// A CRTC may be on without a picture.
    bare: bool,
}

struct CrtcNow {
    id: CrtcId,
    /// When its refresh `first` began, under the mode that it has.
    began: Duration,
    first: u32,
    /// The refresh that showed the last commit.
    last: u32,
    /// Until when it takes no commit: the last one is not shown.
    busy_until: Duration,
    /// Whether its last flip never comes: a commit that is waited for alone has the kernel give it up, as its
    /// `drm_atomic_helper_setup_commit` says; any other is refused as busy for ever.
    stuck: bool,
    /// How many of the next flips come a refresh late, and never.
    late: u32,
    lost: u32,
    shown: Vec<(Duration, FramebufferId)>,
}

struct ConnectorNow {
    id: ConnectorId,
    encoder: EncoderId,
    /// The CRTCs that can drive it.
    reach: Crtcs,
    name: String,
    monitor: Option<PlayedMonitor>,
    /// The blob that holds its monitor's EDID.
    edid: Option<BlobId>,
}

struct PlaneNow {
    id: PlaneId,
    /// The only CRTC that can show it, by its place.
    crtc: usize,
    primary: bool,
}

struct Blob {
    bytes: Vec<u8>,
    /// Whether the file, or the driver, still holds it: else it stays as long as a property points to it.
    held: bool,
}

impl fmt::Debug for Device {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let connectors: Vec<&str> = self.connectors.iter().map(|it| it.name.as_str()).collect();
        f.debug_struct("Device")
            .field("connectors", &connectors)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for PlayedKernel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlayedKernel")
            .field("device", &self.device)
            .finish_non_exhaustive()
    }
}

/// A range's property.
fn range(name: &str, most: u64, first: u64) -> Declared {
    Declared {
        property: Property {
            name: name.to_owned(),
            flags: 0,
            values: vec![0, most],
            names: Vec::new(),
        },
        first,
    }
}

/// A property whose values, or whose bits, have names; the first is its value.
fn named(name: &str, flags: u32, names: &[(&str, u64)]) -> Declared {
    Declared {
        property: Property {
            name: name.to_owned(),
            flags,
            values: names.iter().map(|(_, value)| *value).collect(),
            names: names
                .iter()
                .map(|(name, value)| ((*name).to_owned(), *value))
                .collect(),
        },
        first: names[0].1,
    }
}

fn immutable(declared: Declared) -> Declared {
    let mut declared = declared;
    declared.property.flags |= DRM_MODE_PROP_IMMUTABLE;
    declared
}

/// An object's or a blob's number: any, checked apart.
fn number(name: &str) -> Declared {
    range(name, u32::MAX.into(), 0)
}

fn of_a_connector() -> Vec<Declared> {
    vec![
        number("CRTC_ID"),
        immutable(number("EDID")),
        named(
            "link-status",
            DRM_MODE_PROP_ENUM,
            &[("Good", 0), ("Bad", 1)],
        ),
        named(
            "Colorspace",
            DRM_MODE_PROP_ENUM,
            &[("Default", 0), ("BT2020_RGB", 9)],
        ),
        named(
            "color format",
            DRM_MODE_PROP_ENUM,
            &[("AUTO", 0), ("YUV 4:2:0", 4)],
        ),
        immutable(range("non-desktop", 1, 0)),
        number("HDR_OUTPUT_METADATA"),
        range("max bpc", 16, 16),
    ]
}

fn of_a_crtc() -> Vec<Declared> {
    vec![
        range("ACTIVE", 1, 0),
        number("MODE_ID"),
        range("VRR_ENABLED", 1, 0),
        number("DEGAMMA_LUT"),
        number("CTM"),
        number("GAMMA_LUT"),
    ]
}

fn of_a_plane(primary: bool) -> Vec<Declared> {
    const KINDS: [(&str, u64); 3] = [("Overlay", 0), ("Primary", 1), ("Cursor", 2)];
    let mut kind = immutable(named("type", DRM_MODE_PROP_ENUM, &KINDS));
    kind.first = if primary { 1 } else { 2 };
    let places = [
        "CRTC_X", "CRTC_Y", "CRTC_W", "CRTC_H", "SRC_X", "SRC_Y", "SRC_W", "SRC_H",
    ];
    let mut all = vec![kind, number("FB_ID"), number("CRTC_ID")];
    all.extend(places.into_iter().map(number));
    all.extend([
        named(
            "rotation",
            DRM_MODE_PROP_BITMASK,
            &[("rotate-0", 1), ("rotate-180", 4), ("reflect-x", 16)],
        ),
        range("alpha", 0xffff, 0xffff),
        named(
            "pixel blend mode",
            DRM_MODE_PROP_ENUM,
            &[("Pre-multiplied", 0), ("None", 2), ("Coverage", 1)],
        ),
        named(
            "COLOR_PIPELINE",
            DRM_MODE_PROP_ENUM,
            &[("Bypass", 0), ("Color Pipeline 60", 60)],
        ),
    ]);
    all
}

impl Device {
    fn new(crtcs: usize, connectors: usize) -> Device {
        let mut device = Device {
            crtcs: Vec::new(),
            connectors: Vec::new(),
            planes: Vec::new(),
            properties: BTreeMap::new(),
            values: BTreeMap::new(),
            blobs: BTreeMap::new(),
            buffers: BTreeMap::new(),
            framebuffers: BTreeMap::new(),
            next: 1000,
            events: Vec::new(),
            settling: BTreeMap::new(),
            orders: Orders::default(),
        };
        // Each kind has its own hundred, as a card has 32 CRTCs at most and Yuna is tried on no more connectors.
        let numbers = |first: u32, count: usize| (first..).take(count).enumerate();
        for (_, id) in numbers(30, crtcs) {
            // The kernel counts a CRTC's refreshes on 32 bits, and is not to be trusted to begin at 0.
            let first = u32::MAX - 2;
            device.crtcs.push(CrtcNow {
                id: CrtcId(id),
                began: Duration::ZERO,
                first,
                last: first,
                busy_until: Duration::ZERO,
                stuck: false,
                late: 0,
                lost: 0,
                shown: Vec::new(),
            });
            device.declare(id, of_a_crtc());
        }
        for (at, id) in numbers(100, connectors) {
            device.connectors.push(ConnectorNow {
                id: ConnectorId(id),
                encoder: EncoderId(id + 100),
                reach: Crtcs(u32::MAX >> (32 - crtcs)),
                name: format!("DP-{}", at + 1),
                monitor: None,
                edid: None,
            });
            device.declare(id, of_a_connector());
        }
        for (at, id) in numbers(300, 2 * crtcs) {
            let primary = at % 2 == 0;
            device.planes.push(PlaneNow {
                id: PlaneId(id),
                crtc: at / 2,
                primary,
            });
            device.declare(id, of_a_plane(primary));
        }
        device
    }

    /// Gives `object` the properties `all`, one of a name having one number whatever the object.
    fn declare(&mut self, object: u32, all: Vec<Declared>) {
        for Declared { property, first } in all {
            let known = self
                .properties
                .iter()
                .find(|(_, theirs)| theirs.name == property.name);
            let id = known.map(|(id, _)| *id).unwrap_or_else(|| {
                let id = PropertyId(100 + self.properties.len() as u32);
                self.properties.insert(id, property);
                id
            });
            self.values.insert((object, id), first);
        }
    }

    fn number(&mut self) -> u32 {
        self.next += 1;
        self.next
    }

    /// The number of the property `name`.
    fn named(&self, name: &str) -> PropertyId {
        let found = self.properties.iter().find(|(_, it)| it.name == name);
        *found.expect("the device declares it").0
    }

    fn leave(&mut self, object: u32, name: &str, value: u64) {
        let key = (object, self.named(name));
        self.values.insert(key, value);
    }

    /// A blob of a program that is gone.
    fn left_blob(&mut self, bytes: &[u8]) -> u64 {
        let id = BlobId(self.number());
        let bytes = bytes.to_vec();
        self.blobs.insert(id, Blob { bytes, held: false });
        id.0.into()
    }

    fn value(&self, values: &Values, object: u32, name: &str) -> u64 {
        values[&(object, self.named(name))]
    }

    /// The mode whose bytes the blob `id` holds.
    fn mode(&self, id: u64) -> Option<ModeInfo> {
        let blob = self.blobs.get(&BlobId(u32::try_from(id).ok()?))?;
        ModeInfo::from_bytes(&blob.bytes)
            .filter(|mode| mode.clock > 0 && mode.htotal > 0 && mode.vtotal > 0)
    }

    /// Lets go of the blobs that nothing holds any more.
    fn sweep(&mut self) {
        let pointed: BTreeSet<u64> = self.values.values().copied().collect();
        self.blobs
            .retain(|id, blob| blob.held || pointed.contains(&id.0.into()));
    }

    fn connector(&self, name: &str) -> &ConnectorNow {
        let found = self.connectors.iter().find(|it| it.name == name);
        found.unwrap_or_else(|| panic!("no connector {name}"))
    }

    /// The CRTC that connector `name` is on.
    fn crtc_of(&mut self, name: &str) -> Option<&mut CrtcNow> {
        let on = self.value(&self.values, self.connector(name).id.0, "CRTC_ID");
        self.crtcs
            .iter_mut()
            .find(|crtc| u64::from(crtc.id.0) == on)
    }
}

type Values = BTreeMap<(u32, PropertyId), u64>;

/// Whether a CRTC is on, its mode and its connectors.
type DrivenNow = (bool, Option<ModeInfo>, Vec<ConnectorId>);

/// Whether a request may give `value` to `property`; an object's number is checked apart.
fn allows(property: &Property, value: u64) -> bool {
    if property.is_immutable() {
        return false;
    }
    if property.flags & DRM_MODE_PROP_BITMASK != 0 {
        let all = property.names.iter().fold(0, |all, (_, bit)| all | bit);
        return value & !all == 0;
    }
    if property.flags & DRM_MODE_PROP_ENUM != 0 {
        return property.names.iter().any(|(_, theirs)| *theirs == value);
    }
    (property.values[0]..=property.values[1]).contains(&value)
}

/// When refresh `first + after` of `mode` begins, its refresh `first` having begun at `began`.
fn refresh_at(mode: &ModeInfo, began: Duration, after: u64) -> Duration {
    let pixels = u128::from(mode.htotal) * u128::from(mode.vtotal) * u128::from(after);
    let nanos = pixels * 1_000_000 / u128::from(mode.clock.max(1));
    began + Duration::from_nanos(nanos as u64)
}

/// What a commit would change, found sound.
struct Checked {
    values: Values,
    /// Each CRTC that it changes, by its place, with whether its screen goes dark for it.
    crtcs: BTreeMap<usize, bool>,
    /// The planes and connectors that it changes, on no CRTC before nor after.
    alone: BTreeSet<u32>,
}

impl Device {
    /// What the kernel makes of `request` before it does anything.
    fn check(&self, request: &Request, may_go_dark: bool) -> Result<Checked> {
        let mut values = self.values.clone();
        for (object, property, value) in request.settings() {
            let here = values.get_mut(&(*object, *property));
            *here.ok_or(Errno::NOENT)? = *value;
            let it = &self.properties[property];
            let is_gone = || {
                !self
                    .framebuffers
                    .contains_key(&FramebufferId(*value as u32))
            };
            if !allows(it, *value) || it.name == "FB_ID" && *value != 0 && is_gone() {
                return Err(Errno::INVAL);
            }
        }
        let mut crtcs = BTreeMap::new();
        let mut alone = BTreeSet::new();
        for (object, ..) in request.settings() {
            let on = |values: &Values| {
                let on = match self.crtcs.iter().any(|crtc| crtc.id.0 == *object) {
                    true => u64::from(*object),
                    false => self.value(values, *object, "CRTC_ID"),
                };
                self.crtcs
                    .iter()
                    .position(|crtc| u64::from(crtc.id.0) == on)
            };
            let (before, after) = (on(&self.values), on(&values));
            if before.or(after).is_none() {
                alone.insert(*object);
            }
            crtcs.extend([before, after].into_iter().flatten().map(|at| (at, false)));
        }
        for plane in &self.planes {
            self.check_plane(plane, &values)?;
        }
        let mut pixels = 0;
        for (at, crtc) in self.crtcs.iter().enumerate() {
            let mode = self.check_crtc(crtc.id, at, &values)?;
            pixels += mode.map_or(0, |mode| mode.clock.into());
            if let Some(goes_dark) = crtcs.get_mut(&at) {
                let link = |values| {
                    let (.., connectors) = self.driven(crtc.id, values);
                    let link = |it: &ConnectorId| self.value(values, it.0, "link-status");
                    connectors.iter().map(link).sum::<u64>()
                };
                *goes_dark = self.driven(crtc.id, &self.values) != self.driven(crtc.id, &values)
                    || link(&self.values) != link(&values);
                // As a hub's connector that left: none may be lit on it, and one that is lit goes on.
                let (.., connectors) = self.driven(crtc.id, &values);
                let mut lit = self
                    .connectors
                    .iter()
                    .filter(|it| connectors.contains(&it.id));
                let cannot = |it: &ConnectorNow| it.monitor.is_none() || !it.reach.has(at);
                if *goes_dark && mode.is_some() && lit.any(cannot) {
                    return Err(Errno::INVAL);
                }
                if *goes_dark && !may_go_dark {
                    return Err(Errno::INVAL);
                }
            }
        }
        if self.orders.most.is_some_and(|most| pixels > most) {
            return Err(Errno::INVAL);
        }
        Ok(Checked {
            values,
            crtcs,
            alone,
        })
    }

    /// What a screen goes dark to change: whether `crtc` is on, its mode and its connectors.
    fn driven(&self, crtc: CrtcId, values: &Values) -> DrivenNow {
        let connectors = self.connectors.iter().map(|it| it.id);
        let on_it =
            connectors.filter(|id| self.value(values, id.0, "CRTC_ID") == u64::from(crtc.0));
        (
            self.value(values, crtc.0, "ACTIVE") == 1,
            self.mode(self.value(values, crtc.0, "MODE_ID")),
            on_it.collect(),
        )
    }

    /// The mode that `crtc` is on at, none when it is off, by `values`.
    fn check_crtc(&self, crtc: CrtcId, at: usize, values: &Values) -> Result<Option<ModeInfo>> {
        let (active, mode, connectors) = self.driven(crtc, values);
        let mode_id = self.value(values, crtc.0, "MODE_ID");
        if mode_id != 0 && mode.is_none() || mode.is_some() == connectors.is_empty() {
            return Err(Errno::INVAL);
        }
        if !active {
            return Ok(None);
        }
        let mode = mode.ok_or(Errno::INVAL)?;
        let planes = self.planes.iter();
        let primary = planes.filter(|plane| plane.primary && plane.crtc == at);
        let covers = primary.into_iter().any(|plane| {
            let of = |name| self.value(values, plane.id.0, name);
            of("FB_ID") != 0
                && (of("CRTC_X"), of("CRTC_Y")) == (0, 0)
                && (of("CRTC_W"), of("CRTC_H")) == (mode.hdisplay.into(), mode.vdisplay.into())
        });
        if covers || self.orders.bare {
            Ok(Some(mode))
        } else {
            Err(Errno::INVAL)
        }
    }

    fn check_plane(&self, plane: &PlaneNow, values: &Values) -> Result<()> {
        let of = |name| self.value(values, plane.id.0, name);
        let was = self.value(&self.values, plane.id.0, "CRTC_ID");
        let (on, shows) = (of("CRTC_ID"), of("FB_ID"));
        if (on == 0) != (shows == 0) {
            return Err(Errno::INVAL);
        }
        if on == 0 {
            return Ok(());
        }
        if u64::from(self.crtcs[plane.crtc].id.0) != on || was != 0 && was != on {
            return Err(Errno::INVAL);
        }
        // One let go of goes on being shown, but no commit may ask for it again.
        let unchanged = self.value(&self.values, plane.id.0, "FB_ID") == shows;
        let Some(picture) = self.framebuffers.get(&FramebufferId(shows as u32)) else {
            return if unchanged { Ok(()) } else { Err(Errno::INVAL) };
        };
        let whole = |name| of(name) >> 16;
        let reaches = (
            whole("SRC_X") + whole("SRC_W"),
            whole("SRC_Y") + whole("SRC_H"),
        );
        if reaches.0 > picture.size.0.into() || reaches.1 > picture.size.1.into() {
            return Err(Errno::NOSPC);
        }
        if (of("SRC_W"), of("SRC_H")) != (of("CRTC_W") << 16, of("CRTC_H") << 16) {
            return Err(Errno::RANGE);
        }
        Ok(())
    }

    /// Refuses a token that no flip would give back.
    fn check_token(&self, checked: &Checked) -> Result<()> {
        let on = |crtc: CrtcId, values: &Values| self.value(values, crtc.0, "ACTIVE") == 1;
        let mut changed = checked.crtcs.keys().map(|at| self.crtcs[*at].id);
        let all_flip = changed.all(|crtc| on(crtc, &self.values) || on(crtc, &checked.values));
        if checked.crtcs.is_empty() || !all_flip {
            return Err(Errno::INVAL);
        }
        Ok(())
    }

    fn is_busy(&self, checked: &Checked, now: Duration) -> bool {
        let settling = |object: &u32| self.settling.get(object).is_some_and(|until| *until > now);
        let mut crtcs = checked.crtcs.keys();
        let is_busy = |crtc: &CrtcNow| crtc.stuck || crtc.busy_until > now;
        crtcs.any(|at| is_busy(&self.crtcs[*at])) || checked.alone.iter().any(settling)
    }

    /// Does what `checked` says, at `now`. What `is_waited_for` shows, or the commit would not have come back.
    fn apply(&mut self, checked: Checked, token: Option<u64>, now: Duration, is_waited_for: bool) {
        self.values = checked.values;
        self.settling.retain(|_, until| *until > now);
        let until = now + SETTLES_IN;
        self.settling
            .extend(checked.alone.into_iter().map(|object| (object, until)));
        for (at, goes_dark) in checked.crtcs {
            let id = self.crtcs[at].id;
            let (active, mode, _) = self.driven(id, &self.values);
            let primary = self.planes.iter().find(|it| it.primary && it.crtc == at);
            let primary = primary.expect("each CRTC has one").id.0;
            let picture = self.value(&self.values, primary, "FB_ID");
            let crtc = &mut self.crtcs[at];
            crtc.stuck = false;
            let mode = mode.filter(|_| active);
            let (shows, refresh) = match mode {
                // Dark at once.
                None => (now, crtc.last),
                Some(_) if goes_dark => {
                    crtc.began = now.max(crtc.busy_until) + DARK_FOR;
                    crtc.first = crtc.last.wrapping_add(1);
                    (crtc.began, crtc.first)
                }
                Some(mode) => {
                    let mut after = 1;
                    while refresh_at(&mode, crtc.began, after) <= now.max(crtc.busy_until) {
                        after += 1;
                    }
                    if crtc.late > 0 {
                        crtc.late -= 1;
                        after += 1;
                    }
                    let refresh = crtc.first.wrapping_add(after as u32);
                    (refresh_at(&mode, crtc.began, after), refresh)
                }
            };
            if crtc.lost > 0 && !is_waited_for {
                crtc.lost -= 1;
                crtc.stuck = true;
                continue;
            }
            crtc.last = refresh;
            crtc.busy_until = shows;
            if mode.is_some() {
                crtc.shown.push((shows, FramebufferId(picture as u32)));
            }
            if let Some(token) = token {
                let event = Event::Flipped {
                    crtc: id,
                    token,
                    refresh,
                    // As the kernel tells it.
                    at: Duration::from_micros(shows.as_micros() as u64),
                };
                self.events.push((shows, event));
            }
        }
        self.sweep();
    }
}

impl PlayedKernel {
    /// A card of `crtcs` CRTCs and as many connectors as `plugged` has places, `DP-1` the first, a monitor in those that
    /// hold one. The time is what `clock` gives, the monotonic clock's.
    pub fn new(
        crtcs: usize,
        plugged: Vec<Option<PlayedMonitor>>,
        clock: impl Fn() -> Duration + 'static,
    ) -> (PlayedKernel, Player) {
        let device = Rc::new(RefCell::new(Device::new(crtcs, plugged.len())));
        let player = Player {
            device: Rc::clone(&device),
        };
        for (at, monitor) in plugged.into_iter().enumerate() {
            if let Some(monitor) = monitor {
                player.plug(&format!("DP-{}", at + 1), monitor);
            }
        }
        let clock = Rc::new(clock);
        (PlayedKernel { device, clock }, player)
    }

    fn device(&self) -> RefMut<'_, Device> {
        self.device.borrow_mut()
    }
}

impl Player {
    /// Plugs `monitor` in `connector`.
    pub fn plug(&self, connector: &str, monitor: PlayedMonitor) {
        self.unplug(connector);
        let mut device = self.device.borrow_mut();
        let edid = (!monitor.edid.is_empty()).then(|| {
            let id = BlobId(device.number());
            let bytes = monitor.edid.clone();
            device.blobs.insert(id, Blob { bytes, held: true });
            id
        });
        let is_headset = u64::from(monitor.is_headset);
        let connectors = &mut device.connectors;
        let found = connectors.iter_mut().find(|it| it.name == connector);
        let here = found.expect("the card has it");
        here.monitor = Some(monitor);
        here.edid = edid;
        let id = here.id.0;
        device.leave(id, "EDID", edid.map_or(0, |id| id.0.into()));
        device.leave(id, "non-desktop", is_headset);
    }

    /// Takes the monitor out of `connector`. What drives it goes on, as on a real card: it is for the compositor to stop.
    pub fn unplug(&self, connector: &str) {
        let mut device = self.device.borrow_mut();
        let property = device.named("EDID");
        let connectors = &mut device.connectors;
        let found = connectors.iter_mut().find(|it| it.name == connector);
        let here = found.expect("the card has it");
        here.monitor = None;
        let (id, edid) = (here.id.0, here.edid.take());
        if let Some(edid) = edid {
            device.blobs.remove(&edid);
        }
        device.values.insert((id, property), 0);
    }

    /// The next `commits` are refused, though their test passes.
    pub fn refuse(&self, commits: u32) {
        self.device.borrow_mut().orders.refuse = commits;
    }

    /// Has `unreadable` give an error when it is read; nothing any more when none.
    pub fn be_unreadable(&self, unreadable: Option<Unreadable>) {
        self.device.borrow_mut().orders.unreadable = unreadable;
    }

    /// Whether `connector`'s monitor shows something: it has a CRTC, and its link holds.
    pub fn is_lit(&self, connector: &str) -> bool {
        let mut device = self.device.borrow_mut();
        let key = (
            device.connector(connector).id.0,
            device.named("link-status"),
        );
        device.values.get(&key) != Some(&1) && device.crtc_of(connector).is_some()
    }

    /// Gives the display to another program, or back.
    pub fn take_back(&self, taken: bool) {
        self.device.borrow_mut().orders.taken_back = taken;
    }

    /// The CRTCs give together no more than `kilohertz` thousands of pixels a second: two modes may each pass and both be
    /// refused.
    pub fn give_at_most(&self, kilohertz: Option<u64>) {
        self.device.borrow_mut().orders.most = kilohertz;
    }

    /// Only `crtcs` can drive `connector`.
    pub fn reach_only(&self, connector: &str, crtcs: Crtcs) {
        let mut device = self.device.borrow_mut();
        let mut all = device.connectors.iter_mut();
        if let Some(connector) = all.find(|it| it.name == connector) {
            connector.reach = crtcs;
        }
    }

    /// A CRTC may be on without a picture, black, as VKMS lets it; else it needs one, as amdgpu does.
    pub fn take_no_picture(&self, may: bool) {
        self.device.borrow_mut().orders.bare = may;
    }

    /// The next `flips` of the CRTC that drives `connector` come a refresh late.
    pub fn be_late(&self, connector: &str, flips: u32) {
        if let Some(crtc) = self.device.borrow_mut().crtc_of(connector) {
            crtc.late = flips;
        }
    }

    /// The next `flips` of the CRTC that drives `connector` never come: it stays busy until a commit is waited for.
    pub fn lose(&self, connector: &str, flips: u32) {
        if let Some(crtc) = self.device.borrow_mut().crtc_of(connector) {
            crtc.lost = flips;
        }
    }

    /// No flip to come is lost nor late any more, those of a CRTC that drives nothing now included.
    pub fn flip_in_time(&self) {
        for crtc in &mut self.device.borrow_mut().crtcs {
            (crtc.lost, crtc.late) = (0, 0);
        }
    }

    /// The link to the monitor of `connector` fails: the kernel says so by a property, and asks to light it again.
    pub fn break_link(&self, connector: &str) {
        let mut device = self.device.borrow_mut();
        let key = (
            device.connector(connector).id.0,
            device.named("link-status"),
        );
        device.values.insert(key, 1);
    }

    /// Another program leaves the display in a state of its own: every property that a request can set is worth something
    /// else than at first, each CRTC gives a mode of its own to the next connector's monitor, and a cursor is shown.
    pub fn leave_behind(&self) {
        let mut device = self.device.borrow_mut();
        let others: Vec<_> = device
            .values
            .iter()
            .filter(|((_, property), _)| !device.properties[property].is_immutable())
            .map(|(key, value)| (*key, *value))
            .collect();
        for ((object, property), value) in others {
            let it = &device.properties[&property];
            let other = match it.values[..] {
                // Of a blob or an object.
                [0, most] if most == u64::from(u32::MAX) => continue,
                [least, most] if it.names.is_empty() => least + most - value,
                _ => it.values[1],
            };
            device.values.insert((object, property), other);
        }
        let mode = PlayedMonitor::new(640, 480, &[75]).modes[0];
        let screens: Vec<(u32, u32)> = device
            .connectors
            .iter()
            .rev()
            .filter(|it| it.monitor.is_some())
            .zip(&device.crtcs)
            .map(|(connector, crtc)| (connector.id.0, crtc.id.0))
            .collect();
        let crtcs: Vec<u32> = device.crtcs.iter().map(|crtc| crtc.id.0).collect();
        for crtc in crtcs {
            // Which connector, its mode, its tables of colours.
            let connector = screens.iter().find(|(_, theirs)| *theirs == crtc);
            let active = u64::from(connector.is_some());
            device.leave(crtc, "ACTIVE", active);
            for table in ["DEGAMMA_LUT", "CTM", "GAMMA_LUT"] {
                let blob = device.left_blob(&[1; 8]);
                device.leave(crtc, table, blob);
            }
            if let Some((connector, _)) = connector {
                let blob = device.left_blob(&mode.to_bytes());
                device.leave(crtc, "MODE_ID", blob);
                device.leave(*connector, "CRTC_ID", crtc.into());
                let blob = device.left_blob(&[2; 30]);
                device.leave(*connector, "HDR_OUTPUT_METADATA", blob);
            }
        }
        let planes: Vec<(u32, u32)> = device
            .planes
            .iter()
            .map(|plane| (plane.id.0, device.crtcs[plane.crtc].id.0))
            .filter(|(_, crtc)| screens.iter().any(|(_, theirs)| theirs == crtc))
            .collect();
        for (plane, crtc) in planes {
            // Its framebuffer went with it, and the plane keeps it.
            device.leave(plane, "FB_ID", 999);
            device.leave(plane, "CRTC_ID", crtc.into());
            for (name, value) in [("CRTC_W", 640), ("CRTC_H", 480)] {
                device.leave(plane, name, value);
                device.leave(plane, &name.replace("CRTC", "SRC"), value << 16);
            }
        }
    }

    /// What every property is worth, by the numbers of its object and its name: a blob's by its bytes, and a picture's by
    /// whether there is one, so that two devices can be compared.
    pub fn state(&self) -> BTreeMap<(u32, String), Vec<u8>> {
        let device = self.device.borrow();
        let values = device.values.iter().map(|((object, property), value)| {
            let name = device.properties[property].name.clone();
            let blob = u32::try_from(*value).ok().map(BlobId);
            let blob = blob.and_then(|id| device.blobs.get(&id));
            let worth = match (name.as_str(), blob) {
                ("FB_ID", _) => vec![u8::from(*value != 0)],
                (_, Some(blob)) => blob.bytes.clone(),
                _ => value.to_le_bytes().to_vec(),
            };
            ((*object, name), worth)
        });
        values.collect()
    }

    /// Each framebuffer that the CRTC of `connector` showed, with the time, oldest first.
    pub fn shown(&self, connector: &str) -> Vec<(Duration, FramebufferId)> {
        let mut device = self.device.borrow_mut();
        let crtc = device.crtc_of(connector);
        crtc.map_or_else(Vec::new, |crtc| crtc.shown.clone())
    }

    /// When the soonest event that was not read comes, or came: a real file is readable from then on, until it is read.
    pub fn next_event(&self) -> Option<Duration> {
        let device = self.device.borrow();
        device.events.iter().map(|(at, _)| *at).min()
    }

    /// How many blobs, buffers and framebuffers the file still holds: what a compositor that forgets some leaks.
    pub fn held(&self) -> (usize, usize, usize) {
        let device = self.device.borrow();
        let edids = device.connectors.iter().filter(|it| it.edid.is_some());
        let blobs = device.blobs.values().filter(|blob| blob.held).count();
        (
            blobs - edids.count(),
            device.buffers.len(),
            device.framebuffers.len(),
        )
    }
}

/// Buffers of memory, that the played display takes.
#[derive(Debug)]
pub struct PlayedBuffers;

impl Buffers for PlayedBuffers {
    fn make(&mut self, size: (u32, u32)) -> std::result::Result<Buffer, Refused> {
        let file = rustix::fs::memfd_create("played", rustix::fs::MemfdFlags::CLOEXEC);
        Ok(Buffer {
            file: file.map_err(|why| Refused(why.to_string()))?,
            format: FORMATS[0],
            modifier: Some(LINEAR),
            planes: vec![(4 * size.0, 0)],
        })
    }
}

impl Kernel for PlayedKernel {
    fn file(&self) -> Option<BorrowedFd<'_>> {
        None
    }

    fn next_event(&self) -> Option<Duration> {
        self.device().events.iter().map(|(at, _)| *at).min()
    }

    fn driver(&self) -> Result<String> {
        Ok("played".to_owned())
    }

    fn ask_for_atomic(&self) -> Result<()> {
        Ok(())
    }

    fn takes_modifiers(&self) -> Result<bool> {
        Ok(true)
    }

    fn resources(&self) -> Result<Resources> {
        let device = self.device();
        if device.orders.unreadable == Some(Unreadable::Card) {
            return Err(Errno::IO);
        }
        Ok(Resources {
            crtcs: device.crtcs.iter().map(|crtc| crtc.id).collect(),
            connectors: device.connectors.iter().map(|it| it.id).collect(),
            largest: LARGEST,
        })
    }

    fn connector(&self, id: ConnectorId, _probe: bool) -> Result<Connector> {
        let device = self.device();
        if device.orders.unreadable == Some(Unreadable::Connectors) {
            return Err(Errno::IO);
        }
        let found = device.connectors.iter().find(|it| it.id == id);
        let connector = found.ok_or(Errno::NOENT)?;
        let plugged = connector.monitor.as_ref();
        Ok(Connector {
            name: connector.name.clone(),
            connection: match plugged {
                Some(_) => Connection::Connected,
                None => Connection::Disconnected,
            },
            modes: plugged.map_or_else(Vec::new, |monitor| monitor.modes.clone()),
            millimetres: plugged.map_or((0, 0), |_| (600, 340)),
            encoders: vec![connector.encoder],
        })
    }

    fn encoder(&self, id: EncoderId) -> Result<Crtcs> {
        let device = self.device();
        let found = device.connectors.iter().find(|it| it.encoder == id);
        found.map(|it| it.reach).ok_or(Errno::NOENT)
    }

    fn planes(&self) -> Result<Vec<PlaneId>> {
        Ok(self.device().planes.iter().map(|plane| plane.id).collect())
    }

    fn plane(&self, id: PlaneId) -> Result<Plane> {
        let device = self.device();
        let plane = device.planes.iter().find(|plane| plane.id == id);
        Ok(Plane {
            crtcs: Crtcs(1 << plane.ok_or(Errno::NOENT)?.crtc),
            formats: FORMATS.to_vec(),
        })
    }

    fn properties(&self, object: Object) -> Result<Vec<(PropertyId, u64)>> {
        let device = self.device();
        let from = (object.id(), PropertyId(0))..=(object.id(), PropertyId(u32::MAX));
        let all = device.values.range(from);
        let all: Vec<_> = all
            .map(|((_, property), value)| (*property, *value))
            .collect();
        if all.is_empty() {
            Err(Errno::NOENT)
        } else {
            Ok(all)
        }
    }

    fn property(&self, id: PropertyId) -> Result<Property> {
        let device = self.device();
        device.properties.get(&id).cloned().ok_or(Errno::NOENT)
    }

    fn blob(&self, id: BlobId) -> Result<Vec<u8>> {
        let device = self.device();
        if device.orders.unreadable == Some(Unreadable::Edids) {
            return Err(Errno::NOENT);
        }
        let blob = device.blobs.get(&id).ok_or(Errno::NOENT)?;
        Ok(blob.bytes.clone())
    }

    fn create_blob(&self, bytes: &[u8]) -> Result<BlobId> {
        if bytes.is_empty() {
            return Err(Errno::INVAL);
        }
        let mut device = self.device();
        let id = BlobId(device.number());
        let bytes = bytes.to_vec();
        device.blobs.insert(id, Blob { bytes, held: true });
        Ok(id)
    }

    fn destroy_blob(&self, id: BlobId) -> Result<()> {
        let mut device = self.device();
        // The driver's own are not this file's to let go of.
        if device.connectors.iter().any(|it| it.edid == Some(id)) {
            return Err(Errno::PERM);
        }
        let blob = device.blobs.get_mut(&id).ok_or(Errno::NOENT)?;
        if !std::mem::replace(&mut blob.held, false) {
            return Err(Errno::PERM);
        }
        device.sweep();
        Ok(())
    }

    fn import(&self, descriptor: BorrowedFd<'_>) -> Result<BufferHandle> {
        let about = rustix::fs::fstat(descriptor)?;
        let file = (about.st_dev, about.st_ino);
        let mut device = self.device();
        if let Some((known, _)) = device.buffers.iter().find(|(_, theirs)| **theirs == file) {
            return Ok(*known);
        }
        let handle = BufferHandle(device.number());
        device.buffers.insert(handle, file);
        Ok(handle)
    }

    fn close_buffer(&self, buffer: BufferHandle) -> Result<()> {
        let closed = self.device().buffers.remove(&buffer);
        closed.map(drop).ok_or(Errno::INVAL)
    }

    fn add_framebuffer(&self, framebuffer: &Framebuffer) -> Result<FramebufferId> {
        let mut device = self.device();
        let (width, height) = framebuffer.size;
        let sound = (1..=LARGEST.0).contains(&width)
            && (1..=LARGEST.1).contains(&height)
            && FORMATS.contains(&framebuffer.format)
            && framebuffer.modifier.unwrap_or(LINEAR) == LINEAR
            && framebuffer.layouts.len() == 1
            && framebuffer.layouts[0].pitch >= 4 * width;
        if !sound {
            return Err(Errno::INVAL);
        }
        if !device.buffers.contains_key(&framebuffer.layouts[0].buffer) {
            return Err(Errno::NOENT);
        }
        let id = FramebufferId(device.number());
        device.framebuffers.insert(id, framebuffer.clone());
        Ok(id)
    }

    fn close_framebuffer(&self, id: FramebufferId) -> Result<()> {
        let closed = self.device().framebuffers.remove(&id);
        closed.map(drop).ok_or(Errno::NOENT)
    }

    fn commit(&self, request: &Request, commit: Commit) -> Result<()> {
        let now = (self.clock)();
        let mut device = self.device();
        if device.orders.taken_back {
            return Err(Errno::ACCESS);
        }
        let (token, may_go_dark) = match commit {
            Commit::Test { may_go_dark } => (None, may_go_dark),
            Commit::Show { token, may_go_dark } => (token, may_go_dark),
            Commit::Settle => (None, true),
        };
        let checked = device.check(request, may_go_dark)?;
        if matches!(commit, Commit::Test { .. }) {
            return Ok(());
        }
        if token.is_some() {
            device.check_token(&checked)?;
        }
        if device.orders.refuse > 0 {
            device.orders.refuse -= 1;
            return Err(Errno::INVAL);
        }
        if commit != Commit::Settle && device.is_busy(&checked, now) {
            return Err(Errno::BUSY);
        }
        device.apply(checked, token, now, commit == Commit::Settle);
        Ok(())
    }

    fn events(&self) -> Result<Vec<Event>> {
        let now = (self.clock)();
        let mut device = self.device();
        let (mut come, later): (Vec<_>, Vec<_>) =
            device.events.drain(..).partition(|(at, _)| *at <= now);
        device.events = later;
        come.sort_by_key(|(at, _)| *at);
        Ok(come.into_iter().map(|(_, event)| event).collect())
    }
}
