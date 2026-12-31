//! `xdg-activation-v1` (version 1): requests, errors and the small dispatch trait implemented by the
//! core. Its one event gives a client the token that it asked.

use crate::{NewObject, ObjectHandle, ObjectId, ProtocolError, Serial};

/// The version of `xdg_activation_v1` Yuna offers.
pub const VERSION: u32 = 1;

/// Marker type for a newly created `xdg_activation_token_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenInterface;

/// Protocol errors on `xdg_activation_token_v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum TokenError {
    /// Something other than its destruction was asked of an object already committed.
    AlreadyUsed = 0,
}

impl TokenError {
    /// Builds a [`ProtocolError`] posted on `object`.
    pub fn on(self, object: ObjectId, message: &'static str) -> ProtocolError {
        ProtocolError::new(object, self as u32, message)
    }
}

/// Requests on `xdg_activation_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivationRequest {
    /// The client destroys its handle of the global.
    Destroy,
    /// Make an object to ask a token with.
    GetActivationToken {
        /// The newly created `xdg_activation_token_v1`.
        id: NewObject<TokenInterface>,
    },
    /// Activate a window.
    Activate {
        /// The token, as the client gives it: any text.
        token: String,
        /// The `wl_surface` of the window.
        surface: ObjectId,
    },
}

/// Requests on `xdg_activation_token_v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenRequest {
    /// The client destroys the object; the token it gave lives on.
    Destroy,
    /// The event of the seat that the client answers. The seat it names is left out: each Yuna has
    /// one.
    SetSerial {
        /// That event's.
        serial: Serial,
    },
    /// The program to be activated.
    SetAppId {
        /// Its id.
        app_id: String,
    },
    /// The surface that asks for the activation.
    SetSurface {
        /// The `wl_surface`.
        surface: ObjectId,
    },
    /// Ask the token.
    Commit,
}

/// Small dispatch trait for `xdg-activation-v1`, implemented by the core.
///
/// Each request is validated by the protocol module and its resulting changes are applied before
/// the trait method returns, so that a `wl_display.sync` following the request observes them.
pub trait ActivationDispatch {
    /// Handles a request on an `xdg_activation_v1`.
    fn activation_request(&mut self, object: &ObjectHandle, request: ActivationRequest);

    /// Handles a request on an `xdg_activation_token_v1`.
    fn activation_token_request(&mut self, object: &ObjectHandle, request: TokenRequest);

    /// Called when an `xdg_activation_token_v1` is destroyed, by request or as its client left.
    fn activation_token_destroyed(&mut self, object: &ObjectId);
}
