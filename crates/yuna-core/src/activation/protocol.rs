//! `xdg-activation-v1`, a protocol module in Yuna's own shape
//! ([the rules](../../../../docs/rules/protocol-modules.md)): the tokens being asked, and those given.
//!
//! - **Every token asked is given**, as the protocol requires; how it was asked is kept with it, and
//!   says what it is worth ([`TokenOrigin::is_valid_at`]).
//! - **A token is used once**, by whoever names it: that is how a launcher hands it to the program it
//!   starts. It is 128 random bits, which no other program guesses.
//! - **A token is kept until it is used or pushed out** by newer ones: at most
//!   [`MAX_KEPT_TOKENS_PER_CLIENT`] of one client, and [`MAX_KEPT_TOKENS_OF_CLIENTS_GONE`] of all those
//!   that left. No timer forgets it, so that nothing runs at rest: one expired is still known, and
//!   marks its window urgent.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::time::Duration;

use yuna_wayland::activation::{ActivationRequest, TokenError, TokenRequest};
use yuna_wayland::{ClientId, ObjectHandle, ObjectId, ProtocolError, Serial};

/// How long a valid token stays valid after it was asked, on Yuna's clock.
pub const TOKEN_LIFETIME: Duration = Duration::from_secs(10);

/// The most tokens kept for one client: past it, a new one pushes out that client's oldest, so that a
/// client asking tokens in a loop can neither fill memory nor push out another's.
const MAX_KEPT_TOKENS_PER_CLIENT: usize = 64;

/// The most tokens kept for clients that have left, all together. A launcher's token outlives
/// its launcher, as the program it starts reads it after; but a client that connects again and
/// again, asking its 64 each time, would otherwise grow them without end. Past it the oldest of
/// clients gone is forgotten: four launchers' worth, far more than programs start at once.
pub const MAX_KEPT_TOKENS_OF_CLIENTS_GONE: usize = 256;

/// What this module reads of the core.
pub(crate) trait ActivationView {
    /// The time on Yuna's clock.
    fn now(&self) -> Duration;

    /// Whether `serial` is of what the user did last on `surface`, which is still there.
    fn answers_the_user(&self, serial: Serial, surface: &ObjectId) -> bool;

    /// Whether `client` has left.
    fn has_left(&self, client: &ClientId) -> bool;

    /// A token that no program guesses; none if the kernel gives nothing random.
    fn new_token(&self) -> Option<Token>;
}

/// What the core is to do, before the request returns.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ActivationChange {
    /// End a client for a protocol error.
    PostError(ProtocolError),
    /// Give the token that `object` asked.
    Give { object: ObjectId, token: Token },
    /// Activate the window of `surface`, asked with a token of this origin.
    Activate {
        surface: ObjectId,
        origin: TokenOrigin,
    },
}

/// A token. Its text is 32 hexadecimal digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Token(pub u128);

impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:032x}", self.0)
    }
}

impl Token {
    /// The token whose text is `text`, which a client chose: none for any other text, though a
    /// number may be read in it.
    fn read(text: &str) -> Option<Token> {
        let token = Token(u128::from_str_radix(text, 16).ok()?);
        (token.to_string() == text).then_some(token)
    }
}

/// When and how a token was asked: also kept for a window whose activation waits for its mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TokenOrigin {
    /// When it was asked, on Yuna's clock.
    asked_at: Duration,
    /// Whether it was asked for a surface that lived, with the serial of what the user did there.
    asked_validly: bool,
}

impl TokenOrigin {
    /// Whether an activation with this token at `now` may take the focus: asked validly, less
    /// than [`TOKEN_LIFETIME`] before `now`.
    pub(crate) fn is_valid_at(&self, now: Duration) -> bool {
        self.asked_validly && now < self.asked_at.saturating_add(TOKEN_LIFETIME)
    }
}

/// A client's `xdg_activation_token_v1` that something was asked of.
#[derive(Debug)]
enum Asked {
    /// Its token is not asked yet.
    Making {
        serial: Option<Serial>,
        surface: Option<ObjectId>,
    },
    /// Its token was given: all it can do is go.
    Given,
}

/// The activation tokens of every client.
#[derive(Debug, Default)]
pub(crate) struct Activation {
    /// The objects that something was asked of, until they go.
    asked: HashMap<ObjectId, Asked>,
    /// The tokens given and not used, by the client that asked them, the oldest first. No client has
    /// an empty list.
    kept: HashMap<ClientId, VecDeque<(Token, TokenOrigin)>>,
}

