//! What a program can ask of the client.

use ferris_luanti::command::ReplyTiming;
use ferris_luanti::path::PathOptions;
use ferris_luanti::physics::WalkInput;
use ferris_luanti::proto::formspec::Submission;
use ferris_luanti::proto::inventory::InventoryAction;
use ferris_luanti::proto::message::{InteractAction, PointedThing};
use ferris_luanti::proto::wire::{V3f, V3s16};
use ferris_luanti::session::Keys;
use serde::{Deserialize, Serialize};

use crate::FormStep;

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
    /// Selects a slot of the hotbar.
    SetWieldIndex {
        /// The slot, from 0.
        slot: u16,
    },
    /// Holds an item the player has: the slot it is in.
    WieldItem {
        /// The item's name.
        item: String,
    },
    /// Any interaction, as the protocol has it.
    Interact {
        /// What is done.
        action: InteractAction,
        /// What is pointed at.
        pointed: PointedThing,
    },
    /// Digs a node, taking the time it takes: what digging it is like.
    Dig {
        /// The node.
        pos: V3s16,
    },
    /// Starts digging a node.
    StartDigging {
        /// The node.
        pos: V3s16,
        /// The empty node on the side pointed at.
        above: V3s16,
    },
    /// Says a node has been dug.
    FinishDigging {
        /// The node.
        pos: V3s16,
        /// The empty node on the side pointed at.
        above: V3s16,
    },
    /// Gives up digging.
    StopDigging,
    /// Places what is wielded.
    Place {
        /// The node pointed at.
        under: V3s16,
        /// The empty node on the side pointed at.
        above: V3s16,
        /// Whether the sneak key is held while doing it.
        #[serde(default)]
        sneaking: bool,
    },
    /// Looks at a node and punches it.
    PunchNode {
        /// The node.
        pos: V3s16,
    },
    /// Looks at a node and right-clicks it.
    RightClick {
        /// The node.
        pos: V3s16,
    },
    /// Punches an object.
    Punch {
        /// The object.
        object_id: u16,
    },
    /// Right-clicks an object.
    InteractObject {
        /// The object.
        object_id: u16,
    },
    /// Uses what is wielded, as the left button does.
    UseItem {
        /// What is pointed at.
        pointed: PointedThing,
        /// Whether the sneak key is held while doing it.
        #[serde(default)]
        sneaking: bool,
    },
    /// Right-clicks the air with what is wielded.
    Activate,
    /// Moves, drops or crafts, between any inventories.
    InventoryAction {
        /// What to do.
        action: InventoryAction,
    },
    /// Moves items between the player's own slots.
    MoveItems {
        /// How many, or 0 for all.
        count: u16,
        /// The list taken from.
        from_list: String,
        /// The slot taken from.
        from_index: u32,
        /// The list put into.
        to_list: String,
        /// The slot put into.
        to_index: u32,
    },
    /// Drops items from the player's inventory.
    DropItems {
        /// How many, or 0 for all.
        count: u16,
        /// The list taken from.
        from_list: String,
        /// The slot taken from.
        from_index: u32,
    },
    /// Crafts what the craft grid makes.
    Craft {
        /// How many times, or 0 for all.
        count: u16,
    },
    /// Comes back after dying.
    Respawn,
    /// Reads a form the server showed: its elements and what can be done.
    OpenForm {
        /// The formspec text.
        formspec: String,
    },
    /// Answers a form the server showed, as a player would. The answers sent
    /// are the result.
    AnswerForm {
        /// What the server called the form.
        formname: String,
        /// Its text.
        formspec: String,
        /// What to do to it, in order.
        steps: Vec<FormStep>,
    },
    /// Answers the form of a node, such as a chest or a machine.
    AnswerNodeForm {
        /// The node.
        pos: V3s16,
        /// What the game calls the form; usually nothing.
        #[serde(default)]
        formname: String,
        /// What to do to it, in order.
        steps: Vec<FormStep>,
    },
    /// Sends the fields of a form as they are.
    SendFormFields {
        /// What the server called the form.
        formname: String,
        /// The fields.
        answer: Submission,
    },
    /// Sends fields to a node as they are.
    SendNodeFields {
        /// The node.
        pos: V3s16,
        /// What the game calls the form; usually nothing.
        #[serde(default)]
        formname: String,
        /// The fields.
        answer: Submission,
    },
    /// Where the session is: joined, denied and so on.
    State,
    /// The player: position, look, health and the rest.
    Player,
    /// Leaves the server. Nothing more can be asked afterwards.
    Disconnect,
}
