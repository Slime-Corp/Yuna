//! Core Wayland handle and protocol error types exposed to protocol modules.

use std::fmt;
use std::marker::PhantomData;

/// An opaque handle identifying a connected Wayland client.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ClientId(ClientIdInner);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ClientIdInner {
    Wayland(wayland_server::backend::ClientId),
    Synthetic(u64),
}

impl ClientId {
    /// Wraps a `wayland-server` client id.
    #[doc(hidden)]
    pub fn from_raw(id: wayland_server::backend::ClientId) -> ClientId {
        ClientId(ClientIdInner::Wayland(id))
    }

    /// Returns the underlying `wayland-server` client id, or `None` for a synthetic test id.
    #[doc(hidden)]
    pub fn raw(&self) -> Option<&wayland_server::backend::ClientId> {
        match &self.0 {
            ClientIdInner::Wayland(id) => Some(id),
            ClientIdInner::Synthetic(_) => None,
        }
    }

    /// A synthetic client id for unit tests that run without a Wayland display.
    pub fn synthetic(id: u64) -> ClientId {
        ClientId(ClientIdInner::Synthetic(id))
    }
}

/// An opaque handle identifying a Wayland protocol object across all clients.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ObjectId(ObjectIdInner);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ObjectIdInner {
    Wayland(wayland_server::backend::ObjectId),
    Synthetic { client: u64, id: u32 },
}

impl ObjectId {
    /// Wraps a `wayland-server` object id.
    #[doc(hidden)]
    pub fn from_raw(id: wayland_server::backend::ObjectId) -> ObjectId {
        ObjectId(ObjectIdInner::Wayland(id))
    }

    /// Returns the underlying `wayland-server` object id, or `None` for a synthetic test id.
    #[doc(hidden)]
    pub fn raw(&self) -> Option<&wayland_server::backend::ObjectId> {
        match &self.0 {
            ObjectIdInner::Wayland(id) => Some(id),
            ObjectIdInner::Synthetic { .. } => None,
        }
    }

    /// A synthetic object id for unit tests that run without a Wayland display.
    pub fn synthetic(client: u64, id: u32) -> ObjectId {
        ObjectId(ObjectIdInner::Synthetic { client, id })
    }

    /// Whether the two are objects of one client.
    pub fn same_client_as(&self, other: &ObjectId) -> bool {
        match (&self.0, &other.0) {
            (ObjectIdInner::Wayland(one), ObjectIdInner::Wayland(other)) => {
                one.same_client_as(other)
            }
            (
                ObjectIdInner::Synthetic { client: one, .. },
                ObjectIdInner::Synthetic { client: other, .. },
            ) => one == other,
            _ => false,
        }
    }

    /// The 32-bit object id in its client's namespace.
    pub fn protocol_id(&self) -> u32 {
        match &self.0 {
            ObjectIdInner::Wayland(id) => id.protocol_id(),
            ObjectIdInner::Synthetic { id, .. } => *id,
        }
    }
}

/// A Wayland protocol serial number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Serial(pub u32);

impl fmt::Display for Serial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A protocol object handle as seen when handling a request: its client, its id and its bound
/// interface version.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ObjectHandle {
    client: ClientId,
    id: ObjectId,
    version: u32,
}

impl ObjectHandle {
    /// Creates a handle from its client, object id and interface version.
    pub fn new(client: ClientId, id: ObjectId, version: u32) -> ObjectHandle {
        ObjectHandle {
            client,
            id,
            version,
        }
    }

    /// Creates a synthetic handle for unit tests that run without a Wayland display.
    pub fn synthetic(client: u64, id: u32, version: u32) -> ObjectHandle {
        ObjectHandle {
            client: ClientId::synthetic(client),
            id: ObjectId::synthetic(client, id),
            version,
        }
    }

    /// The client that owns this object.
    pub fn client(&self) -> &ClientId {
        &self.client
    }

    /// The object's unique handle.
    pub fn id(&self) -> &ObjectId {
        &self.id
    }

    /// The interface version the client bound this object at.
    pub fn version(&self) -> u32 {
        self.version
    }
}

/// A newly created Wayland object of interface `I`, already initialized by the adaptor so that no
/// state lives in `wayland-server`.
#[derive(Debug)]
pub struct NewObject<I> {
    handle: ObjectHandle,
    _interface: PhantomData<fn() -> I>,
}

impl<I> Clone for NewObject<I> {
    fn clone(&self) -> Self {
        NewObject {
            handle: self.handle.clone(),
            _interface: PhantomData,
        }
    }
}

impl<I> PartialEq for NewObject<I> {
    fn eq(&self, other: &Self) -> bool {
        self.handle == other.handle
    }
}

impl<I> Eq for NewObject<I> {}

impl<I> NewObject<I> {
    /// Wraps the handle of a newly initialized object.
    pub fn new(handle: ObjectHandle) -> NewObject<I> {
        NewObject {
            handle,
            _interface: PhantomData,
        }
    }

    /// Its handle.
    pub fn handle(&self) -> &ObjectHandle {
        &self.handle
    }

    /// Consumes the wrapper and returns its handle.
    pub fn into_handle(self) -> ObjectHandle {
        self.handle
    }

    /// The client that created this object.
    pub fn client(&self) -> &ClientId {
        self.handle.client()
    }

    /// Its unique object id.
    pub fn id(&self) -> &ObjectId {
        self.handle.id()
    }

    /// The interface version it was created at.
    pub fn version(&self) -> u32 {
        self.handle.version()
    }
}

/// A protocol error to post on a client's object, which disconnects that client alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolError {
    /// The object on which the protocol error is posted.
    pub object: ObjectId,
    /// The interface-specific error code.
    pub code: u32,
    /// Human-readable reason sent in `wl_display.error`.
    pub message: &'static str,
}

impl ProtocolError {
    /// Creates a protocol error for `object` with `code` and `message`.
    pub fn new(object: ObjectId, code: u32, message: &'static str) -> ProtocolError {
        ProtocolError {
            object,
            code,
            message,
        }
    }
}
