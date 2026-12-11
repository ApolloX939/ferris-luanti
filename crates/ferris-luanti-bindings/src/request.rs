//! What a program can ask of the client.

use std::path::PathBuf;

use ferris_luanti::command::ReplyTiming;
use ferris_luanti::path::PathOptions;
use ferris_luanti::physics::WalkInput;
use ferris_luanti::proto::formspec::Submission;
use ferris_luanti::proto::inventory::{InventoryAction, InventoryLocation};
use ferris_luanti::proto::message::{InteractAction, PointedThing};
use ferris_luanti::proto::wire::{V3f, V3s16};
use ferris_luanti::screenshot::{Light, Options, View};
use ferris_luanti::session::Keys;
use serde::{Deserialize, Serialize};

use crate::FormStep;

fn shown() -> bool {
    Options::default().hud
}

fn width() -> u32 {
    Options::default().width
}

fn height() -> u32 {
    Options::default().height
}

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
        /// Remembered blocks to go by where none is loaded.
        #[serde(default)]
        memory: Option<Region>,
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
    /// The node at a place, with its name; null where nothing is loaded.
    Node {
        /// The node.
        pos: V3s16,
    },
    /// What a node carries, such as a chest's contents; null if nothing.
    NodeMetadata {
        /// The node.
        pos: V3s16,
    },
    /// The positions of the loaded map blocks.
    LoadedBlocks,
    /// A whole loaded map block; null if it is not loaded.
    Block {
        /// The block, in blocks.
        pos: V3s16,
    },
    /// Every node type the server has defined, with its id.
    NodeNames,
    /// Every item the server has defined.
    ItemNames,
    /// A node type's definition; null if there is none.
    NodeDefinition {
        /// The node's name.
        name: String,
    },
    /// An item's definition; null if there is none.
    ItemDefinition {
        /// The item's name.
        name: String,
    },
    /// How a node hurts a player in it; null where nothing is loaded.
    HazardAt {
        /// The node.
        pos: V3s16,
    },
    /// Every object the server has announced: players, mobs, items.
    Objects,
    /// One object; null if there is none with this id.
    Object {
        /// The object's id.
        id: u16,
    },
    /// Where an object is, following what it is attached to.
    ObjectPosition {
        /// The object's id.
        id: u16,
    },
    /// Another player's object, if near enough to have one.
    PlayerObject {
        /// The player.
        name: String,
    },
    /// The names of the players on the server.
    Players,
    /// The items lying around a place, nearest first.
    DroppedItems {
        /// The place, in nodes.
        near: V3f,
        /// How far from it, in nodes.
        radius: f32,
    },
    /// An inventory; null if the server has not sent it.
    Inventory {
        /// Which one.
        location: InventoryLocation,
    },
    /// The names of the detached inventories.
    DetachedInventories,
    /// What the player is and can do right now: the held item, reach,
    /// physics, held keys and so on.
    Status,
    /// The form the server gives for the inventory screen; null if none.
    InventoryFormspec,
    /// What the server puts before every form.
    FormspecPrepend,
    /// How far a node is from the player's eyes; null if the player has no
    /// position.
    DistanceToNode {
        /// The node.
        pos: V3s16,
    },
    /// Whether the player can reach a node; null if the player has no
    /// position.
    InReach {
        /// The node.
        pos: V3s16,
    },
    /// How long digging a node takes with what is held.
    DigParams {
        /// The node.
        pos: V3s16,
    },
    /// Writes what long-term memory has waiting. Like the others about
    /// memory, it needs one set up at login.
    FlushMemory,
    /// A remembered node: its name, what it carried and when it was seen.
    RememberedNode {
        /// The node.
        pos: V3s16,
    },
    /// A whole remembered block, with the ids the server now gives its node
    /// names.
    RememberedBlock {
        /// The block, in blocks.
        pos: V3s16,
    },
    /// Which blocks of a region are remembered, and when they were seen.
    RememberedBlocks {
        /// Where to look.
        region: Region,
    },
    /// The inventory remembered at a node, such as a chest's.
    RememberedInventory {
        /// The node.
        pos: V3s16,
    },
    /// The nodes where an item was last seen to be.
    FindRememberedItems {
        /// The item.
        name: String,
    },
    /// The names of the media files that have arrived.
    MediaNames,
    /// A media file that has arrived: its SHA-1 and, with a media cache set
    /// at login, the path it is at.
    Media {
        /// The file's name.
        name: String,
    },
    /// Saves a picture of what the client sees as a PNG file. The login must
    /// have a `media_cache` folder, where the textures and models are read
    /// from.
    Screenshot {
        /// The file to write; one that is there is replaced.
        path: PathBuf,
        /// First or third person.
        #[serde(default)]
        view: View,
        /// Lit as the server says, or fully.
        #[serde(default)]
        light: Light,
        /// Whether the player's screen is drawn over the world: crosshair,
        /// hotbar, the server's elements, chat and the held item.
        #[serde(default = "shown")]
        hud: bool,
        /// Pixels across.
        #[serde(default = "width")]
        width: u32,
        /// Pixels down.
        #[serde(default = "height")]
        height: u32,
    },
    /// Starts accepting viewers, in place of any accepted before. The
    /// answer is where they connect and what they must say:
    /// `{"address": "127.0.0.1:5000", "token": "..."}`.
    AcceptViewers {
        /// The address to listen at; without one, a port the system picks,
        /// for viewers on this computer only.
        #[serde(default)]
        address: Option<String>,
        /// The token a viewer must give; without one, one is made.
        #[serde(default)]
        token: Option<String>,
    },
    /// Tells viewers what the bot is doing, in the program's words. Without
    /// viewers accepted it does nothing.
    Activity {
        /// What it is doing.
        text: String,
    },
    /// Allows a viewer to take control of the bot, or turns that off, which
    /// takes it from whoever has it. It is off until allowed, and off again
    /// after `AcceptViewers`. Without viewers accepted it does nothing.
    AllowControl {
        /// Whether it is allowed.
        allowed: bool,
    },
    /// What the player points at, as the server counts it:
    /// `{"thing": {"Node": {"under": ..., "above": ...}}, "boxes": [...]}`,
    /// or null for nothing.
    Pointed {
        /// How far to look down, in degrees; without one, as the player does.
        #[serde(default)]
        pitch: Option<f32>,
        /// Which way to look, in degrees; without one, as the player does.
        #[serde(default)]
        yaw: Option<f32>,
    },
    /// Gives up a request that takes a while: a walk, or a command waiting
    /// for its answer. The answer is how many were given up.
    Cancel {
        /// The id [`Worker::start`](crate::Worker::start) gave; without one,
        /// all of them are given up.
        #[serde(default)]
        id: Option<u64>,
    },
    /// Where the session is: joined, denied and so on.
    State,
    /// The player: position, look, health and the rest.
    Player,
    /// Leaves the server, and saves long-term memory. The answer says how many
    /// chat messages and commands were still waiting to be sent, and so never
    /// were: `{"unsent_chat": 0}`. `Status` says how many wait now.
    Disconnect,
}

/// A box of map blocks in long-term memory, both corners included.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Region {
    /// The lowest corner, in blocks (16 nodes each).
    pub min: V3s16,
    /// The highest corner, in blocks.
    pub max: V3s16,
    /// Only what was seen at this time (Unix seconds) or later.
    #[serde(default)]
    pub seen_since: u64,
}
