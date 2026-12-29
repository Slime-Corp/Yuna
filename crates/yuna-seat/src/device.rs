//! What makes an input.

use yuna_types::ClientId;

/// On whose behalf an input is made. It goes with the input to the end of the chain, and each press
/// keeps it ([`Action`](crate::Action)), so that a right may one day depend on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Origin {
    /// A person's, by a device of theirs.
    Person,
    /// An agent's, through Yuna's own tools.
    Agent,
    /// A client's, through a virtual device it made.
    Client(ClientId),
}

/// A device: what holds a key or a button until it lets it go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Device {
    /// On whose behalf it acts.
    pub origin: Origin,
    /// Its number among the devices of that origin, which the core gives.
    pub number: u64,
}
