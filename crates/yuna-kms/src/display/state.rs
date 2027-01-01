//! What Yuna asks of each object of the device: every property that it knows, set in one commit.
//!
//! Another program may have left any of them as it liked, a screen turned or its colours changed. Those that Yuna uses get
//! its own value; those that change a picture, the value that changes nothing; the others are the driver's or the user's,
//! and are left alone.

use rustix::io::{Errno, Result};

use crate::kernel::{
    BlobId, ConnectorId, CrtcId, Crtcs, FramebufferId, Kernel, Object, PlaneId, Property,
    PropertyId, Request,
};
use crate::uapi::ModeInfo;

/// A monitor, and how it is driven.
#[derive(Debug, Clone, Copy)]
pub(super) struct Drive {
    pub connector: ConnectorId,
    pub crtc: CrtcId,
    /// The CRTC's primary plane.
    pub plane: PlaneId,
    pub mode: ModeInfo,
    /// What the plane shows, of the mode's size.
    pub picture: FramebufferId,
}

impl Drive {
    /// The objects that it uses.
    pub(super) fn way(&self) -> (ConnectorId, Way) {
        let (crtc, plane) = (self.crtc, self.plane);
        (self.connector, Way { crtc, plane })
    }
}

/// What a monitor's pictures go through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Way {
    pub crtc: CrtcId,
    pub plane: PlaneId,
}

/// What a request sets.
#[derive(Debug, Clone, Copy)]
pub(super) enum Scope {
    /// Every object of the device.
    All,
    /// One monitor's.
    One((ConnectorId, Way)),
}

/// What does not change of a device.
#[derive(Debug)]
pub(super) struct Known {
    pub crtcs: Vec<CrtcId>,
    /// The planes that can be a CRTC's primary one, each with the CRTCs that can show it.
    pub primaries: Vec<(PlaneId, Crtcs)>,
    /// The property of a plane that is its picture.
    pub picture: PropertyId,
}

impl Known {
    pub(super) fn of<K: Kernel>(kernel: &K) -> Result<Known> {
        let (mut primaries, mut picture) = (Vec::new(), None);
        for id in kernel.planes()? {
            for (property, value) in kernel.properties(Object::Plane(id))? {
                let property_is = kernel.property(property)?;
                match property_is.name.as_str() {
                    "FB_ID" => picture = Some(property),
                    "type" if property_is.value("Primary") == Some(value) => {
                        primaries.push((id, kernel.plane(id)?.crtcs));
                    }
                    _ => {}
                }
            }
        }
        Ok(Known {
            crtcs: kernel.resources()?.crtcs,
            primaries,
            picture: picture.ok_or(Errno::NOENT)?,
        })
    }
}

/// The request that has the objects of `scope` do what `drives` ask, those that they do not use being turned off. The
/// blobs of their modes go to `modes`: the caller lets go of them, once it is committed or if this fails.
pub(super) fn request<K: Kernel>(
    kernel: &K,
    scope: Scope,
    drives: &[Drive],
    modes: &mut Vec<BlobId>,
) -> Result<Request> {
    for drive in drives {
        modes.push(kernel.create_blob(&drive.mode.to_bytes())?);
    }
    let objects = match scope {
        Scope::All => {
            let has = kernel.resources()?;
            let connectors = has.connectors.into_iter().map(Object::Connector);
            let planes = kernel.planes()?.into_iter().map(Object::Plane);
            connectors
                .chain(has.crtcs.into_iter().map(Object::Crtc))
                .chain(planes)
                .collect()
        }
        Scope::One((connector, way)) => vec![
            Object::Connector(connector),
            Object::Crtc(way.crtc),
            Object::Plane(way.plane),
        ],
    };
    let mut request = Request::new();
    for object in objects {
        let properties = match kernel.properties(object) {
            // A hub's connector, gone since it was listed.
            Err(Errno::NOENT) if matches!(object, Object::Connector(_)) => continue,
            properties => properties?,
        };
        for (id, _) in properties {
            let property = kernel.property(id)?;
            if property.is_immutable() {
                continue;
            }
            let value = asked(object, &property.name, drives, modes);
            if let Some(value) = value.or_else(|| neutral(&property)) {
                request.set(object, id, value);
            }
        }
    }
    Ok(request)
}

/// What `drives` ask of the property `name` of `object`, `modes` holding their modes; none for one that no drive uses.
fn asked(object: Object, name: &str, drives: &[Drive], modes: &[BlobId]) -> Option<u64> {
    let at = drives.iter().position(|drive| match object {
        Object::Connector(id) => drive.connector == id,
        Object::Crtc(id) => drive.crtc == id,
        Object::Plane(id) => drive.plane == id,
    });
    let drive = at.map(|at| &drives[at]);
    let of = |value: fn(&Drive) -> u64| Some(drive.map_or(0, value));
    match (object, name) {
        (Object::Connector(_) | Object::Plane(_), "CRTC_ID") => of(|it| it.crtc.0.into()),
        (Object::Crtc(_), "ACTIVE") => of(|_| 1),
        (Object::Crtc(_), "MODE_ID") => Some(at.map_or(0, |at| modes[at].0.into())),
        (Object::Plane(_), "FB_ID") => of(|it| it.picture.0.into()),
        (Object::Plane(_), "CRTC_X" | "CRTC_Y" | "SRC_X" | "SRC_Y") => Some(0),
        (Object::Plane(_), "CRTC_W") => of(|it| it.mode.hdisplay.into()),
        (Object::Plane(_), "CRTC_H") => of(|it| it.mode.vdisplay.into()),
        // In 65,536ths of a pixel.
        (Object::Plane(_), "SRC_W") => of(|it| u64::from(it.mode.hdisplay) << 16),
        (Object::Plane(_), "SRC_H") => of(|it| u64::from(it.mode.vdisplay) << 16),
        _ => None,
    }
}

/// The value of `property` that leaves a picture as it is; none for one that Yuna leaves alone.
fn neutral(property: &Property) -> Option<u64> {
    match property.name.as_str() {
        // A CRTC's tables and matrix of colours, and its rate that varies; a monitor's HDR; a plane's damage.
        "DEGAMMA_LUT"
        | "CTM"
        | "GAMMA_LUT"
        | "VRR_ENABLED"
        | "HDR_OUTPUT_METADATA"
        | "FB_DAMAGE_CLIPS"
        | "SHARPNESS_STRENGTH"
        | "underscan hborder"
        | "underscan vborder" => Some(0),
        "alpha" | "max bpc" => property.values.last().copied(),
        "rotation" => property.value("rotate-0"),
        "pixel blend mode" => property.value("Pre-multiplied"),
        "SCALING_FILTER" | "Colorspace" => property.value("Default"),
        "color format" => property.value("AUTO"),
        "COLOR_PIPELINE" => property.value("Bypass"),
        "Broadcast RGB" => property.value("Automatic"),
        "Content Protection" => property.value("Undesired"),
        "content type" => property.value("No Data"),
        "scaling mode" => property.value("None"),
        "underscan" => property.value("off"),
        "link-status" => property.value("Good"),
        _ => None,
    }
}

/// Whether the kernel says that the link to `connector`'s monitor failed.
pub(super) fn has_bad_link<K: Kernel>(kernel: &K, connector: ConnectorId) -> Result<bool> {
    for (id, value) in kernel.properties(Object::Connector(connector))? {
        let property = kernel.property(id)?;
        if property.name == "link-status" {
            return Ok(property.value("Bad") == Some(value));
        }
    }
    Ok(false)
}
