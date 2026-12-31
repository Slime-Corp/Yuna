//! `xdg-activation-v1`: a client asks a token, then asks with it that a window be activated, as a
//! launcher does for the program it starts
//! ([ADR-0026](../../../docs/adr/0026-real-clients-in-the-layout.md)).
//!
//! A token is valid when it was asked for a surface of its client, with a serial the seat sent
//! there: the last keyboard `enter` or key press while the seat's keyboard is on that surface, or
//! a button press on the surface's window. A valid token lasts [`TOKEN_LIFETIME`] on Yuna's clock
//! and is used once, with xdg-activation or as an X11 window's startup id. A token asked otherwise
//! is still given, since the protocol requires one, but is not valid.
//!
//! An activation with a valid token asks the layout ([`Layout::request_activation`]): the window
//! takes the focus at the next refresh, unless a fullscreen window holds the screen.
//! Refused, or with a token that is not valid, the window is marked urgent and nothing else
//! changes, so that no program takes a game's screen; a token that Yuna does not keep does nothing at
//! all. Urgent is the compositor's state, kept on
//! the toplevel: it ends when the window gets its seat's focus, or closes. A request for a
//! toplevel not mapped yet waits for its mapping, and is judged then: a token that expired
//! meanwhile only marks the window urgent.
//!
//! The requests and the tokens are `protocol.rs`'s; what an activation does is here.
//!
//! [`Layout::request_activation`]: yuna_layout::Layout::request_activation

mod protocol;

use std::time::Duration;

use yuna_motion::Change;
use yuna_types::WindowId;
use yuna_wayland::activation::{ActivationDispatch, ActivationRequest, TokenRequest};
use yuna_wayland::{ClientId, Display, ObjectHandle, ObjectId, Serial};

use crate::command::refusal;
use crate::state::State;
pub(crate) use protocol::{Activation, TokenOrigin};
use protocol::{ActivationChange, ActivationView, Token};
pub use protocol::{MAX_KEPT_TOKENS_OF_CLIENTS_GONE, TOKEN_LIFETIME};

impl ActivationView for State {
    fn now(&self) -> Duration {
        self.clock.now()
    }

    fn answers_the_user(&self, serial: Serial, surface: &ObjectId) -> bool {
        self.wl_surface_of(surface)
            .is_some_and(|surface| State::answers_the_user(self, serial.0, &surface))
    }

    fn has_left(&self, client: &ClientId) -> bool {
        client.raw().is_none_or(|client| {
            let backend = self.display_handle.backend_handle();
            backend.get_client_data(client.clone()).is_err()
        })
    }

    fn new_token(&self) -> Option<Token> {
        let mut bytes = [0; 16];
        match yuna_process::fill_random(&mut bytes) {
            Ok(()) => Some(Token(u128::from_ne_bytes(bytes))),
            Err(error) => {
                tracing::warn!(%error, "an activation token is given that activates nothing");
                None
            }
        }
    }
}

impl ActivationDispatch for State {
    fn activation_request(&mut self, _: &ObjectHandle, request: ActivationRequest) {
        let change = self.activation.handle_request(request);
        self.apply_activation_change(change);
    }

    fn activation_token_request(&mut self, object: &ObjectHandle, request: TokenRequest) {
        // Lent out, so that it can read the rest of the state.
        let mut activation = std::mem::take(&mut self.activation);
        let change = activation.handle_token_request(self, object, request);
        self.activation = activation;
        self.apply_activation_change(change);
    }

    fn activation_token_destroyed(&mut self, object: &ObjectId) {
        self.activation.object_destroyed(object);
    }
}

yuna_wayland::delegate_activation!(State);

impl State {
    fn apply_activation_change(&mut self, change: Option<ActivationChange>) {
        let display = || Display::from_wayland(self.display_handle.clone());
        match change {
            None => {}
            Some(ActivationChange::PostError(error)) => display().post_error(&error),
            Some(ActivationChange::Give { object, token }) => {
                display().send_activation_token(&object, token.to_string());
            }
            Some(ActivationChange::Activate { surface, origin }) => {
                self.activate_surface(&surface, origin);
            }
        }
    }

    /// An activation of the window of `surface`, asked with a token of this `origin`.
    fn activate_surface(&mut self, surface: &ObjectId, origin: TokenOrigin) {
        let toplevel = surface.raw().and_then(|raw| self.toplevels.get_mut(raw));
        let Some(toplevel) = toplevel else {
            tracing::debug!("an activation of a surface that is not a toplevel is ignored");
            return;
        };
        match toplevel.window {
            Some(window) => self.activate(window, origin),
            // Judged when it maps (`shell.rs`), by when its token was asked.
            None => toplevel.waiting_activation = Some(origin),
        }
    }

    /// An activation of a mapped window with `token`: the layout decides if the token is valid
    /// now; refused, or without a valid token, the window is urgent.
    pub(crate) fn activate(&mut self, window: WindowId, token: TokenOrigin) {
        if token.is_valid_at(self.clock.now()) {
            match self.layout.request_activation(window) {
                Ok(true) => {
                    self.mark_layout_changed(Change::Animated);
                    return;
                }
                Ok(false) => {
                    tracing::debug!(window = window.0, "a fullscreen window holds the screen");
                }
                Err(error) => {
                    tracing::debug!(error = %refusal(error), window = window.0, "activation refused")
                }
            }
        }
        self.mark_urgent(window);
    }

    /// The origin of the token whose text is `token`, if Yuna gave it and it was not used: it is now.
    /// An X11 window's `_NET_STARTUP_ID` may name one (`xwayland/windows.rs`).
    pub(crate) fn take_activation_token(&mut self, token: &str) -> Option<TokenOrigin> {
        self.activation.take(token)
    }

    /// Whether `window` is urgent: an activation of it was refused, or came without a valid
    /// token, and it has not had the seat's focus since.
    pub(crate) fn is_urgent(&self, window: WindowId) -> bool {
        self.windows
            .get(&window)
            .and_then(|surface| self.toplevels.get(surface))
            .is_some_and(|toplevel| toplevel.urgent)
    }

    /// Ends the urgency of the window the seat focuses: it has its user's attention.
    pub(crate) fn clear_urgency_of_focused(&mut self) {
        let focused = self
            .layout
            .focused(self.seat_id())
            .and_then(|window| self.windows.get(&window));
        if let Some(toplevel) = focused.and_then(|surface| self.toplevels.get_mut(surface)) {
            toplevel.urgent = false;
        }
    }

    /// Marks `window` urgent, unless it has the seat's focus.
    pub(crate) fn mark_urgent(&mut self, window: WindowId) {
        // A window that has the seat's focus already needs no one's attention.
        if self.layout.focused(self.seat_id()) == Some(window) {
            return;
        }
        let toplevel = self
            .windows
            .get(&window)
            .and_then(|surface| self.toplevels.get_mut(surface));
        if let Some(toplevel) = toplevel {
            toplevel.urgent = true;
            tracing::debug!(window = window.0, "window marked urgent");
        }
    }
}
