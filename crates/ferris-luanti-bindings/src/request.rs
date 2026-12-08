//! What a program can ask of the client.

use serde::{Deserialize, Serialize};

/// Something to do or to read. In JSON, `"State"` or
/// `{"SendChat": {"text": "hi"}}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub enum Request {
    /// Says something in chat.
    SendChat {
        /// What to say.
        text: String,
    },
    /// Where the session is: joined, denied and so on.
    State,
    /// The player: position, look, health and the rest.
    Player,
    /// Leaves the server. Nothing more can be asked afterwards.
    Disconnect,
}
