//! Who asked a tool's call, and gets its answer.

use serde_json::Value;

use super::protocol::Revision;

/// Who asked a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asker {
    /// MCP's client, through this request, which speaks this revision.
    Client { id: Value, revision: Revision },
}

impl Asker {
    /// The request's id, which the reply echoes and a reservation counts.
    pub fn id(&self) -> &Value {
        match self {
            Asker::Client { id, .. } => id,
        }
    }

    /// Whether it is MCP's client through request `id`.
    pub fn is_request(&self, id: &Value) -> bool {
        matches!(self, Asker::Client { id: asked, .. } if asked == id)
    }
}