impl Activation {
    pub(crate) fn handle_request(
        &mut self,
        request: ActivationRequest,
    ) -> Option<ActivationChange> {
        match request {
            // Nothing is kept of an object before something is asked of it.
            ActivationRequest::Destroy | ActivationRequest::GetActivationToken { .. } => None,
            ActivationRequest::Activate { token, surface } => {
                let origin = self.take(&token)?;
                Some(ActivationChange::Activate { surface, origin })
            }
        }
    }

    pub(crate) fn handle_token_request(
        &mut self,
        view: &impl ActivationView,
        object: &ObjectHandle,
        request: TokenRequest,
    ) -> Option<ActivationChange> {
        if request == TokenRequest::Destroy {
            return None;
        }
        let asked = self
            .asked
            .entry(object.id().clone())
            .or_insert(Asked::Making {
                serial: None,
                surface: None,
            });
        let Asked::Making { serial, surface } = asked else {
            return Some(ActivationChange::PostError(TokenError::AlreadyUsed.on(
                object.id().clone(),
                "the activation token was already asked",
            )));
        };
        match request {
            TokenRequest::SetSerial { serial: named } => *serial = Some(named),
            TokenRequest::SetSurface { surface: named } => *surface = Some(named),
            // The window activated names its own program.
            TokenRequest::SetAppId { .. } | TokenRequest::Destroy => {}
            TokenRequest::Commit => {
                let asked_validly = serial
                    .zip(surface.as_ref())
                    .is_some_and(|(serial, surface)| view.answers_the_user(serial, surface));
                *asked = Asked::Given;
                let origin = TokenOrigin {
                    asked_at: view.now(),
                    asked_validly,
                };
                let token = self.give(view, object.client(), origin);
                return Some(ActivationChange::Give {
                    object: object.id().clone(),
                    token,
                });
            }
        }
        None
    }

    /// An `xdg_activation_token_v1` went, by request or with its client.
    pub(crate) fn object_destroyed(&mut self, object: &ObjectId) {
        self.asked.remove(object);
    }

    /// How many objects it keeps a record of.
    pub(crate) fn objects(&self) -> usize {
        self.asked.len()
    }

    /// The origin of the token whose text is `text`, if Yuna gave it and it was not used: it is now.
    ///
    /// It reads every token kept, which nearly always are a few: at worst 64 for each of a seat's 256
    /// clients, and those of clients gone.
    pub(crate) fn take(&mut self, text: &str) -> Option<TokenOrigin> {
        let token = Token::read(text)?;
        let (client, at) = self.kept.iter().find_map(|(client, tokens)| {
            let at = tokens.iter().position(|(kept, _)| *kept == token)?;
            Some((client.clone(), at))
        })?;
        let tokens = self.kept.get_mut(&client)?;
        let (_, origin) = tokens.remove(at)?;
        if tokens.is_empty() {
            self.kept.remove(&client);
        }
        Some(origin)
    }

    /// A new token for `client`, kept with its `origin` in the place of what it pushes out.
    fn give(
        &mut self,
        view: &impl ActivationView,
        client: &ClientId,
        origin: TokenOrigin,
    ) -> Token {
        self.forget_oldest_of_clients_gone(view);
        let Some(token) = view.new_token() else {
            // It must be given one: this one, not kept, does nothing.
            return Token(0);
        };
        let tokens = self.kept.entry(client.clone()).or_default();
        if tokens.len() >= MAX_KEPT_TOKENS_PER_CLIENT {
            tokens.pop_front();
        }
        tokens.push_back((token, origin));
        token
    }

    /// Forgets the oldest tokens of clients that have left, until they are
    /// [`MAX_KEPT_TOKENS_OF_CLIENTS_GONE`] at most.
    fn forget_oldest_of_clients_gone(&mut self, view: &impl ActivationView) {
        let mut of_gone: Vec<(Duration, ClientId)> = Vec::new();
        for (client, tokens) in &self.kept {
            if view.has_left(client) {
                let asked = tokens.iter();
                of_gone.extend(asked.map(|(_, origin)| (origin.asked_at, client.clone())));
            }
        }
        let Some(past) = of_gone.len().checked_sub(MAX_KEPT_TOKENS_OF_CLIENTS_GONE) else {
            return;
        };
        of_gone.sort_by_key(|(asked_at, _)| *asked_at);
        // Each client's own are in the order they were asked: its oldest is its first.
        for (_, client) in &of_gone[..past] {
            if let Some(tokens) = self.kept.get_mut(client) {
                tokens.pop_front();
                if tokens.is_empty() {
                    self.kept.remove(client);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
