//! `wp_fractional_scale_v1`, a protocol module in Yuna's own shape
//! ([the rules](../../../../docs/rules/protocol-modules.md)): which object tells each surface its
//! scale. The scale itself, and when it is told, are the core's (`scale.rs`).

use std::collections::HashMap;

use yuna_wayland::fractional_scale::{ManagerError, ManagerRequest};
use yuna_wayland::{ObjectHandle, ObjectId, ProtocolError};

/// What the core is to do, before the request returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FractionalScaleChange {
    /// End a client for a protocol error.
    PostError(ProtocolError),
    /// Tell `surface` its scale, whatever it was told before.
    Tell { surface: ObjectId },
}

/// The fractional scale objects of every client.
#[derive(Debug, Default)]
pub(crate) struct FractionalScale {
    /// The surfaces whose client asked their scale, until they go, each with its object while it has
    /// one. A client that destroys it keeps drawing as it chose, which its next commits show.
    by_surface: HashMap<ObjectId, Option<ObjectId>>,
    /// The surface of each object, that may have gone before it.
    surface_of: HashMap<ObjectId, ObjectId>,
}

impl FractionalScale {
    pub(crate) fn handle_request(
        &mut self,
        object: &ObjectHandle,
        request: ManagerRequest,
    ) -> Option<FractionalScaleChange> {
        let ManagerRequest::GetFractionalScale { id, surface } = request else {
            return None;
        };
        let held = self.by_surface.entry(surface.clone()).or_default();
        if held.is_some() {
            let error = ManagerError::FractionalScaleExists.on(
                object.id().clone(),
                "the surface has a fractional scale object already",
            );
            return Some(FractionalScaleChange::PostError(error));
        }
        *held = Some(id.id().clone());
        self.surface_of.insert(id.id().clone(), surface.clone());
        Some(FractionalScaleChange::Tell { surface })
    }

    /// A `wp_fractional_scale_v1` went, by request or with its client.
    pub(crate) fn object_destroyed(&mut self, object: &ObjectId) {
        let surface = self.surface_of.remove(object);
        let held = surface.and_then(|surface| self.by_surface.get_mut(&surface));
        if let Some(held) = held {
            *held = None;
        }
    }

    pub(crate) fn surface_destroyed(&mut self, surface: &ObjectId) {
        self.by_surface.remove(surface);
    }

    /// The object that tells `surface` its scale, if it has one.
    pub(crate) fn object_of(&self, surface: &ObjectId) -> Option<&ObjectId> {
        self.by_surface.get(surface)?.as_ref()
    }

    /// Whether the client of `surface` has asked its fractional scale: it then draws at the scale it
    /// is told, rather than at a buffer scale.
    pub(crate) fn is_followed_by(&self, surface: &ObjectId) -> bool {
        self.by_surface.contains_key(surface)
    }

    /// How many surfaces and objects it keeps a record of.
    pub(crate) fn records(&self) -> (usize, usize) {
        (self.by_surface.len(), self.surface_of.len())
    }
}

#[cfg(test)]
mod tests {
    use yuna_wayland::NewObject;

    use super::*;

    fn object(id: u32) -> ObjectHandle {
        ObjectHandle::synthetic(1, id, 1)
    }

    fn get(module: &mut FractionalScale, id: u32, surface: u32) -> Option<FractionalScaleChange> {
        let request = ManagerRequest::GetFractionalScale {
            id: NewObject::new(object(id)),
            surface: object(surface).id().clone(),
        };
        module.handle_request(&object(2), request)
    }

    #[test]
    fn a_surface_has_one_object_at_a_time_told_at_once() {
        let mut module = FractionalScale::default();
        let surface = object(3).id().clone();
        let tell = Some(FractionalScaleChange::Tell {
            surface: surface.clone(),
        });
        assert_eq!(get(&mut module, 4, 3), tell);
        assert_eq!(module.object_of(&surface), Some(object(4).id()));

        let again = get(&mut module, 5, 3);
        let Some(FractionalScaleChange::PostError(error)) = again else {
            panic!("an error, not {again:?}");
        };
        assert_eq!(&error.object, object(2).id());
        assert_eq!(error.code, ManagerError::FractionalScaleExists as u32);
        // The object refused is not the surface's: it goes without taking anything away.
        module.object_destroyed(object(5).id());
        assert_eq!(module.object_of(&surface), Some(object(4).id()));

        module.object_destroyed(object(4).id());
        assert_eq!(module.object_of(&surface), None);
        assert_eq!(get(&mut module, 6, 3), tell);
    }

    #[test]
    fn a_surface_follows_its_scale_until_it_goes() {
        let mut module = FractionalScale::default();
        let surface = object(3).id().clone();
        assert!(!module.is_followed_by(&surface));
        get(&mut module, 4, 3);
        module.object_destroyed(object(4).id());
        assert!(module.is_followed_by(&surface));

        get(&mut module, 5, 3);
        module.surface_destroyed(&surface);
        assert!(!module.is_followed_by(&surface));
        module.object_destroyed(object(5).id());
        assert_eq!(module.records(), (0, 0));
    }
}
