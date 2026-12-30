//! Who asked a tool's call, and gets its answer: MCP's client, or a script through the seat's IPC
//! socket. The tools do the same for both; only the way back differs.

use serde_json::Value;

use super::protocol::Revision;

/// Who asked a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asker {
    /// MCP's client, through this request, which speaks this revision.
    Client { id: Value, revision: Revision },
    /// A script, through the connection of this key to the seat's IPC socket, which asks one call
    /// at a time.
    Script(u64),
}

impl Asker {
    /// The request's id, which MCP's reply echoes and a reservation counts; null for a script,
    /// whose reply names none.
    pub fn id(&self) -> &Value {
        match self {
            Asker::Client { id, .. } => id,
            Asker::Script(_) => &Value::Null,
        }
    }

    /// Whether it is `other`'s call: the same request of MCP's client, whatever the revision that
    /// cancelled it speaks, or the same connection.
    pub fn is_of(&self, other: &Asker) -> bool {
        match (self, other) {
            (Asker::Client { id, .. }, Asker::Client { id: other, .. }) => id == other,
            (Asker::Script(key), Asker::Script(other)) => key == other,
            _ => false,
        }
    }
}
