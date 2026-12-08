//! What a program can ask of the client.

use ferris_luanti::command::ReplyTiming;
use ferris_luanti::path::PathOptions;
use ferris_luanti::physics::WalkInput;
use ferris_luanti::proto::wire::{V3f, V3s16};
use ferris_luanti::session::Keys;
use serde::{Deserialize, Serialize};

/// Something to do or to read. In JSON, `"State"` or
/// `{"SendChat": {"text": "hi"}}`. Positions are nodes, and times seconds.
///
/// Requests are done one at a time: one that takes long, such as
/// [`GoTo`](Self::GoTo), keeps the others waiting, though events keep coming.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub enum Request {
    /// Says something in chat.
    SendChat {
        /// What to say.
        text: String,
    },
    /// Sends a chat command, without the `/`.
    SendCommand {
        /// The command's name.
        command: String,
        /// What follows it.
        #[serde(default)]
        args: String,
    },
    /// Sends a command and collects what the server says back.
    RunCommand {
        /// The command's name.
        command: String,
        /// What follows it.
        #[serde(default)]
        args: String,
        /// How long to wait for the answer.
        #[serde(default)]
        timing: ReplyTiming,
    },
    /// Reads the server's list of commands.
    ListCommands {
        /// How long to wait for each answer.
        #[serde(default)]
        timing: ReplyTiming,
    },
    /// Puts the player somewhere, which the server may not accept.
    SetPosition {
        /// Where.
        position: V3f,
    },
    /// Moves the player for one step with the library's physics.
    Walk {
        /// What is held.
        input: WalkInput,
        /// How long the step is.
        dt: f32,
    },
    /// Finds a way on foot to a node: the nodes to walk through.
    FindPath {
        /// Where to go.
        to: V3s16,
        /// How the search may move.
        #[serde(default)]
        options: PathOptions,
    },
    /// Walks along a way from [`FindPath`](Self::FindPath).
    WalkPath {
        /// The nodes to walk through.
        path: Vec<V3s16>,
        /// How long it may take.
        limit: f64,
    },
    /// Finds a way to a node and walks it.
    GoTo {
        /// Where to go.
        to: V3s16,
        /// How the search may move.
        #[serde(default)]
        options: PathOptions,
        /// How long the walk may take.
        limit: f64,
    },
    /// Turns the player.
    SetLook {
        /// Degrees, down being positive.
        pitch: f32,
        /// Degrees.
        yaw: f32,
    },
    /// Turns the player to look at a node.
    LookAt {
        /// The node.
        pos: V3s16,
    },
    /// Changes how far the server sends the map.
    SetViewRange {
        /// Blocks of 16 nodes.
        blocks: u8,
    },
    /// Says which keys are held, as the server sees them.
    SetHeldKeys {
        /// The keys.
        keys: Keys,
    },
    /// Where the session is: joined, denied and so on.
    State,
    /// The player: position, look, health and the rest.
    Player,
    /// Leaves the server. Nothing more can be asked afterwards.
    Disconnect,
}
