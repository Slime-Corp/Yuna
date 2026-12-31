//! The adaptor of `ext-session-lock-v1`.

use wayland_protocols::ext::session_lock::v1::server::{
    ext_session_lock_manager_v1::{self, ExtSessionLockManagerV1},
    ext_session_lock_surface_v1::{self, ExtSessionLockSurfaceV1},
    ext_session_lock_v1::{self, ExtSessionLockV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Adaptor, Display, Global, handle_of};
use crate::session_lock::{
    Configure, LockEvent, LockInterface, LockRequest, LockSurfaceInterface, LockSurfaceRequest,
    ManagerRequest, SessionLockDispatch, VERSION,
};
use crate::{NewObject, ObjectId, Serial};

impl Display {
    /// Sends an event of the lock `object`; ignored if it is already gone.
    pub fn send_lock_event(&self, object: &ObjectId, event: LockEvent) {
        let raw = object.raw().cloned();
        let Some(Ok(lock)) = raw.map(|raw| ExtSessionLockV1::from_id(&self.handle, raw)) else {
            return;
        };
        match event {
            LockEvent::Locked => lock.locked(),
            LockEvent::Finished => lock.finished(),
        }
    }

    /// Tells the lock surface `object` the size it must have; ignored if it is already gone.
    pub fn configure_lock_surface(&self, object: &ObjectId, configure: Configure) {
        let raw = object.raw().cloned();
        let surface = raw.map(|raw| ExtSessionLockSurfaceV1::from_id(&self.handle, raw));
        if let Some(Ok(surface)) = surface {
            surface.configure(configure.serial.0, configure.width, configure.height);
        }
    }
}

/// Creates the `ext_session_lock_manager_v1` global on `display`, shown only to clients for which
/// `can_view` returns `true`.
pub fn create_session_lock_global<D>(
    display: &DisplayHandle,
    can_view: impl Fn(&Client) -> bool + Send + Sync + 'static,
) where
    D: GlobalDispatch<ExtSessionLockManagerV1, Global> + 'static,
{
    display.create_global::<D, ExtSessionLockManagerV1, _>(VERSION, Global::shown_where(can_view));
}

impl<D> GlobalDispatch<ExtSessionLockManagerV1, Global, D> for Adaptor
where
    D: SessionLockDispatch + Dispatch<ExtSessionLockManagerV1, ()> + 'static,
{
    fn bind(
        _state: &mut D,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ExtSessionLockManagerV1>,
        _global: &Global,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, global: &Global) -> bool {
        global.is_shown_to(&client)
    }
}

impl<D> Dispatch<ExtSessionLockManagerV1, (), D> for Adaptor
where
    D: SessionLockDispatch + Dispatch<ExtSessionLockV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ExtSessionLockManagerV1,
        request: ext_session_lock_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            ext_session_lock_manager_v1::Request::Destroy => ManagerRequest::Destroy,
            ext_session_lock_manager_v1::Request::Lock { id } => {
                let new = data_init.init(id, ());
                ManagerRequest::Lock {
                    id: NewObject::<LockInterface>::new(handle_of(client, &new)),
                }
            }
            _ => return,
        };
        state.lock_manager_request(&handle_of(client, resource), request);
    }
}

impl<D> Dispatch<ExtSessionLockV1, (), D> for Adaptor
where
    D: SessionLockDispatch + Dispatch<ExtSessionLockSurfaceV1, ()> + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ExtSessionLockV1,
        request: ext_session_lock_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            ext_session_lock_v1::Request::Destroy => LockRequest::Destroy,
            ext_session_lock_v1::Request::GetLockSurface {
                id,
                surface,
                output,
            } => {
                let new = data_init.init(id, ());
                LockRequest::GetLockSurface {
                    id: NewObject::<LockSurfaceInterface>::new(handle_of(client, &new)),
                    surface: ObjectId::from_raw(surface.id()),
                    output: ObjectId::from_raw(output.id()),
                }
            }
            ext_session_lock_v1::Request::UnlockAndDestroy => LockRequest::UnlockAndDestroy,
            _ => return,
        };
        state.lock_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: wayland_server::backend::ClientId,
        resource: &ExtSessionLockV1,
        _data: &(),
    ) {
        state.lock_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

impl<D> Dispatch<ExtSessionLockSurfaceV1, (), D> for Adaptor
where
    D: SessionLockDispatch + 'static,
{
    fn request(
        state: &mut D,
        client: &Client,
        resource: &ExtSessionLockSurfaceV1,
        request: ext_session_lock_surface_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
        let request = match request {
            ext_session_lock_surface_v1::Request::Destroy => LockSurfaceRequest::Destroy,
            ext_session_lock_surface_v1::Request::AckConfigure { serial } => {
                LockSurfaceRequest::AckConfigure {
                    serial: Serial(serial),
                }
            }
            _ => return,
        };
        state.lock_surface_request(&handle_of(client, resource), request);
    }

    fn destroyed(
        state: &mut D,
        _client: wayland_server::backend::ClientId,
        resource: &ExtSessionLockSurfaceV1,
        _data: &(),
    ) {
        state.lock_surface_destroyed(&ObjectId::from_raw(resource.id()));
    }
}

/// Wires the session lock's three interfaces on `$state` through [`Adaptor`], so that `$state` only
/// implements [`SessionLockDispatch`].
#[macro_export]
macro_rules! delegate_session_lock {
    ($state:ty) => {
        $crate::__delegate!($state, global ExtSessionLockManagerV1, $crate::Global);
        $crate::__delegate!($state, object ExtSessionLockManagerV1);
        $crate::__delegate!($state, object ExtSessionLockV1);
        $crate::__delegate!($state, object ExtSessionLockSurfaceV1);
    };
}
