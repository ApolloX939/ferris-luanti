//! The join handshake as a sans-I/O state machine.
//!
//! [`Session`] consumes decoded server payloads and produces payloads to
//! send, following the sequence Luanti 5.18.0's own client uses (see
//! `PROTOCOL.md`):
//!
//! ```text
//! Init (resent until answered) -> Hello -> SRP/first-SRP -> AuthAccept -> Init2
//!   -> ItemDef, NodeDef, AnnounceMedia -> RequestMedia -> Media... -> ClientReady
//! ```
//!
//! It sits above [`Connection`](crate::transport::connection::Connection) and
//! knows nothing about sockets or the transport. The login cryptography is
//! supplied through [`AuthProvider`], so the state machine can be tested
//! without it.
//!
//! After `Init2` the session is [`State::Joining`] and collects the content
//! the server sends: item and node definitions and media. When both
//! definition sets and the media it wants have arrived it sends
//! `CLIENT_READY` and moves to [`State::Ready`], as Luanti's client does
//! (`Game::getServerContent`). After that everything the server sends is
//! passed through as [`Event::Message`].
//!
//! The content is handled cheaply by default, because a big server can have
//! tens of thousands of definitions and hundreds of megabytes of media, and
//! many programs need little of it:
//!
//! - Definitions are kept as bytes with an index of names, and one item or
//!   node is parsed only when asked for ([`Session::item_defs`],
//!   [`Session::node_defs`]).
//! - [`Config::media`] chooses which announced files to get: all, none, or
//!   some. Files already in the [`Config::media_cache`] are not requested.
//! - File contents are not put in events unless [`Config::deliver_media`] is
//!   set; they go to the cache instead.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::daylight::Daylight;
use crate::physics::{self, Body, Params, WalkInput};
use crate::playback::Playback;
use crate::pointing::{self, Cast, Pointed};
use crate::reconnect::ReconnectCause;
use ferris_luanti_proto::content::{Aabb, Pointable, ToolCapabilities};
use ferris_luanti_proto::content::{
    ContentFeatures, LazyItemDefinitions, LazyNodeDefinitions, LiquidType, Pointabilities,
};
use ferris_luanti_proto::dig::{self, DigParams};
use ferris_luanti_proto::formspec::{Form, Formspec, Submission};
use ferris_luanti_proto::inventory::{Inventory, InventoryAction, InventoryLocation, ItemStack};
use ferris_luanti_proto::map::{MapBlock, Node, block_pos_of};
use ferris_luanti_proto::message::{
    AuthMethods, BS, ChatKind, DenyReason, InteractAction, LATEST_PROTOCOL_VERSION, Lighting,
    MediaAnnouncement, PROTOCOL_VERSION_MIN, PlayerListKind, PlayerPos, PointedThing,
    SERIALIZATION_VERSION, ToClient, ToServer,
};
use ferris_luanti_proto::nodebox;
use ferris_luanti_proto::object::{
    ObjectCommand, ObjectInit, Pointable as ObjectPointable, TrackId,
};
use ferris_luanti_proto::wire::{V3f, V3s16, WireError};

use crate::light;
use crate::media_cache::{MediaCache, sha1_of};
use crate::player::Player;
use crate::world::{ActiveObject, World};

/// A box moved by `by`.
fn shifted(b: Aabb, by: V3f) -> Aabb {
    let moved = |v: V3f| V3f {
        x: v.x + by.x,
        y: v.y + by.y,
        z: v.z + by.z,
    };
    Aabb {
        min: moved(b.min),
        max: moved(b.max),
    }
}

/// The box about `b` turned by `yaw` degrees around the point it is
/// measured from.
fn turned(b: Aabb, yaw: f32) -> Aabb {
    let (sin, cos) = yaw.to_radians().sin_cos();
    let corners = [
        (b.min.x, b.min.z),
        (b.min.x, b.max.z),
        (b.max.x, b.min.z),
        (b.max.x, b.max.z),
    ]
    .map(|(x, z)| (x * cos - z * sin, x * sin + z * cos));
    let (mut min, mut max) = (b.min, b.max);
    (min.x, min.z) = corners[0];
    (max.x, max.z) = corners[0];
    for (x, z) in corners {
        (min.x, min.z) = (min.x.min(x), min.z.min(z));
        (max.x, max.z) = (max.x.max(x), max.z.max(z));
    }
    Aabb { min, max }
}

/// The name of the form that is the death screen (`builtin/game/death_screen.lua`).
const DEATH_FORMNAME: &str = "__builtin:death";

/// The formspec language version Ferris Luanti reports in `CLIENT_READY`
/// unless [`Config::formspec_version`] says otherwise: the one Luanti 5.18.0's
/// own client reports (`FORMSPEC_API_VERSION` in `networkprotocol.cpp`,
/// sent by `Client::sendReady`, verified in the 5.18.0 source). A server
/// shapes its forms by it, so a mod may show less to an older one, or, like
/// `i3`, refuse it.
pub const FORMSPEC_API_VERSION: u16 = 12;

/// How long a join may go without progress before it is abandoned, unless
/// [`Config::join_timeout`] says otherwise. This is Ferris Luanti's own policy: it
/// matches the transport's 30 second dead-link timeout, but also catches a
/// server that stays connected and responsive yet never finishes the join.
pub const DEFAULT_JOIN_TIMEOUT: Duration = Duration::from_secs(30);

/// Most names put in one `REQUEST_MEDIA`: the count is a `u16`, and Luanti's
/// own client refuses to send more than 65535 at once.
const MAX_MEDIA_REQUEST: usize = 0xFFFF;

/// How often `Init` is resent while no `Hello` has arrived
/// (`Client::step` in `client.cpp`, verified).
pub const INIT_RESEND_INTERVAL: Duration = Duration::from_millis(1500);

/// An authentication mechanism the client can use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Mechanism {
    /// Normal SRP login.
    Srp,
    /// First login: registers the account with a verification key.
    FirstSrp,
    /// SRP based on the legacy password hash.
    LegacyPassword,
}

/// An error from an [`AuthProvider`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AuthError(pub String);

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "authentication failed: {}", self.0)
    }
}

impl std::error::Error for AuthError {}

/// Supplies the cryptographic steps of login.
pub trait AuthProvider {
    /// Begins authentication with `mechanism` and returns the first message
    /// to send: [`ToServer::FirstSrp`] for [`Mechanism::FirstSrp`], otherwise
    /// [`ToServer::SrpBytesA`].
    fn start(&mut self, mechanism: Mechanism, player_name: &str) -> Result<ToServer, AuthError>;

    /// Answers the server's challenge (salt and public value `B`) with
    /// [`ToServer::SrpBytesM`].
    fn challenge(&mut self, salt: &[u8], bytes_b: &[u8]) -> Result<ToServer, AuthError>;
}

/// Whether the caller wants to log in to an existing account, register a
/// new one, or either.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AuthIntent {
    /// Use whatever the server offers.
    #[default]
    LoginOrRegister,
    /// Fail rather than register a new account.
    LoginOnly,
    /// Fail rather than log in to an existing account.
    RegisterOnly,
}

/// How fast a session may send chat, following Luanti's own client
/// (`Client::sendChatMessage` and `canSendChatMessage`, verified): an
/// allowance that refills steadily and is spent one per message. Messages
/// that do not fit wait in a queue and are sent as the allowance refills.
///
/// The server has limits too, and they are separate. By default
/// (`chat_message_limit_per_10sec`) it allows 8 messages per 10 seconds, and
/// answers a client that exceeds that with a system message; it kicks one
/// that sends more than 50 per 10 seconds (`chat_message_limit_trigger_kick`).
/// Luanti's own defaults, used here, are a little more generous than the
/// server's, so a program that sends in sustained bursts should lower them.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default, deny_unknown_fields))]
pub struct ChatLimits {
    /// The most messages that can be sent back to back
    /// (`CLIENT_CHAT_MESSAGE_LIMIT_PER_10S`, 10).
    pub burst: f32,
    /// Messages added to the allowance per second (the burst divided by 8,
    /// so 1.25). With 0 or less, a spent allowance never refills.
    pub per_second: f32,
    /// The most messages that may wait in the queue
    /// (`max_out_chat_queue_size`, 20); `None` for no limit.
    pub max_queue: Option<usize>,
}

impl Default for ChatLimits {
    fn default() -> Self {
        Self {
            burst: 10.0,
            per_second: 1.25,
            max_queue: Some(20),
        }
    }
}

/// How often the player's position is reported if the server does not say
/// (its recommended `send_interval` is used when it does).
pub const DEFAULT_POSITION_INTERVAL: Duration = Duration::from_millis(100);

/// How many times a position report is sent after a change before the
/// client stops repeating it (`m_playerpos_repeat_count` in `client.cpp`,
/// verified). Reports are unreliable, so a few repeats keep the server from
/// missing the last change.
const POSITION_REPEATS: u8 = 5;

/// The allowance a client starts with (`m_chat_message_allowance`, 5).
const CHAT_INITIAL_ALLOWANCE: f32 = 5.0;

/// Why a chat message or command was not accepted for sending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ChatError {
    /// The session is not [`State::Ready`] yet (or any more): the server
    /// ignores chat from a client that has not finished joining.
    NotJoined,
    /// The text is empty, or only whitespace. The server ignores it.
    Empty,
    /// The text contains a newline. The server refuses it ("Newlines are not
    /// permitted in chat messages").
    Newline,
    /// The text is longer than the wire format allows (65535 UTF-16 units).
    /// The server's own limit is lower, 500 characters by default; this
    /// cannot know it.
    TooLong,
    /// The outgoing queue is full ([`ChatLimits::max_queue`]).
    QueueFull,
    /// A command name that is empty or contains a space or newline.
    BadCommand,
}

impl fmt::Display for ChatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotJoined => "not joined yet",
            Self::Empty => "message is empty",
            Self::Newline => "chat messages cannot contain newlines",
            Self::TooLong => "message is too long to send",
            Self::QueueFull => "the outgoing chat queue is full",
            Self::BadCommand => "invalid command name",
        })
    }
}

impl std::error::Error for ChatError {}

/// Why an interaction was not sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum InteractError {
    /// The session is not [`State::Ready`]: the server ignores interaction
    /// from a client that has not finished joining.
    NotJoined,
    /// The server has not placed the player yet, so there is no position to
    /// send with the interaction (a client that reported the origin would
    /// be moved there).
    NoPosition,
    /// The request cannot be written: an inventory action naming a list or
    /// inventory that is empty or contains a space or newline, or form
    /// fields that are too many or too large for the server to accept.
    BadAction,
    /// A hotbar slot that does not exist: past the hotbar size the server
    /// gave ([`Session::hotbar_size`]), or before the `main` list has been
    /// sent. The server ignores such a selection, so it is not sent.
    NoSuchSlot,
    /// The player is not dead, so there is nothing to respawn from. The
    /// server would ignore the answer.
    NotDead,
}

impl fmt::Display for InteractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotJoined => "not joined yet",
            Self::NoPosition => "the server has not placed the player yet",
            Self::BadAction => "the request cannot be sent (a name is not valid, or too much text)",
            Self::NoSuchSlot => "that hotbar slot does not exist",
            Self::NotDead => "the player is not dead",
        })
    }
}

impl std::error::Error for InteractError {}

/// Why a dig was not started, or its time could not be worked out.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum DigError {
    /// The session is not [`State::Ready`].
    NotJoined,
    /// The server has not placed the player yet.
    NoPosition,
    /// The item or node definitions have not arrived.
    NoDefinitions,
    /// The node's block is not loaded, or its type has no definition.
    UnknownNode,
    /// A definition could not be read.
    BadDefinition(WireError),
    /// The wielded tool (or the hand) cannot dig this node.
    NotDiggable,
    /// The node is further away than the server allows for the wielded tool
    /// (see [`Session::in_reach`]); the server would ignore the dig.
    OutOfReach,
}

impl fmt::Display for DigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotJoined => f.write_str("not joined yet"),
            Self::NoPosition => f.write_str("the server has not placed the player yet"),
            Self::NoDefinitions => f.write_str("the definitions have not arrived"),
            Self::UnknownNode => f.write_str("the node is not loaded or not defined"),
            Self::BadDefinition(e) => write!(f, "unreadable definition: {e}"),
            Self::NotDiggable => f.write_str("the wielded tool cannot dig this node"),
            Self::OutOfReach => f.write_str("the node is out of reach"),
        }
    }
}

impl std::error::Error for DigError {}

impl From<WireError> for DigError {
    fn from(e: WireError) -> Self {
        Self::BadDefinition(e)
    }
}

/// The keys a player holds, as the server sees them: each position report
/// and interaction carries them, and mods read them with
/// `get_player_control` (a pad that syncs on sneak and punch, a node that
/// does something else when sneaking).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default, deny_unknown_fields))]
pub struct Keys {
    /// Forward.
    pub up: bool,
    /// Backward.
    pub down: bool,
    /// To the left.
    pub left: bool,
    /// To the right.
    pub right: bool,
    /// Jump.
    pub jump: bool,
    /// The "special" key, which is also fast.
    pub aux1: bool,
    /// Sneak.
    pub sneak: bool,
    /// The dig (left mouse) button.
    pub dig: bool,
    /// The place (right mouse) button.
    pub place: bool,
    /// Zoom.
    pub zoom: bool,
}

impl Keys {
    /// The keys as the protocol packs them, in the order of
    /// `get_player_control_bits`: up, down, left, right, jump, aux1, sneak,
    /// dig, place, zoom, from bit 0.
    #[must_use]
    pub fn bits(&self) -> u32 {
        [
            self.up, self.down, self.left, self.right, self.jump, self.aux1, self.sneak, self.dig,
            self.place, self.zoom,
        ]
        .iter()
        .zip(0..)
        .fold(0, |bits, (&on, bit)| bits | (u32::from(on) << bit))
    }

    /// The keys a player holds to walk as `input` says while looking toward
    /// `yaw` (in degrees, as Luanti measures it): the direction keys for the
    /// way it walks relative to its look, a diagonal holding two, and jump,
    /// sneak and aux1 as `input` has them. Dig, place and zoom stay off.
    #[must_use]
    pub fn for_walk(input: &physics::WalkInput, yaw: f32) -> Self {
        // how far to the left of the look it walks, from -180 to 180
        let turn = (input.heading - yaw + 180.0).rem_euclid(360.0) - 180.0;
        let moving = input.speed > 0.0;
        Self {
            up: moving && turn.abs() < 67.5,
            down: moving && turn.abs() > 112.5,
            left: moving && turn > 22.5 && turn < 157.5,
            right: moving && turn < -22.5 && turn > -157.5,
            jump: input.jump,
            aux1: input.aux1,
            sneak: input.sneak,
            ..Self::default()
        }
    }
}

/// Why the player could not be walked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum WalkError {
    /// The session is not [`State::Ready`].
    NotJoined,
    /// The server has not placed the player yet.
    NoPosition,
}

impl fmt::Display for WalkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotJoined => "not joined yet",
            Self::NoPosition => "the server has not placed the player yet",
        })
    }
}

impl std::error::Error for WalkError {}

/// Which of the server's announced media files to get.
///
/// Luanti's own client always gets all of them. A server does not require it:
/// `CLIENT_READY` is accepted whatever the client has fetched
/// (`handleCommand_ClientReady`, verified), so a program that does not draw
/// anything can skip what it does not use.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum MediaPolicy {
    /// Every announced file, as Luanti's client does.
    #[default]
    All,
    /// No files. The join finishes as soon as the definitions are in.
    None,
    /// Only the files with these exact names.
    Only(Vec<String>),
}

impl MediaPolicy {
    fn wants(&self, name: &str) -> bool {
        match self {
            Self::All => true,
            Self::None => false,
            Self::Only(names) => names.iter().any(|n| n == name),
        }
    }
}

/// Session settings.
#[derive(Debug, Clone)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(deny_unknown_fields))]
pub struct Config {
    /// Player name to join as.
    pub player_name: String,
    /// Language code sent in `Init2`; may be empty.
    #[cfg_attr(feature = "serde", serde(default = "config_default::language"))]
    pub language: String,
    /// Login or register.
    #[cfg_attr(feature = "serde", serde(default = "config_default::intent"))]
    pub intent: AuthIntent,
    /// Gives up with [`SessionError::JoinTimedOut`] if the join makes no
    /// progress for this long: no `Hello`, no authentication step, and no new
    /// definitions or media. Progress restarts the clock, so a slow but
    /// steady media download is fine. `None` waits forever.
    #[cfg_attr(
        feature = "serde",
        serde(
            default = "config_default::join_timeout",
            with = "crate::seconds::option"
        )
    )]
    pub join_timeout: Option<Duration>,
    /// Where to look for announced media before requesting it, and where to
    /// store what arrives. `None` requests everything.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub media_cache: Option<Arc<dyn MediaCache>>,
    /// Whether to fetch media from the server's remote (HTTP) media servers
    /// when it announces any, as Luanti's client does, and fall back to the
    /// Luanti protocol for what they lack. Defaults to on when the
    /// `http-media` feature is built.
    ///
    /// When on, the session holds back its `REQUEST_MEDIA` until the caller
    /// has run the downloads: see [`Session::take_remote_media_job`]. The
    /// [`Client`](crate::client::Client) does this itself.
    #[cfg_attr(feature = "serde", serde(default = "config_default::remote_media"))]
    pub remote_media: bool,
    /// Which announced media to get. Defaults to [`MediaPolicy::All`].
    #[cfg_attr(feature = "serde", serde(default = "config_default::media"))]
    pub media: MediaPolicy,
    /// Whether [`Event::MediaReceived`] carries the file contents. Off by
    /// default: a big server's media is hundreds of megabytes, and queueing
    /// it all in events costs memory for nothing if the program ignores it.
    /// With it off, a downloaded file is checked and stored in the
    /// [`media_cache`](Self::media_cache) (if any) and then dropped; read it
    /// from the cache by hash when needed.
    #[cfg_attr(feature = "serde", serde(default = "config_default::deliver_media"))]
    pub deliver_media: bool,
    /// Parse every definition when it arrives and fail the join if any is
    /// malformed, as Luanti's client does. Off by default: definitions are
    /// indexed, and an entry's contents are checked only when it is asked
    /// for. Turning it on costs time and a full parse of tens of thousands of
    /// entries on a big server.
    #[cfg_attr(
        feature = "serde",
        serde(default = "config_default::validate_definitions")
    )]
    pub validate_definitions: bool,
    /// How fast chat may be sent. See [`ChatLimits`].
    #[cfg_attr(feature = "serde", serde(default = "config_default::chat"))]
    pub chat: ChatLimits,
    /// Whether to keep the world the server sends in [`Session::world`]: the
    /// map, the objects (players, mobs, items) and the player list. On by
    /// default. Off, blocks are still acknowledged (the server stops sending
    /// when too many go unacknowledged) but not decoded or stored, which
    /// saves the decompression and about 16 KB per block for a program that
    /// never looks at the map.
    #[cfg_attr(feature = "serde", serde(default = "config_default::track_map"))]
    pub track_map: bool,
    /// How many blocks beyond the player's view range ([`view_range`](Self::view_range)
    /// plus the one the server adds) a block may be before it is forgotten and
    /// the server told (`TOSERVER_DELETEDBLOCKS`, so it sends the block again
    /// if the player comes back). `None` keeps every block. Checked when the
    /// player moves to another block. Defaults to 2, enough that a player
    /// walking back and forth along the edge does not make the server resend
    /// blocks. Only applies with [`track_map`](Self::track_map).
    #[cfg_attr(feature = "serde", serde(default = "config_default::block_margin"))]
    pub block_margin: Option<u8>,
    /// How many blocks around the player to ask the server for map data,
    /// 0 to 255 (a block is 16 nodes). The server **sends only the blocks
    /// next to the player until the client says otherwise** (it starts a
    /// player's range at 0), so this is what makes the map reach further.
    /// Memory grows with the cube of it: about 16 KB per block. Defaults to
    /// 4, and is 0 when [`track_map`](Self::track_map) is off. Change it
    /// later with [`Session::set_view_range`]. Only blocks in view are sent
    /// (see [`Session::set_look`]).
    #[cfg_attr(feature = "serde", serde(default = "config_default::view_range"))]
    pub view_range: u8,
    /// The formspec language version reported in `CLIENT_READY`: the newest
    /// the program can read, as a server shapes its forms by it. Defaults to
    /// [`FORMSPEC_API_VERSION`], what Luanti 5.18.0's own client reports.
    /// Some mods refuse an old one: `i3` wants 6 or newer and shows a form
    /// that kicks otherwise.
    #[cfg_attr(feature = "serde", serde(default = "config_default::formspec_version"))]
    pub formspec_version: u16,
}

/// What a setting left out of the JSON is: as [`Config::new`] has it.
#[cfg(feature = "serde")]
mod config_default {
    use super::{AuthIntent, ChatLimits, Config, Duration, MediaPolicy};

    macro_rules! as_new {
        ($($field:ident: $type:ty),*) => {
            $(pub(super) fn $field() -> $type {
                Config::new(String::new()).$field
            })*
        };
    }

    as_new!(
        language: String,
        intent: AuthIntent,
        join_timeout: Option<Duration>,
        remote_media: bool,
        media: MediaPolicy,
        deliver_media: bool,
        validate_definitions: bool,
        chat: ChatLimits,
        track_map: bool,
        block_margin: Option<u8>,
        view_range: u8,
        formspec_version: u16
    );
}

impl Config {
    /// Settings for `player_name` with an empty language and either intent.
    pub fn new(player_name: impl Into<String>) -> Self {
        Self {
            player_name: player_name.into(),
            language: String::new(),
            intent: AuthIntent::default(),
            join_timeout: Some(DEFAULT_JOIN_TIMEOUT),
            media_cache: None,
            remote_media: cfg!(feature = "http-media"),
            media: MediaPolicy::All,
            deliver_media: false,
            validate_definitions: false,
            chat: ChatLimits::default(),
            track_map: true,
            block_margin: Some(2),
            view_range: 4,
            formspec_version: FORMSPEC_API_VERSION,
        }
    }
}

/// The first protocol (5.18.0's) whose server handles a quick rejoin: older
/// ones need [`REJOIN_PAUSE`].
const PROTOCOL_REJOIN_SAFE: u16 = 54;

/// How long after logging in to a server before 5.18.0 the client waits at
/// least before `CLIENT_READY`, which is when the server creates the player.
///
/// 5.10.0 to 5.17.0 keep a departed player around until a cleanup that runs
/// every 0.5 s, and their `Server::emergePlayer` does not count it: a rejoin
/// in that time makes a second player of the same name. 5.10.0 then aborts
/// (`Server::Send() missing peer ID`); later ones find the old entry first
/// when looking the name up, which stops the server if a mod does not expect
/// that (`minetest_game`'s `creative` does not). Luanti's own client takes
/// long enough to load textures that it is not seen. 5.18.0 refuses instead.
const REJOIN_PAUSE: Duration = Duration::from_millis(1500);

/// Where the session is in the handshake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum State {
    /// `Init` sent; waiting for `Hello`.
    AwaitingHello,
    /// Authenticating with the given mechanism.
    Authenticating(Mechanism),
    /// Accepted and `Init2` sent; the server is now sending definitions and
    /// media.
    Joining,
    /// All content received and `CLIENT_READY` sent. The server now places
    /// the player in the world.
    Ready,
    /// The server refused access.
    Denied,
    /// The session gave up; see [`Session::error`].
    Failed,
}

/// Why a session failed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SessionError {
    /// A payload could not be decoded.
    Wire(WireError),
    /// The server offered no mechanism this client supports.
    NoAuthMechanism,
    /// The server speaks a protocol older than Ferris Luanti handles (before
    /// Luanti 5.10.0).
    UnsupportedProtocol(u16),
    /// The server's serialization version is newer than we can read.
    UnsupportedSerialization(u8),
    /// [`AuthIntent::LoginOnly`], but the account is not registered.
    NotRegistered,
    /// [`AuthIntent::RegisterOnly`], but the name is already taken.
    NameTaken,
    /// The [`AuthProvider`] failed.
    Auth(AuthError),
    /// The join stalled; the text says what it was still waiting for.
    JoinTimedOut(String),
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Wire(e) => write!(f, "bad payload: {e}"),
            Self::NoAuthMechanism => write!(f, "server offers no supported authentication"),
            Self::UnsupportedSerialization(v) => {
                write!(f, "server serialization version {v} is not supported")
            }
            Self::UnsupportedProtocol(v) => {
                write!(f, "server protocol {v} is older than Luanti 5.10.0")
            }
            Self::NotRegistered => write!(f, "name is not registered"),
            Self::NameTaken => write!(f, "name is already taken"),
            Self::Auth(e) => e.fmt(f),
            Self::JoinTimedOut(waiting) => write!(f, "join timed out waiting for {waiting}"),
        }
    }
}

impl std::error::Error for SessionError {}

impl From<WireError> for SessionError {
    fn from(e: WireError) -> Self {
        Self::Wire(e)
    }
}

impl From<AuthError> for SessionError {
    fn from(e: AuthError) -> Self {
        Self::Auth(e)
    }
}

/// A payload to hand to the transport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    /// Channel to send on.
    pub channel: u8,
    /// Whether to send reliably.
    pub reliable: bool,
    /// The payload, command id first.
    pub payload: Vec<u8>,
}

/// A form a Luanti client would have on its screen. See
/// [`Session::shown_form`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShownForm {
    /// One the server shows.
    Server {
        /// The name it is answered by.
        formname: String,
        /// Its text.
        formspec: String,
    },
    /// A node's own, from its metadata: see [`Session::node_formspec`].
    Node {
        /// Where the node is.
        pos: V3s16,
    },
}

/// Something the application should know about.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Event {
    /// Login succeeded.
    Authenticated {
        /// The world's map seed.
        map_seed: u64,
        /// Recommended interval between position updates, in seconds.
        send_interval: f32,
        /// Mechanisms usable for sudo mode.
        sudo_auth_methods: AuthMethods,
    },
    /// The server refused access. The session is finished.
    Denied {
        /// Why.
        reason: DenyReason,
        /// Extra text, mainly for [`DenyReason::CustomString`].
        custom_reason: String,
        /// Whether the client should reconnect.
        reconnect: bool,
    },
    /// The connection ended and the [`Client`](crate::client::Client) will
    /// try again, after [`delay`](Self::Reconnecting::delay), as asked with
    /// [`Client::set_reconnect`](crate::client::Client::set_reconnect). The
    /// session starts fresh: the world, inventory and the rest are dropped,
    /// and the join events come again, up to [`Event::Ready`]. A session on
    /// its own never raises this.
    Reconnecting {
        /// Why.
        cause: ReconnectCause,
        /// Which try this is, counting from 1.
        attempt: u32,
        /// The most tries there will be.
        attempts: u32,
        /// How long the client waits first.
        #[cfg_attr(feature = "serde", serde(with = "crate::seconds"))]
        delay: Duration,
    },
    /// The item definitions arrived and were indexed (and parsed too, with
    /// [`Config::validate_definitions`]); read them with
    /// [`Session::item_defs`].
    ItemDefinitions {
        /// How many items were defined.
        count: usize,
    },
    /// The node definitions arrived and were indexed (and parsed too, with
    /// [`Config::validate_definitions`]); read them with
    /// [`Session::node_defs`].
    NodeDefinitions {
        /// How many nodes were defined.
        count: usize,
    },
    /// The server announced its media and the session has started getting
    /// what [`Config::media`] asks for.
    MediaAnnounced {
        /// How many files were announced.
        count: usize,
        /// How many of those the session is getting (the rest are skipped by
        /// [`Config::media`]).
        wanted: usize,
        /// The announced remote media servers (comma-separated URLs).
        remote_servers: String,
    },
    /// A wanted media file is available: it came from the cache, a remote
    /// server or the game server, and matches its announced SHA-1.
    MediaReceived {
        /// File name.
        name: String,
        /// The announced SHA-1, which is also the key in the
        /// [`Config::media_cache`].
        sha1: [u8; 20],
        /// Size in bytes.
        size: usize,
        /// The contents, if [`Config::deliver_media`] is set.
        data: Option<Vec<u8>>,
        /// Where it came from. A file from the cache is not read at all
        /// unless contents are delivered, so it was not re-checked; the
        /// cache checks a file when it is read.
        source: MediaSource,
    },
    /// The game server sent a file whose contents do not match the announced
    /// SHA-1. Luanti's client counts the file as received so the join can
    /// finish, but neither loads nor caches it; so does this session.
    MediaRejected {
        /// File name.
        name: String,
    },
    /// All content is in and `CLIENT_READY` has been sent.
    Ready,
    /// A map block arrived and was stored in [`Session::world`]. (Only with
    /// [`Config::track_map`].) The server sends a block again when it
    /// changes, so the same position can come more than once.
    BlockReceived {
        /// The block's position, in blocks.
        pos: V3s16,
    },
    /// A node changed, and the change was applied to [`Session::world`]. The
    /// server says so for one node (`TOCLIENT_ADDNODE`,
    /// `TOCLIENT_REMOVENODE`), or sends the whole block again: then there is
    /// one of these, after the [`BlockReceived`](Self::BlockReceived), for
    /// every node that differs from the copy there was, in its content or
    /// either parameter (`param1` is usually light). A removal reports the
    /// air node it became. A block that was not loaded has nothing to be
    /// compared with, and changes to one are not reported.
    NodeChanged {
        /// The node's position.
        pos: V3s16,
        /// What it is now.
        node: Node,
    },
    /// A dig started with [`Session::dig`] has run its course and
    /// `DIGGING_COMPLETED` has been sent. The node changing
    /// ([`Event::NodeChanged`]) is the server's answer; no such event means
    /// it refused.
    DigFinishSent {
        /// The node being dug.
        pos: V3s16,
    },
    /// An object came into range and was stored in [`Session::world`]. (Only
    /// with [`Config::track_map`].) That includes other players and the
    /// local player's own object.
    ObjectAdded {
        /// The object's id; look it up with
        /// [`World::object`](crate::world::World::object).
        id: u16,
    },
    /// An object left range, or was removed. (Only with
    /// [`Config::track_map`].) It is already gone from [`Session::world`].
    ObjectRemoved {
        /// The object's id.
        id: u16,
    },
    /// The server gave a known object a new position. (Only with
    /// [`Config::track_map`].) Mobs send these often, so a busy server sends
    /// many.
    ObjectMoved {
        /// The object's id.
        id: u16,
    },
    /// The server changed something else about a known object: its
    /// properties, health (a punch), armor groups, animations, bones, texture
    /// modifier, sprite or attachment. (A parent whose list of children
    /// changes because a child moved gets no event of its own.)
    /// Read the new state from [`World::object`](crate::world::World::object). (Only
    /// with [`Config::track_map`].)
    ObjectChanged {
        /// The object's id.
        id: u16,
    },
    /// Players joined or left the server's player list; see
    /// [`World::players`](crate::world::World::players). (Only with
    /// [`Config::track_map`].)
    PlayerListChanged,
    /// The server shows a form (`TOCLIENT_SHOW_FORMSPEC`), or, if the text is
    /// empty, asks to close the one with this name. Open it with
    /// [`Session::open_form`]; answer it with
    /// [`Session::send_form_fields`]. A form the server shows must be
    /// answered with the same `formname` for the server to accept it.
    ShowFormspec {
        /// What the server calls the form.
        formname: String,
        /// The formspec text; empty to close.
        formspec: String,
    },
    /// The player is dead: the server showed its death screen, on dying or on
    /// joining with no health left. It follows the [`Event::ShowFormspec`] of
    /// that screen. Call [`Session::respawn`] to come back.
    Died,
    /// The server sent a new form for the inventory screen
    /// ([`Session::inventory_formspec`]).
    InventoryFormspecChanged,
    /// A node's metadata arrived or changed and was stored in
    /// [`Session::world`] ([`World::metadata`](crate::world::World::metadata)).
    /// The server says so for single nodes (`TOCLIENT_NODEMETA_CHANGED`), or
    /// sends the whole block again: then there is one of these for every node
    /// whose metadata differs from the copy there was, including a node that
    /// has none any more. (Only with [`Config::track_map`]. The metadata of a
    /// block that was not loaded is stored with it and not reported, and
    /// neither is its removal when `TOCLIENT_ADDNODE` or
    /// `TOCLIENT_REMOVENODE` replaces a node.) Changes in blocks that are not
    /// loaded are dropped.
    NodeMetadataChanged {
        /// The node's position.
        pos: V3s16,
    },
    /// Map blocks were forgotten and the server was told: because the player
    /// moved away from them ([`Config::block_margin`]), or on request
    /// ([`Session::forget_blocks_beyond`]). They are gone from
    /// [`Session::world`] by now, so this is the last a program sees of
    /// them. (Only with [`Config::track_map`].)
    BlocksForgotten {
        /// The blocks, with their positions in blocks, in order of position.
        blocks: Vec<(V3s16, MapBlock)>,
    },
    /// [`Client::disconnect`] is about to leave the server, with the session
    /// as it is. Only a client's observer gets this one, so that it can save
    /// what it keeps: [`Client::next_event`] never returns it, and the
    /// session never queues it. A connection that ends otherwise (the
    /// server closes it, it times out) does not give it by itself, but
    /// calling `disconnect` afterwards does: the session is still there.
    ///
    /// [`Client::disconnect`]: crate::client::Client::disconnect
    /// [`Client::next_event`]: crate::client::Client::next_event
    Disconnecting,
    /// The server moved the player: a teleport, a respawn, a correction
    /// after it rejected a move, or the first placement after joining. The
    /// player's position and look are updated ([`Session::player`]).
    Moved {
        /// Where the player is now, in nodes.
        position: V3f,
        /// Pitch in degrees.
        pitch: f32,
        /// Yaw in degrees.
        yaw: f32,
    },
    /// The server sent the player's inventory, and it was applied to
    /// [`Session::inventory`]. The server sends it after joining, after every
    /// accepted inventory action and whenever the game changes it.
    InventoryChanged {
        /// Whether the server asks for no item-swap animation. Irrelevant to
        /// a program that draws nothing.
        skip_wield_anim: bool,
    },
    /// The server changed how many slots the hotbar has
    /// ([`Session::hotbar_size`] is what it came to).
    HotbarSizeChanged {
        /// The new size, 1 to 32.
        slots: u8,
    },
    /// A detached inventory was sent or removed. Read it with
    /// [`Session::detached_inventory`], which is `None` after a removal.
    DetachedInventoryChanged {
        /// The inventory's name.
        name: String,
    },
    /// The player's health changed (or was first sent).
    HealthChanged {
        /// Health points.
        hp: u16,
        /// Whether the server asks for the damage effect.
        damage_effect: bool,
    },
    /// The player's breath changed.
    BreathChanged {
        /// Breath.
        breath: u16,
    },
    /// The player's privileges were (re)sent; see [`Player::privileges`].
    PrivilegesChanged,
    /// A line of chat, or the answer to a command. Ordinary chat arrives as
    /// [`ChatKind::Raw`] with an empty sender and the whole line,
    /// `<name> text`, in the message; see [`ChatKind`]. The message may
    /// contain escape sequences (colors, translations):
    /// [`ferris_luanti_proto::text::unescape_enriched`] removes them.
    Chat {
        /// What kind of message it is.
        kind: ChatKind,
        /// The sender's name; usually empty.
        sender: String,
        /// The text.
        message: String,
        /// When the server sent it, in Unix seconds.
        timestamp: u64,
    },
    /// A message received once joining is done (or a message that is not
    /// part of joining) that the session does not handle.
    Message(ToClient),
}

/// Where a media file came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum MediaSource {
    /// The [`Config::media_cache`].
    Cache,
    /// The game server, over the Luanti protocol.
    Server,
    /// A remote HTTP media server.
    Http,
}

/// A dig whose finishing message is due.
#[derive(Debug, Clone, Copy)]
struct PendingDig {
    pos: V3s16,
    above: V3s16,
    at: Duration,
    started: Duration,
    takes: Duration,
}

/// A dig under way: [`Session::digging`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Digging {
    /// The node being dug.
    pub pos: V3s16,
    /// When the dig started, as [`Session::dig`] was told the time.
    pub started: Duration,
    /// How long the dig takes.
    pub takes: Duration,
}

/// Slack added to a dig's time before it is declared finished, so that the
/// server's clock, which starts when the start arrives, is not behind.
const DIG_MARGIN: Duration = Duration::from_millis(50);

/// The handshake state machine.
#[derive(Debug)]
pub struct Session<A> {
    config: Config,
    auth: A,
    state: State,
    error: Option<SessionError>,
    outbox: VecDeque<Outgoing>,
    events: VecDeque<Event>,
    init_payload: Vec<u8>,
    next_init: Option<Duration>,
    /// Login succeeded just now: the time for `ready_not_before` is not set.
    logged_in: bool,
    /// `CLIENT_READY` is not to be sent before this.
    ready_not_before: Option<Duration>,
    server_protocol: Option<u16>,
    content: Content,
    /// When the join is abandoned unless it makes progress first.
    join_deadline: Option<Duration>,
    chat: ChatState,
    world: World,
    daylight: Daylight,
    hud: crate::hud::Hud,
    /// How far the camera is from the eyes, in nodes: in the first-person
    /// view and in the third-person one.
    eye_offsets: [V3f; 2],
    playback: Playback,
    /// Blocks received and not yet acknowledged to the server.
    block_acks: Vec<V3s16>,
    player: Player,
    inventory: Inventory,
    detached: BTreeMap<String, Inventory>,
    inventory_formspec: Option<String>,
    /// See [`Session::shown_form`].
    shown_form: Option<ShownForm>,
    formspec_prepend: String,
    /// What the nodes' collision boxes are, by node (content id and `param2`).
    collision_cache: HashMap<(u16, u8), CachedNode>,
    /// What [`walk`](Session::walk) knows about the surroundings between calls.
    noclip: bool,
    walk_state: physics::BodyState,
    /// The keys the player holds, which every report carries.
    held: Keys,
    /// The block the player was in when blocks were last dropped.
    last_prune_block: Option<V3s16>,
    /// A dig [`Session::dig`] started that is waiting out its time.
    pending_dig: Option<PendingDig>,
    /// How many more position reports the server is to get, and when the
    /// next is due. The client repeats a report a few times because they are
    /// unreliable.
    pos_pending: u8,
    pos_next: Option<Duration>,
    pos_last: Option<Duration>,
    pos_interval: Duration,
    /// Parsed node definitions, by content id (see `node_features`).
    features: HashMap<u16, Arc<ContentFeatures>>,
}

/// Outgoing chat: the queue and the allowance that paces it.
#[derive(Debug)]
struct ChatState {
    queue: VecDeque<String>,
    allowance: f32,
    /// When the allowance was last topped up.
    refilled: Duration,
    /// When the next queued message can go.
    next: Option<Duration>,
}

/// Media to try to fetch from remote servers; see
/// [`Session::take_remote_media_job`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMediaJob {
    /// Base URLs, as announced (Luanti appends file names directly, so they
    /// normally end in `/`).
    pub servers: Vec<String>,
    /// The files still needed, with their announced hashes.
    pub files: Vec<MediaAnnouncement>,
}

/// What has arrived while [`State::Joining`].
#[derive(Debug, Default)]
struct Content {
    item_defs: Option<LazyItemDefinitions>,
    node_defs: Option<LazyNodeDefinitions>,
    /// `None` until the announcement; then the files still missing.
    media_pending: Option<HashMap<String, [u8; 20]>>,
    /// A remote download is about to run or is running; `REQUEST_MEDIA` for
    /// what it leaves is held back.
    awaiting_remote: bool,
    remote_job: Option<RemoteMediaJob>,
    /// The files that arrived, or were in the cache, by name.
    media_files: BTreeMap<String, [u8; 20]>,
}

impl Content {
    fn complete(&self) -> bool {
        self.item_defs.is_some()
            && self.node_defs.is_some()
            && self.media_pending.as_ref().is_some_and(HashMap::is_empty)
    }
}

impl<A: AuthProvider> Session<A> {
    /// Starts a session at time `now`, queueing the first `Init`.
    ///
    /// Fails only if the player name is too long to encode.
    pub fn new(config: Config, auth: A, now: Duration) -> Result<Self, SessionError> {
        let init = ToServer::init(&config.player_name);
        let init_payload = init.encode()?;
        let mut session = Self {
            config,
            auth,
            state: State::AwaitingHello,
            error: None,
            outbox: VecDeque::new(),
            events: VecDeque::new(),
            init_payload,
            next_init: None,
            logged_in: false,
            ready_not_before: None,
            server_protocol: None,
            content: Content::default(),
            join_deadline: None,
            world: World::new(),
            daylight: Daylight::default(),
            hud: crate::hud::Hud::default(),
            eye_offsets: [V3f::default(); 2],
            playback: Playback::default(),
            block_acks: Vec::new(),
            inventory: Inventory::new(),
            detached: BTreeMap::new(),
            inventory_formspec: None,
            shown_form: None,
            formspec_prepend: String::new(),
            collision_cache: HashMap::new(),
            noclip: false,
            walk_state: physics::BodyState::default(),
            held: Keys::default(),
            last_prune_block: None,
            pending_dig: None,
            player: Player::new(0),
            pos_pending: 0,
            pos_next: None,
            pos_last: None,
            pos_interval: DEFAULT_POSITION_INTERVAL,
            features: HashMap::new(),
            chat: ChatState {
                queue: VecDeque::new(),
                allowance: CHAT_INITIAL_ALLOWANCE,
                refilled: now,
                next: None,
            },
        };
        session.join_deadline = session.config.join_timeout.map(|t| now + t);
        let view_range = if session.config.track_map {
            session.config.view_range
        } else {
            0
        };
        session.player.set_view_range(view_range);
        session.queue_init(now);
        Ok(session)
    }

    /// Current state.
    pub fn state(&self) -> State {
        self.state
    }

    /// Why the session is [`State::Failed`], if it is.
    pub fn error(&self) -> Option<&SessionError> {
        self.error.as_ref()
    }

    /// The item definitions, once received. Looking one up parses just that
    /// entry.
    pub fn item_defs(&self) -> Option<&LazyItemDefinitions> {
        self.content.item_defs.as_ref()
    }

    /// Lights the map anew around a node that was `old`.
    fn relight(&mut self, pos: V3s16, old: Option<Node>) {
        let (Some(old), Some(nodes)) = (old, &self.content.node_defs) else {
            return;
        };
        // what is not known holds no light and lets none by
        light::relight(&mut self.world, pos, old, |content| {
            let features = nodes.get(content).ok().flatten();
            features.map_or_else(Default::default, |features| light::Kind::of(&features))
        });
    }

    /// The node definitions, once received. Looking one up parses just that
    /// entry.
    pub fn node_defs(&self) -> Option<&LazyNodeDefinitions> {
        self.content.node_defs.as_ref()
    }

    /// The media files that have arrived or were in the cache, each name
    /// with the SHA-1 of its contents.
    pub fn media_files(&self) -> &BTreeMap<String, [u8; 20]> {
        &self.content.media_files
    }

    /// Where media files are kept, [`Config::media_cache`].
    pub fn media_cache(&self) -> Option<&Arc<dyn MediaCache>> {
        self.config.media_cache.as_ref()
    }

    /// The map the server has sent so far. Empty unless [`Config::track_map`]
    /// is on.
    pub fn world(&self) -> &World {
        &self.world
    }

    /// The name of a node type, from the definitions (which must have
    /// arrived), including the built-in `air`, `ignore` and `unknown`.
    pub fn node_name(&self, content: u16) -> Option<&str> {
        self.content.node_defs.as_ref()?.name_of(content)
    }

    /// The definition of a node type, parsed once and kept. A content id the
    /// definitions do not define gets the built-in `unknown` node, as in
    /// Luanti, whose client shows undefined nodes that way. `Ok(None)` before
    /// the node definitions have arrived; an error if the definition does not
    /// parse.
    pub fn node_features(
        &mut self,
        content: u16,
    ) -> Result<Option<Arc<ContentFeatures>>, WireError> {
        if let Some(cached) = self.features.get(&content) {
            return Ok(Some(cached.clone()));
        }
        let Some(defs) = self.content.node_defs.as_ref() else {
            return Ok(None);
        };
        let features = match defs.get(content)? {
            Some(f) => f,
            None => ContentFeatures::unknown(),
        };
        let features = Arc::new(features);
        self.features.insert(content, features.clone());
        Ok(Some(features))
    }

    /// The protocol version the server announced in `Hello`.
    ///
    /// Luanti's client records this without rejecting it. Ferris Luanti targets
    /// protocol 54, so callers may want to check it.
    pub fn server_protocol(&self) -> Option<u16> {
        self.server_protocol
    }

    /// Takes the next payload to send.
    pub fn poll_send(&mut self) -> Option<Outgoing> {
        self.flush_block_acks();
        self.outbox.pop_front()
    }

    /// Turns the blocks received since the last call into acknowledgements,
    /// one message per 255 blocks, so a burst of blocks costs one packet.
    fn flush_block_acks(&mut self) {
        while !self.block_acks.is_empty() {
            let rest = self.block_acks.split_off(self.block_acks.len().min(255));
            let blocks = std::mem::replace(&mut self.block_acks, rest);
            // at most 255 positions, so this cannot fail
            let _ = self.send(&ToServer::GotBlocks { blocks });
        }
    }

    /// Takes the next event.
    pub fn poll_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }

    /// When [`handle_timeout`](Self::handle_timeout) next has work to do: the
    /// next `Init` resend, or the join deadline.
    pub fn next_timeout(&self) -> Option<Duration> {
        let ready = self
            .ready_not_before
            .filter(|_| self.state == State::Joining);
        let deadline = if self.joining_unfinished() {
            self.join_deadline
        } else {
            None
        };
        let position = if self.state == State::Ready {
            self.pos_next
        } else {
            None
        };
        let dig = self.pending_dig.map(|d| d.at);
        [
            self.next_init,
            ready,
            deadline,
            self.chat.next,
            position,
            dig,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// The settings the session was started with.
    pub(crate) fn config(&self) -> &Config {
        &self.config
    }

    /// Ends a session whose connection is gone, so that it takes no more
    /// actions and has nothing left to send.
    pub(crate) fn connection_lost(&mut self) {
        if self.state != State::Denied {
            self.state = State::Failed;
        }
        self.outbox.clear();
        self.next_init = None;
        self.ready_not_before = None;
        self.chat.next = None;
        self.pending_dig = None;
    }

    /// Whether the join is still in progress (not finished, denied or failed).
    fn joining_unfinished(&self) -> bool {
        !matches!(self.state, State::Ready | State::Denied | State::Failed)
    }

    /// Resends `Init` if the server has not answered in time, and fails the
    /// session with [`SessionError::JoinTimedOut`] if the join has stalled.
    pub fn handle_timeout(&mut self, now: Duration) {
        if self.joining_unfinished() && self.join_deadline.is_some_and(|t| now >= t) {
            let waiting = self.waiting_for();
            let _ = self.fail(SessionError::JoinTimedOut(waiting));
            return;
        }
        if self.state == State::Joining && self.ready_not_before.is_some_and(|t| now >= t) {
            self.ready_not_before = None;
            // the pause is over: say so, if all has arrived
            if let Err(error) = self.check_ready() {
                let _ = self.fail(error);
            }
        }
        if self.state == State::AwaitingHello && self.next_init.is_some_and(|t| now >= t) {
            self.queue_init(now);
        }
        if self.chat.next.is_some_and(|t| now >= t) {
            self.drain_chat(now);
        }
        if self.state == State::Ready && self.pos_next.is_some_and(|t| now >= t) {
            self.send_position(now);
        }
        if let Some(dig) = self.pending_dig.filter(|d| now >= d.at) {
            self.pending_dig = None;
            if self.finish_digging(dig.pos, dig.above).is_ok() {
                self.events.push_back(Event::DigFinishSent { pos: dig.pos });
            }
        }
    }

    /// The player's state as the server wants it with a position report or
    /// an interaction, or `None` before the server has placed the player.
    fn player_report(&self) -> Option<PlayerPos> {
        let position = self.player.position()?;
        let scale = |v: V3f| V3f {
            x: v.x * BS,
            y: v.y * BS,
            z: v.z * BS,
        };
        Some(PlayerPos {
            position: scale(position),
            speed: scale(self.player.speed()),
            pitch: self.player.pitch(),
            yaw: self.player.yaw(),
            keys: self.held.bits(),
            fov: self.player.fov(),
            wanted_range: self.player.view_range(),
            camera_inverted: false,
            movement_speed: 0.0,
            movement_direction: 0.0,
        })
    }

    /// Reports the player's state to the server, then schedules the next
    /// report if more are owed.
    fn send_position(&mut self, now: Duration) {
        self.pos_next = None;
        if self.pos_pending == 0 {
            return;
        }
        let Some(report) = self.player_report() else {
            // nothing to report until the server has placed the player
            return;
        };
        let _ = self.send(&ToServer::PlayerPos(report));
        self.pos_pending -= 1;
        self.pos_last = Some(now);
        if self.pos_pending > 0 {
            self.pos_next = Some(now + self.pos_interval);
        }
    }

    /// The block the player is in, once the server has placed it.
    fn player_block(&self) -> Option<V3s16> {
        let p = self.player.position()?;
        Some(block_pos_of(V3s16 {
            x: p.x.round().clamp(-32768.0, 32767.0) as i16,
            y: p.y.round().clamp(-32768.0, 32767.0) as i16,
            z: p.z.round().clamp(-32768.0, 32767.0) as i16,
        }))
    }

    /// Forgets the map blocks more than `distance` blocks from the player's
    /// (counting the larger of the three axis differences) and tells the
    /// server, which will send them again if they come back into range.
    /// Returns how many were dropped, which [`Event::BlocksForgotten`] also
    /// reports, with the blocks. Nothing happens before the server has
    /// placed the player. This is what [`Config::block_margin`] runs
    /// automatically; call it yourself with a distance of your choosing.
    pub fn forget_blocks_beyond(&mut self, distance: u8) -> usize {
        let Some(here) = self.player_block() else {
            return 0;
        };
        let mut far: Vec<V3s16> = self
            .world
            .blocks()
            .map(|(pos, _)| pos)
            .filter(|pos| {
                let d = [
                    i32::from(pos.x) - i32::from(here.x),
                    i32::from(pos.y) - i32::from(here.y),
                    i32::from(pos.z) - i32::from(here.z),
                ];
                d.iter().any(|c| c.unsigned_abs() > u32::from(distance))
            })
            .collect();
        far.sort_by_key(|pos| (pos.x, pos.y, pos.z));
        // 255 positions fit in one message
        for chunk in far.chunks(255) {
            let _ = self.send(&ToServer::DeletedBlocks {
                blocks: chunk.to_vec(),
            });
        }
        let blocks: Vec<_> = far
            .iter()
            .filter_map(|&pos| Some((pos, self.world.remove_block(pos)?)))
            .collect();
        let count = blocks.len();
        if count > 0 {
            self.events.push_back(Event::BlocksForgotten { blocks });
        }
        count
    }

    /// Runs the automatic block dropping if the player is in another block
    /// than the last time.
    fn prune_blocks(&mut self) {
        let Some(margin) = self.config.block_margin else {
            return;
        };
        if !self.config.track_map {
            return;
        }
        let here = self.player_block();
        if here.is_none() || here == self.last_prune_block {
            return;
        }
        self.last_prune_block = here;
        // the server sends one block further than the range asked for
        let distance = u16::from(self.player.view_range()) + 1 + u16::from(margin);
        self.forget_blocks_beyond(distance.min(255) as u8);
    }

    /// Notes that the player's state changed, so the server gets a report
    /// (and a few repeats) no faster than the report interval.
    fn position_changed(&mut self) {
        self.prune_blocks();
        self.pos_pending = POSITION_REPEATS;
        if self.pos_next.is_none() {
            self.pos_next = Some(
                self.pos_last
                    .map_or(Duration::ZERO, |t| t + self.pos_interval),
            );
        }
    }

    /// The local player: position, look, health, privileges.
    pub fn player(&self) -> &Player {
        &self.player
    }

    /// Sets where the player is, in nodes, and reports it to the server. The
    /// server checks the move against its speed limit, and if the player
    /// went too fast puts it back and answers with [`Event::Moved`]. Ferris Luanti
    /// does no physics or collision, so moving along the ground is up to the
    /// program: small steps at the pace of the position reports.
    pub fn set_position(&mut self, position: V3f) {
        self.player.set_position(position);
        self.position_changed();
    }

    /// Sets which way the player looks, in degrees, and reports it.
    ///
    /// This decides what map the server sends: it **only sends blocks in
    /// the camera's view** (the position, pitch, yaw and field of view
    /// reported; `RemoteClient::GetNextBlocks`: "don't generate or send if
    /// not in sight"), apart from the blocks right next to the player. A bot
    /// that never turns sees the ground around it only when it is near, and
    /// one that floats high and looks level gets no map of the ground
    /// below. Face the way you walk, a little downward (pitch 20 or so), as
    /// the example bot does. Nor does it send blocks hidden behind solid
    /// ground (`server_side_occlusion_culling`), so a player inside a hill
    /// gets little more than the blocks around it.
    ///
    /// When the server moves the player ([`Event::Moved`], a teleport
    /// included), it sets the look as well, so set it again after.
    pub fn set_look(&mut self, pitch: f32, yaw: f32) {
        self.player.set_look(pitch, yaw);
        self.position_changed();
    }

    /// The keys the player holds, as the server is told.
    pub fn held_keys(&self) -> Keys {
        self.held
    }

    /// Whether the player goes through nodes, as the last
    /// [`walk`](Self::walk) had it: noclip asked for and the privilege held.
    /// Luanti then shows what there is from inside a node.
    pub fn noclip(&self) -> bool {
        self.noclip
    }

    /// Holds `keys` and reports them; they stay held until changed, here or
    /// by [`walk`](Self::walk), which holds the keys its input does (but
    /// keeps dig, place and zoom).
    pub fn set_held_keys(&mut self, keys: Keys) {
        self.held = keys;
        self.position_changed();
    }

    /// Changes how many blocks around the player the server sends, 0 to 255,
    /// and reports it. See [`Config::view_range`].
    pub fn set_view_range(&mut self, blocks: u8) {
        self.player.set_view_range(blocks);
        self.position_changed();
    }

    /// The player's inventory as the server last sent it. Empty until the
    /// first [`Event::InventoryChanged`]. An action ([`move_items`](Self::move_items),
    /// [`drop_items`](Self::drop_items), [`craft`](Self::craft)) does not change
    /// it: the server's answer does, so wait for the next event.
    pub fn inventory(&self) -> &Inventory {
        &self.inventory
    }

    /// The time of day at `now`, from 0 (midnight) through 12000 (noon) to
    /// 23999, or `None` until the server has said.
    pub fn time_of_day(&self, now: Duration) -> Option<u16> {
        self.daylight.time_of_day(now)
    }

    /// How bright sunlight is at `now`, from 0 to 1000, as Luanti's client
    /// works it out: from the time of day, unless a mod has fixed it. It is
    /// 1000, daylight, until the server has said anything.
    pub fn day_night_ratio(&self, now: Duration) -> u16 {
        self.daylight.day_night_ratio(now)
    }

    /// The name the player joins with, [`Config::player_name`].
    pub fn player_name(&self) -> &str {
        &self.config.player_name
    }

    /// What the server has put on the player's screen.
    pub fn hud(&self) -> &crate::hud::Hud {
        &self.hud
    }

    /// Where the player sees from, in nodes: its eyes, moved by the offset
    /// the server has set for the first-person view, or with `third_person`
    /// by the one for the third-person view, which the camera then moves back
    /// from. `None` before the server has placed the player.
    pub fn camera_position(&self, third_person: bool) -> Option<V3f> {
        let feet = self.player.position()?;
        Some(self.camera_position_at(feet, self.player.yaw(), third_person))
    }

    /// As [`Self::camera_position`], for a player whose feet are at `feet`
    /// and who faces `yaw`: for showing it on the way there.
    pub fn camera_position_at(&self, feet: V3f, yaw: f32, third_person: bool) -> V3f {
        let offset = self.eye_offsets[usize::from(third_person)];
        let (sin, cos) = yaw.to_radians().sin_cos();
        V3f {
            x: feet.x + offset.x * cos - offset.z * sin,
            y: feet.y + self.eye_height() + offset.y,
            z: feet.z + offset.x * sin + offset.z * cos,
        }
    }

    /// How the server wants the view lit, [`Lighting::default`] until it
    /// says.
    pub fn lighting(&self) -> &Lighting {
        &self.daylight.lighting
    }

    /// How many frames an object's animation has gone by at `now` since it
    /// was set: more than none, or less when it plays backwards. `None` if
    /// the object has no such track playing. Where that leaves it depends on
    /// the frame it started at ([`Animation::current_frame`]) and on how
    /// long its mesh is.
    ///
    /// [`Animation::current_frame`]: ferris_luanti_proto::object::Animation::current_frame
    pub fn animation_progress(&self, id: u16, track: &TrackId, now: Duration) -> Option<f32> {
        self.playback.gone(id, track, now)
    }

    /// How many hotbar slots there are: the size the server set
    /// ([`Player::hotbar_itemcount`], 8 until it says), but no more than the
    /// `main` list has (`Player::getMaxHotbarItemcount`). 0 before the `main`
    /// list has been sent.
    pub fn hotbar_size(&self) -> usize {
        self.inventory.list("main").map_or(0, |list| {
            list.items
                .len()
                .min(usize::from(self.player.hotbar_itemcount()))
        })
    }

    /// A detached inventory (one a mod made, which forms refer to as
    /// `detached:name`) as the server last sent it, or `None` if it has none
    /// of that name. Changes arrive as [`Event::DetachedInventoryChanged`].
    pub fn detached_inventory(&self, name: &str) -> Option<&Inventory> {
        self.detached.get(name)
    }

    /// The inventory a form's `list[...]` or an inventory action names:
    /// the player's own (`current_player`, or `player:` with its own name),
    /// a node's (`nodemeta:x,y,z`, once its block and metadata are known) or
    /// a detached one (`detached:name`). `None` if it is not known, which
    /// includes other players' inventories, which the server does not send.
    pub fn inventory_at(&self, location: &InventoryLocation) -> Option<&Inventory> {
        match location {
            InventoryLocation::CurrentPlayer => Some(&self.inventory),
            InventoryLocation::Player(name) if *name == self.config.player_name => {
                Some(&self.inventory)
            }
            InventoryLocation::Player(_) => None,
            InventoryLocation::NodeMeta(pos) => Some(&self.world.metadata(*pos)?.inventory),
            InventoryLocation::Detached(name) => self.detached.get(name),
        }
    }

    /// The names of the detached inventories the server has sent, sorted.
    pub fn detached_inventory_names(&self) -> impl Iterator<Item = &str> {
        self.detached.keys().map(String::as_str)
    }

    /// What the player holds in the selected hotbar slot: the slot
    /// [`Player::wield_index`] of the `main` list. `None` if the server has
    /// not sent a `main` list yet or the slot is past its end; an empty hand
    /// is `Some` of an empty stack.
    pub fn wielded_item(&self) -> Option<&ItemStack> {
        self.inventory
            .item("main", usize::from(self.player.wield_index()))
    }

    /// Asks the server to change an inventory. It decides; if it agrees it
    /// sends the new inventory ([`Event::InventoryChanged`]), and either way
    /// it re-sends the player's lists it thinks the client predicted wrongly.
    /// Luanti's own client also predicts the result locally; Ferris Luanti does
    /// not.
    pub fn inventory_action(&mut self, action: InventoryAction) -> Result<(), InteractError> {
        if self.state != State::Ready {
            return Err(InteractError::NotJoined);
        }
        // a name that cannot be written is the caller's mistake, and no
        // different from the server ignoring it
        let message = ToServer::InventoryAction(action);
        if message.encode().is_err() {
            return Err(InteractError::BadAction);
        }
        let _ = self.send(&message);
        Ok(())
    }

    /// Moves `count` items (0 for the whole stack) from a slot of the
    /// player's own `from_list` to a slot of `to_list`, such as `main` to
    /// `main` to rearrange the hotbar.
    pub fn move_items(
        &mut self,
        count: u16,
        from_list: &str,
        from_index: u32,
        to_list: &str,
        to_index: u32,
    ) -> Result<(), InteractError> {
        self.inventory_action(InventoryAction::Move {
            count,
            from: InventoryLocation::CurrentPlayer,
            from_list: from_list.into(),
            from_index,
            to: InventoryLocation::CurrentPlayer,
            to_list: to_list.into(),
            to_index,
        })
    }

    /// Throws `count` items (0 for the whole stack) from a slot of the
    /// player's own list into the world.
    pub fn drop_items(
        &mut self,
        count: u16,
        from_list: &str,
        from_index: u32,
    ) -> Result<(), InteractError> {
        self.inventory_action(InventoryAction::Drop {
            count,
            from: InventoryLocation::CurrentPlayer,
            from_list: from_list.into(),
            from_index,
        })
    }

    /// Crafts from the player's `craft` list: takes the result `count`
    /// times (0 for as many as fit). Put ingredients in the `craft` list
    /// with [`move_items`](Self::move_items) first.
    pub fn craft(&mut self, count: u16) -> Result<(), InteractError> {
        self.inventory_action(InventoryAction::Craft {
            count,
            craft_inv: InventoryLocation::CurrentPlayer,
        })
    }

    /// What the player holds in the selected slot and in the `hand` list,
    /// as the server sees them (`Player::getWieldedItem`).
    fn held_items(&self) -> (ItemStack, ItemStack) {
        let selected = self.wielded_item().cloned().unwrap_or_default();
        let hand = self.inventory.item("hand", 0).cloned().unwrap_or_default();
        (selected, hand)
    }

    /// The tool capabilities of a stack: its own, else the hand's, else the
    /// default hand's (`ItemStack::getToolCapabilities`). A stack's own
    /// override in its metadata is not read.
    fn tool_capabilities(
        &self,
        stack: &ItemStack,
        hand: Option<&ItemStack>,
    ) -> Result<ToolCapabilities, DigError> {
        let defs = self
            .content
            .item_defs
            .as_ref()
            .ok_or(DigError::NoDefinitions)?;
        let caps_of = |name: &str| -> Result<Option<ToolCapabilities>, DigError> {
            Ok(defs.get(name)?.and_then(|d| d.tool_capabilities))
        };
        if let Some(caps) = caps_of(&stack.name)? {
            return Ok(caps);
        }
        if let Some(hand) = hand
            && let Some(caps) = caps_of(&hand.name)?
        {
            return Ok(caps);
        }
        // the game's hand, the item with the empty name
        Ok(caps_of("")?.unwrap_or_default())
    }

    /// An item's `range`, preferring the stack's `"range"` metadata
    /// (`getToolRange`). Negative if unset.
    fn item_range(&self, stack: &ItemStack) -> Result<f32, DigError> {
        if let Some(r) = stack
            .metadata
            .get("range")
            .and_then(|v| std::str::from_utf8(v).ok())
            .and_then(|t| t.trim().parse::<f32>().ok())
        {
            return Ok(r);
        }
        let defs = self
            .content
            .item_defs
            .as_ref()
            .ok_or(DigError::NoDefinitions)?;
        // an undefined item is the "unknown" item, which sets no range
        Ok(defs.get(&stack.name)?.map_or(-1.0, |d| d.range))
    }

    /// How far the wielded item (or the empty hand) reaches, in nodes: its
    /// `range`, else the hand's, else 4. The server tolerates a target
    /// [`dig::REACH_SLACK`] further; see [`in_reach`](Self::in_reach).
    pub fn reach(&self) -> Result<f32, DigError> {
        let (selected, hand) = self.held_items();
        let tool = if selected.name.is_empty() {
            &hand
        } else {
            &selected
        };
        Ok(dig::tool_range(
            self.item_range(tool)?,
            self.item_range(&hand)?,
        ))
    }

    /// What the player points at with its look: the node or object that
    /// Luanti's client would pick, from the player's eyes and within
    /// [`reach`](Self::reach) (no more than 32 nodes). `None` if that is
    /// nothing, or before the server has placed the player and sent the
    /// definitions. Needs [`Config::track_map`].
    ///
    /// An object's selection box that turns with it is turned only by its
    /// yaw, and taken as the box about what that gives.
    pub fn pointed(&mut self) -> Result<Option<Pointed>, DigError> {
        self.pointed_toward(self.player.pitch(), self.player.yaw())
    }

    /// As [`Self::pointed`], but past objects to the node behind them, as
    /// Luanti's client points while the button it digs with is held.
    pub fn pointed_node(&mut self) -> Result<Option<Pointed>, DigError> {
        self.point(self.player.pitch(), self.player.yaw(), false)
    }

    /// As [`Self::pointed`], for a look other than the one the player has.
    pub fn pointed_toward(&mut self, pitch: f32, yaw: f32) -> Result<Option<Pointed>, DigError> {
        self.point(pitch, yaw, true)
    }

    fn point(&mut self, pitch: f32, yaw: f32, objects: bool) -> Result<Option<Pointed>, DigError> {
        // farther than any item should reach, to bound the search
        const MOST: f32 = 32.0;
        let Some(from) = self.camera_position(false) else {
            return Ok(None);
        };
        if self.content.node_defs.is_none() || self.content.item_defs.is_none() {
            return Ok(None);
        }
        let along = pointing::direction(pitch, yaw);
        let reach = self.reach()?;
        let reach = if reach.is_nan() {
            0.0
        } else {
            reach.clamp(0.0, MOST)
        };
        let numbers = [from.x, from.y, from.z, along.x, along.y, along.z];
        if !numbers.iter().all(|v| v.is_finite()) {
            return Ok(None);
        }
        let (rules, liquids) = self.pointing_rules()?;
        let mut cast = Cast::new(from, along, reach);
        let node = self.nearest_node(&mut cast, from, along, reach, &rules, liquids)?;
        // only what is nearer than that node is found from here on
        let object = objects
            .then(|| self.nearest_object(&mut cast, &rules))
            .flatten();
        Ok(match object.or(node) {
            Some((_, Pointable::Blocking)) | None => None,
            Some((pointed, _)) => Some(pointed),
        })
    }

    /// What the wielded item (or the empty hand) says of pointing.
    fn pointing_rules(&self) -> Result<(Pointabilities, bool), DigError> {
        let (selected, hand) = self.held_items();
        let tool = if selected.name.is_empty() {
            hand
        } else {
            selected
        };
        let defs = self
            .content
            .item_defs
            .as_ref()
            .ok_or(DigError::NoDefinitions)?;
        Ok(match defs.get(&tool.name)? {
            Some(d) => (d.pointabilities.unwrap_or_default(), d.liquids_pointable),
            None => Default::default(),
        })
    }

    /// The nearest node the ray enters, and how it can be pointed at.
    fn nearest_node(
        &mut self,
        cast: &mut Cast,
        from: V3f,
        along: V3f,
        reach: f32,
        rules: &Pointabilities,
        liquids: bool,
    ) -> Result<Option<(Pointed, Pointable)>, DigError> {
        // how far a node's selection box may stick out of it
        const SPILL: f32 = 2.0;
        let span = |from: f32, along: f32| {
            let to = from + along * reach;
            let low = (from.min(to) - SPILL).round() as i16;
            let high = (from.max(to) + SPILL).round() as i16;
            low..=high
        };
        let mut found = None;
        for z in span(from.z, along.z) {
            for y in span(from.y, along.y) {
                for x in span(from.x, along.x) {
                    let at = V3s16 { x, y, z };
                    let middle = V3f {
                        x: f32::from(x),
                        y: f32::from(y),
                        z: f32::from(z),
                    };
                    let around = |v: V3f, by: f32| V3f {
                        x: v.x + by,
                        y: v.y + by,
                        z: v.z + by,
                    };
                    if !cast.crosses(&Aabb {
                        min: around(middle, -SPILL - 0.5),
                        max: around(middle, SPILL + 0.5),
                    }) {
                        continue;
                    }
                    let Some(node) = self.world.node(at) else {
                        continue;
                    };
                    let Some(features) = self.node_features(node.content)? else {
                        continue;
                    };
                    let overridden = pointing::overridden(
                        &rules.nodes,
                        &rules.node_groups,
                        &features.name,
                        |group| features.groups.get(group).is_some_and(|&level| level > 0),
                    );
                    let pointable = match overridden {
                        Some(pointable) => pointable,
                        None if liquids && features.liquid_type != LiquidType::None => {
                            Pointable::Yes
                        }
                        None => features.pointable,
                    };
                    if pointable == Pointable::No {
                        continue;
                    }
                    let mut broken = None;
                    let neighbors = nodebox::connected_neighbors(&features, node, |d| {
                        let next = self.world.node(V3s16 {
                            x: at.x.checked_add(d.x)?,
                            y: at.y.checked_add(d.y)?,
                            z: at.z.checked_add(d.z)?,
                        })?;
                        match self.node_features(next.content) {
                            Ok(f) => Some((next, f?.as_ref().clone())),
                            Err(e) => {
                                broken = Some(e);
                                None
                            }
                        }
                    });
                    if let Some(e) = broken {
                        return Err(e.into());
                    }
                    let boxes: Vec<Aabb> =
                        nodebox::boxes(&features.selection_box, &features, node, neighbors)
                            .into_iter()
                            .map(|b| shifted(b, middle))
                            .collect();
                    let Some(hit) = cast.test(&boxes) else {
                        continue;
                    };
                    // the node the face is on, which a box sticking out of
                    // its node may not be
                    let inward = |v: f32, center: f32| {
                        (if v < center { v + 0.002 } else { v - 0.002 }).round() as i16
                    };
                    let [nx, ny, nz] = hit.normal;
                    let above = V3s16 {
                        x: inward(hit.point.x, hit.center.x).saturating_add(nx),
                        y: inward(hit.point.y, hit.center.y).saturating_add(ny),
                        z: inward(hit.point.z, hit.center.z).saturating_add(nz),
                    };
                    let thing = PointedThing::Node { under: at, above };
                    found = Some((Pointed { thing, boxes }, pointable));
                }
            }
        }
        Ok(found)
    }

    /// The nearest object the ray enters, and how it can be pointed at. The
    /// player and what is attached to it are not looked at.
    fn nearest_object(
        &self,
        cast: &mut Cast,
        rules: &Pointabilities,
    ) -> Option<(Pointed, Pointable)> {
        let own = self
            .world
            .player_object(&self.config.player_name)
            .map(|o| o.id);
        let mut found = None;
        for object in self.world.objects() {
            let carried = object.attachment.as_ref().map(|a| a.parent);
            if own.is_some() && (Some(object.id) == own || carried == own) {
                continue;
            }
            let (Some(p), Some(at)) = (&object.properties, self.world.position_of(object.id))
            else {
                continue;
            };
            let own_say = match p.pointable {
                ObjectPointable::Not => Pointable::No,
                ObjectPointable::Yes => Pointable::Yes,
                ObjectPointable::Blocking => Pointable::Blocking,
            };
            let pointable = pointing::overridden(
                &rules.objects,
                &rules.object_groups,
                &object.name,
                |group| {
                    object
                        .armor_groups
                        .iter()
                        .any(|(name, level)| name == group && *level > 0)
                },
            )
            .unwrap_or(own_say);
            if !p.is_visible || pointable == Pointable::No {
                continue;
            }
            let mut boxed = p.selection_box;
            if p.rotate_selection_box {
                boxed = turned(boxed, object.rotation.y);
            }
            let boxes = [shifted(boxed, at)];
            if cast.test(&boxes).is_some() {
                let pointed = Pointed {
                    thing: PointedThing::Object(object.id),
                    boxes: boxes.to_vec(),
                };
                found = Some((pointed, pointable));
            }
        }
        found
    }

    /// Where the thing the player is attached to puts it, in nodes, if it is
    /// attached to an object the client knows. The bone it is attached to is
    /// not looked at ([`World::position_of`]).
    fn carried_position(&self) -> Option<V3f> {
        let own = self.world.player_object(&self.config.player_name)?;
        own.attachment.as_ref()?;
        let at = self.world.position_of(own.id)?;
        // an attachment to an object that is not known does not apply
        (self.world.object(own.attachment.as_ref()?.parent).is_some()
            && at.x.is_finite()
            && at.y.is_finite()
            && at.z.is_finite())
        .then_some(at)
    }

    /// Whether the player is attached to another object (a boat, a vehicle,
    /// a rideable mob), so that [`walk`](Self::walk) only goes where it
    /// carries the player. Needs [`Config::track_map`].
    pub fn is_attached(&self) -> bool {
        self.carried_position().is_some()
    }

    /// The player's own object properties, once the server has sent them.
    /// Needs [`Config::track_map`], which is what keeps objects.
    fn own_properties(&self) -> Option<&ferris_luanti_proto::object::ObjectProperties> {
        self.world
            .player_object(&self.config.player_name)?
            .properties
            .as_ref()
    }

    /// The physics override the server set for the player (multipliers of
    /// its movement settings), or no change if it has not sent one. [`walk`]
    /// applies the speed, jump and gravity ones. Needs [`Config::track_map`].
    ///
    /// [`walk`]: Self::walk
    pub fn physics_override(&self) -> ferris_luanti_proto::object::PhysicsOverride {
        self.world
            .player_object(&self.config.player_name)
            .and_then(|o| o.physics_override)
            .unwrap_or_default()
    }

    /// How high above the player's feet its eyes are, in nodes: the
    /// `eye_height` the server set in the player's object properties, or
    /// Luanti's default ([`dig::DEFAULT_EYE_HEIGHT`]) until it has, and
    /// always without [`Config::track_map`]. Reach is measured from here.
    pub fn eye_height(&self) -> f32 {
        match self.own_properties() {
            Some(p) if p.eye_height.is_finite() => p.eye_height,
            _ => dig::DEFAULT_EYE_HEIGHT,
        }
    }

    /// How far the center of the node at `pos` is from the player's eyes, in
    /// nodes, as the server measures it. `None` before the server has placed
    /// the player. The eye height is [`eye_height`](Self::eye_height).
    pub fn distance_to_node(&self, pos: V3s16) -> Option<f32> {
        let p = self.player.position()?;
        let (dx, dy, dz) = (
            f32::from(pos.x) - p.x,
            f32::from(pos.y) - (p.y + self.eye_height()),
            f32::from(pos.z) - p.z,
        );
        Some((dx * dx + dy * dy + dz * dz).sqrt())
    }

    /// Whether the server would accept an interaction with the node at `pos`
    /// from where the player is, with what it wields. This is the server's
    /// anti-cheat limit, not what Luanti's client would let you point at.
    /// (It is only checked when the server's `anticheat_flags` includes
    /// `interaction`, the default, and it is not singleplayer.) `Ok(None)`
    /// before the server has placed the player.
    pub fn in_reach(&self, pos: V3s16) -> Result<Option<bool>, DigError> {
        let range = self.reach()?;
        Ok(self
            .distance_to_node(pos)
            .map(|d| dig::within_reach(d, range)))
    }

    /// How digging the node at `pos` would go with what the player wields:
    /// whether it can be dug, for how long, and how much the tool wears.
    /// This is the server's own calculation (`getDigParams`), including its
    /// fallback to the hand when the tool cannot dig the node. It needs the
    /// map block, the definitions and the inventory to have arrived. Digging
    /// in a game that overrides a stack's tool capabilities in its metadata
    /// gives the wrong answer.
    pub fn dig_params(&self, pos: V3s16) -> Result<DigParams, DigError> {
        let id = self.world.node(pos).ok_or(DigError::UnknownNode)?.content;
        let nodes = self
            .content
            .node_defs
            .as_ref()
            .ok_or(DigError::NoDefinitions)?;
        let features = nodes.get(id)?.ok_or(DigError::UnknownNode)?;
        let (selected, hand) = self.held_items();
        let tool = if selected.name.is_empty() {
            &hand
        } else {
            &selected
        };
        let caps = self.tool_capabilities(tool, Some(&hand))?;
        let mut params = dig::dig_params(&features.groups, &caps, tool.wear);
        if !params.diggable {
            // "If can't dig, try hand"
            let caps = self.tool_capabilities(&hand, None)?;
            params = dig::dig_params(&features.groups, &caps, 0);
        }
        Ok(params)
    }

    /// Digs the node at `pos`: checks it can be dug with what the player
    /// wields and is in reach, sends the start, and schedules the finish for
    /// when the dig time is up (the session sends it from
    /// [`handle_timeout`](Self::handle_timeout), and reports
    /// [`Event::DigFinishSent`]). Returns what the dig will take. The server
    /// then breaks the node ([`Event::NodeChanged`]) if it agrees, and does
    /// not say if it does not: it limits how many dig-times a player can
    /// bank, so many instant digs in a row can be refused.
    ///
    /// Starting another dig, or [`stop_digging`](Self::stop_digging), cancels
    /// the pending finish. The face the dig is "from" is the one toward the
    /// player.
    pub fn dig(&mut self, pos: V3s16, now: Duration) -> Result<DigParams, DigError> {
        if self.state != State::Ready {
            return Err(DigError::NotJoined);
        }
        let params = self.dig_params(pos)?;
        if !params.diggable {
            return Err(DigError::NotDiggable);
        }
        match self.in_reach(pos)? {
            None => return Err(DigError::NoPosition),
            Some(false) => return Err(DigError::OutOfReach),
            Some(true) => {}
        }
        let above = self.face_toward_player(pos);
        // the checks above leave only a state error, which cannot happen
        let _ = self.start_digging(pos, above);
        let takes = Duration::from_secs_f32(params.time.clamp(0.0, 3600.0));
        self.pending_dig = Some(PendingDig {
            pos,
            above,
            at: now + takes + DIG_MARGIN,
            started: now,
            takes,
        });
        Ok(params)
    }

    /// The dig [`Self::dig`] started and has yet to finish.
    pub fn digging(&self) -> Option<Digging> {
        self.pending_dig.map(|d| Digging {
            pos: d.pos,
            started: d.started,
            takes: d.takes,
        })
    }

    /// The node next to `pos` on the side the player is on.
    fn face_toward_player(&self, pos: V3s16) -> V3s16 {
        let Some(p) = self.player.position() else {
            return V3s16 {
                y: pos.y + 1,
                ..pos
            };
        };
        let d = [
            p.x - f32::from(pos.x),
            p.y + self.eye_height() - f32::from(pos.y),
            p.z - f32::from(pos.z),
        ];
        let axis = (0..3)
            .max_by(|&a, &b| d[a].abs().total_cmp(&d[b].abs()))
            .unwrap_or(1);
        let step: i16 = if d[axis] < 0.0 { -1 } else { 1 };
        let mut above = pos;
        match axis {
            0 => above.x = above.x.saturating_add(step),
            1 => above.y = above.y.saturating_add(step),
            _ => above.z = above.z.saturating_add(step),
        }
        above
    }

    /// The physics settings the walker uses: what the server sent in
    /// `TOCLIENT_MOVEMENT`, or Luanti's defaults until it does.
    fn physics_params(&self) -> Params {
        let mut params = Params::default();
        // the collision box the server set (`GenericCAO::processMessage`);
        // one that is not a box keeps the default
        if let Some(p) = self.own_properties() {
            let b = p.collision_box;
            let finite = [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]
                .iter()
                .all(|v| v.is_finite());
            if finite && b.min.x <= b.max.x && b.min.y <= b.max.y && b.min.z <= b.max.z {
                params.collision_box = b;
            }
        }
        let over = self.physics_override();
        // a nonsense value from the server, or a multiplier that is not a
        // number or is negative, keeps what there was
        let ok = |v: f32| v.is_finite() && v >= 0.0;
        let set = |target: &mut f32, value: f32| {
            if ok(value) {
                *target = value;
            }
        };
        let scale = |target: &mut f32, factor: f32| {
            if ok(factor) {
                *target *= factor;
            }
        };
        if let Some(m) = self.player.movement() {
            set(&mut params.walk_speed, m.speed_walk);
            set(&mut params.crouch_speed, m.speed_crouch);
            set(&mut params.climb_speed, m.speed_climb);
            set(&mut params.fast_speed, m.speed_fast);
            set(&mut params.jump_speed, m.speed_jump);
            if ok(m.gravity) {
                params.gravity = m.gravity * physics::GRAVITY_FACTOR;
            }
            if ok(m.liquid_sink) {
                params.liquid_gravity = m.liquid_sink * physics::GRAVITY_FACTOR;
            }
            // the settings are in nodes; the accelerations and fluidity of
            // `LocalPlayer` are in `BS` units
            if ok(m.acceleration_default) {
                params.acceleration_default = m.acceleration_default * physics::BS;
            }
            if ok(m.acceleration_air) {
                params.acceleration_air = m.acceleration_air * physics::BS;
            }
            if ok(m.acceleration_fast) {
                params.acceleration_fast = m.acceleration_fast * physics::BS;
            }
            if ok(m.liquid_fluidity) {
                params.fluidity = m.liquid_fluidity * physics::BS;
            }
            if ok(m.liquid_fluidity_smooth) {
                params.fluidity_smooth = m.liquid_fluidity_smooth * physics::BS;
            }
        }
        // what a game changes (`LocalPlayer::applyControl`, `ClientEnvironment::step`)
        scale(&mut params.walk_speed, over.speed_walk);
        scale(&mut params.crouch_speed, over.speed_crouch);
        scale(&mut params.climb_speed, over.speed_climb);
        scale(&mut params.fast_speed, over.speed_fast);
        scale(&mut params.jump_speed, over.jump);
        scale(&mut params.gravity, over.gravity);
        scale(&mut params.liquid_gravity, over.liquid_sink);
        scale(&mut params.acceleration_default, over.acceleration_default);
        scale(&mut params.acceleration_air, over.acceleration_air);
        scale(&mut params.acceleration_fast, over.acceleration_fast);
        set(&mut params.speed_factor, over.speed);
        if ok(over.liquid_fluidity) {
            params.fluidity *= over.liquid_fluidity.max(1.0);
        }
        scale(&mut params.fluidity_smooth, over.liquid_fluidity_smooth);
        params.sneak = over.sneak;
        params.sneak_glitch = over.sneak_glitch;
        params.fly_allowed = self.player.has_privilege("fly");
        params.fast_allowed = self.player.has_privilege("fast");
        params.noclip_allowed = self.player.has_privilege("noclip");
        params
    }

    /// Moves the player by what walking for `dt` seconds would do: gravity,
    /// collision with the map, a jump if asked. It updates the position
    /// (reported to the server as usual) and the speed. Call it about as
    /// often as the server wants position reports
    /// ([`Event::Authenticated`]'s `send_interval`, around every 0.1 s); it
    /// advances at most a quarter of a second at a time.
    ///
    /// This is a simplified model of Luanti's client physics, see
    /// [`physics`]. In particular it needs the node definitions and the
    /// map blocks around the player: nodes in blocks not loaded are solid,
    /// so a bot does not walk off the known map, and without
    /// [`Config::track_map`] it just falls forever.
    pub fn walk(&mut self, input: WalkInput, dt: f32) -> Result<(), WalkError> {
        if self.state != State::Ready {
            return Err(WalkError::NotJoined);
        }
        let position = self.player.position().ok_or(WalkError::NoPosition)?;
        // attached to something: it carries the player (`LocalPlayer::move`
        // copies the position of the player's object, and `applyControl` stops
        // the speed)
        if let Some(carried) = self.carried_position() {
            self.player.set_position(carried);
            self.player.set_speed(V3f::default());
            self.walk_state = physics::BodyState::default();
            self.position_changed();
            return Ok(());
        }
        let walking = Keys::for_walk(&input, self.player.yaw());
        self.held = Keys {
            dig: self.held.dig,
            place: self.held.place,
            zoom: self.held.zoom,
            ..walking
        };
        let params = self.physics_params();
        self.noclip = input.noclip && params.noclip_allowed;
        let body = self.stepped(position, input, &params, dt);
        self.walk_state = body.state;
        if let Some(impact) = body.state.impact {
            self.hurt_by_fall(impact);
        }
        self.player.set_position(body.position);
        self.player.set_speed(body.velocity);
        self.player.set_on_ground(body.on_ground);
        self.position_changed();
        Ok(())
    }

    /// The body a step of walking from `position` leaves.
    fn stepped(&mut self, position: V3f, input: WalkInput, params: &Params, dt: f32) -> Body {
        let mut body = Body {
            position,
            velocity: self.player.speed(),
            on_ground: self.player.on_ground(),
            state: self.walk_state,
        };
        let objects = self.nearby_object_boxes(position);
        let mut solids = MapSolids {
            world: &self.world,
            remembered: None,
            defs: self.content.node_defs.as_ref(),
            cache: &mut self.collision_cache,
            objects,
        };
        physics::step(&mut body, input, params, dt, &mut solids);
        body
    }

    /// Whether a step of walking with `input` would take the player lower:
    /// what held it up may have been dug away. Nothing is moved or sent.
    pub fn would_fall(&mut self, input: WalkInput) -> bool {
        // long enough to drop by what can be told apart
        const STEP: f32 = 0.09;
        if self.state != State::Ready || self.carried_position().is_some() {
            return false;
        }
        let Some(position) = self.player.position() else {
            return false;
        };
        let params = self.physics_params();
        let body = self.stepped(position, input, &params, STEP);
        body.position.y < position.y - 0.001
    }

    /// Tells the server of the health a landing took, as Luanti's client
    /// does: the server has no other way to know of a fall. It answers with
    /// the new health.
    fn hurt_by_fall(&mut self, impact: physics::Impact) {
        let group = |name: &str| {
            let own = self.world.player_object(&self.config.player_name);
            own.and_then(|o| o.armor_groups.iter().find(|(n, _)| n == name))
                .map_or(0, |(_, rating)| *rating)
        };
        if group("immortal") != 0 || self.player.hp() == Some(0) {
            return;
        }
        let (node_percent, player_percent) = match impact.node {
            Some(pos) => {
                let features = self.world.node(pos).and_then(|n| {
                    let defs = self.content.node_defs.as_ref()?;
                    defs.get(n.content).ok()?
                });
                let node = features.map_or(0, |f| physics::Medium::of(&f).fall_damage_add_percent);
                (node, group("fall_damage_add_percent"))
            }
            None => (0, 0),
        };
        let amount = physics::fall_damage(impact.speed, node_percent, player_percent);
        if amount > 0 {
            let _ = self.send(&ToServer::Damage { amount });
        }
    }

    /// How the node at `pos` hurts a player in it, which
    /// [`Hazard::is_dangerous`](crate::physics::Hazard::is_dangerous) sums
    /// up. `None` if the node is not known: its part of the map is not
    /// loaded, or there is no definition for it. Only the node's definition
    /// counts: damage a mod deals from its own code does not show.
    pub fn hazard_at(&self, pos: V3s16) -> Option<crate::physics::Hazard> {
        let node = self.world.node(pos)?;
        let features = self.content.node_defs.as_ref()?.get(node.content).ok()??;
        Some(physics::Medium::of(&features).hazard)
    }

    /// Finds a way on foot from where the player is to the node `to` (where
    /// the feet should be), as the nodes to stand on in turn; see
    /// [`path`](crate::path) for what it can do. Follow it with a
    /// [`PathFollower`](crate::path::PathFollower) and [`walk`](Self::walk).
    /// It looks at the loaded map and the node definitions (without them
    /// every node but air is solid), and not at objects.
    pub fn find_path(
        &mut self,
        to: V3s16,
        options: &crate::path::PathOptions,
    ) -> Result<Vec<V3s16>, crate::path::PathError> {
        self.find_path_with(to, options, &HashMap::new())
    }

    /// [`find_path`](Self::find_path), going by `remembered` blocks (by their
    /// position in blocks) wherever none is loaded: long-term memory can
    /// provide them, leaving out any too old to trust. Walking there still
    /// waits for the server to send the real blocks.
    pub fn find_path_with(
        &mut self,
        to: V3s16,
        options: &crate::path::PathOptions,
        remembered: &HashMap<V3s16, MapBlock>,
    ) -> Result<Vec<V3s16>, crate::path::PathError> {
        let from = self
            .player
            .position()
            .and_then(crate::path::feet_node)
            .ok_or(crate::path::PathError::NoPosition)?;
        let mut solids = MapSolids {
            world: &self.world,
            remembered: Some(remembered),
            defs: self.content.node_defs.as_ref(),
            cache: &mut self.collision_cache,
            objects: Vec::new(),
        };
        crate::path::find_path(&mut solids, from, to, options)
    }

    /// The collision boxes of the objects the body may run into, in nodes
    /// (`add_object_boxes` in `collision.cpp`): other objects that are
    /// `physical` and collide with objects, near `position`, where attached
    /// ones are carried by what they are attached to
    /// ([`World::position_of`]). The player's own object is left out, and so
    /// are the objects attached directly to it.
    fn nearby_object_boxes(&self, position: V3f) -> Vec<ferris_luanti_proto::content::Aabb> {
        // how far away anything could matter within one walk call
        const RANGE: f32 = 20.0;
        let own = self
            .world
            .player_object(&self.config.player_name)
            .map(|o| o.id);
        let finite = |v: V3f| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        self.world
            .objects()
            .filter(|o| Some(o.id) != own && o.attachment.as_ref().map(|a| a.parent) != own)
            .filter_map(|o| {
                let p = o.properties.as_ref()?;
                let at = self.world.position_of(o.id)?;
                if !(p.physical && p.collide_with_objects) || !finite(at) {
                    return None;
                }
                let (dx, dy, dz) = (at.x - position.x, at.y - position.y, at.z - position.z);
                if dx.abs() > RANGE || dy.abs() > RANGE || dz.abs() > RANGE {
                    return None;
                }
                let b = p.collision_box;
                let place = |v: V3f| V3f {
                    x: v.x + at.x,
                    y: v.y + at.y,
                    z: v.z + at.z,
                };
                let boxed = ferris_luanti_proto::content::Aabb {
                    min: place(b.min),
                    max: place(b.max),
                };
                finite(boxed.min)
                    .then_some(boxed)
                    .filter(|_| finite(boxed.max))
            })
            .collect()
    }

    /// The formspec of the player's own inventory screen, once the server
    /// has sent it (`TOCLIENT_INVENTORY_FORMSPEC`). Open it with
    /// [`open_form`](Self::open_form).
    pub fn inventory_formspec(&self) -> Option<&str> {
        self.inventory_formspec.as_deref()
    }

    /// The text the server wants put in front of every formspec
    /// (`TOCLIENT_FORMSPEC_PREPEND`), empty if none.
    pub fn formspec_prepend(&self) -> &str {
        &self.formspec_prepend
    }

    /// Opens a formspec: parses it with the server's prepended text (unless
    /// the formspec says `no_prepend[]`) and returns the form to fill in.
    pub fn open_form(&self, formspec: &str) -> Form {
        Form::new(Formspec::parse_with_prepend(
            formspec,
            &self.formspec_prepend,
        ))
    }

    /// The form a Luanti client would have on its screen now, other than the
    /// inventory screen: one the server shows, or a node's own after a right
    /// click on it. It is closed by the server, by an answer with `quit`
    /// in it, by death (the death screen takes its place) and, for a node's,
    /// by the node's form going away.
    pub fn shown_form(&self) -> Option<&ShownForm> {
        self.shown_form.as_ref()
    }

    /// The form of a node that has one in its metadata (a sign, the old
    /// kind of chest): the `formspec` field, with `${name}` texts filled
    /// from the node's other fields. Luanti's client opens this when the
    /// player right-clicks such a node and nothing else claims the click.
    /// `None` if the node has no metadata or no such field (many nodes
    /// show their form from the server instead, see
    /// [`Event::ShowFormspec`]).
    pub fn node_formspec(&self, pos: V3s16) -> Option<Form> {
        let meta = self.world.metadata(pos)?;
        let text = meta.text("formspec").filter(|t| !t.is_empty())?;
        let mut spec = Formspec::parse_with_prepend(&text, &self.formspec_prepend);
        spec.resolve_metadata(meta);
        Some(Form::new(spec))
    }

    /// Sends the answer to a form the server showed ([`Event::ShowFormspec`])
    /// or to the inventory screen (`formname` empty). A form with `quit` in
    /// its answer is closed afterward, by the server's account.
    pub fn send_form_fields(
        &mut self,
        formname: &str,
        answer: &Submission,
    ) -> Result<(), InteractError> {
        self.send_fields(ToServer::InventoryFields {
            formname: formname.to_string(),
            fields: answer.fields.clone(),
        })?;
        if answer.fields.contains_key("quit")
            && matches!(&self.shown_form,
                Some(ShownForm::Server { formname: shown, .. }) if shown == formname)
        {
            self.shown_form = None;
        }
        Ok(())
    }

    /// Comes back to life after [`Event::Died`], as the death screen's button
    /// does. The server answers with the new health and position. Fails with
    /// [`InteractError::NotDead`] unless the health is 0.
    pub fn respawn(&mut self) -> Result<(), InteractError> {
        if self.state != State::Ready {
            return Err(InteractError::NotJoined);
        }
        if self.player.hp() != Some(0) {
            return Err(InteractError::NotDead);
        }
        let fields = ["btn_respawn", "quit"]
            .map(|name| (name.to_string(), "true".to_string()))
            .into();
        self.send_form_fields(DEATH_FORMNAME, &Submission { fields })
    }

    /// Sends the answer to a node's form ([`node_formspec`](Self::node_formspec)).
    /// The server needs the `interact` privilege and the node within the
    /// reach of the wielded item ([`Session::in_reach`]).
    pub fn send_node_fields(
        &mut self,
        pos: V3s16,
        formname: &str,
        answer: &Submission,
    ) -> Result<(), InteractError> {
        self.send_fields(ToServer::NodeMetaFields {
            pos,
            formname: formname.to_string(),
            fields: answer.fields.clone(),
        })?;
        if answer.fields.contains_key("quit") && self.shown_form == Some(ShownForm::Node { pos }) {
            self.shown_form = None;
        }
        Ok(())
    }

    fn send_fields(&mut self, message: ToServer) -> Result<(), InteractError> {
        if self.state != State::Ready {
            return Err(InteractError::NotJoined);
        }
        if message.encode().is_err() {
            return Err(InteractError::BadAction);
        }
        let _ = self.send(&message);
        Ok(())
    }

    /// Selects a hotbar slot, counting from 0, and tells the server. The
    /// server ignores a slot beyond the hotbar, so this refuses one with
    /// [`InteractError::NoSuchSlot`] instead: see
    /// [`hotbar_size`](Self::hotbar_size), which is 0 until the `main` list
    /// has arrived.
    pub fn set_wield_index(&mut self, slot: u16) -> Result<(), InteractError> {
        if self.state != State::Ready {
            return Err(InteractError::NotJoined);
        }
        // the server ignores a slot past the hotbar, so do not pretend
        if usize::from(slot) >= self.hotbar_size() {
            return Err(InteractError::NoSuchSlot);
        }
        self.player.set_wield_index(slot);
        let _ = self.send(&ToServer::PlayerItem(slot));
        Ok(())
    }

    /// Sends an interaction with the player's current position, look and
    /// selected slot (the server applies those first, then checks the target
    /// is within reach of the player's eyes). Nothing in the reply says
    /// whether it worked: a dug node arrives as [`Event::NodeChanged`], a
    /// refusal as the server putting the node back, and everything else
    /// through whatever the game does.
    ///
    /// The server needs the `interact` privilege ([`Player::has_privilege`]).
    pub fn interact(
        &mut self,
        action: InteractAction,
        pointed: PointedThing,
    ) -> Result<(), InteractError> {
        // a dig that is given up is not to be completed when its time is up
        if action == InteractAction::StopDigging {
            self.pending_dig = None;
        }
        if self.state != State::Ready {
            return Err(InteractError::NotJoined);
        }
        let player = self.player_report().ok_or(InteractError::NoPosition)?;
        let item = self.player.wield_index();
        let _ = self.send(&ToServer::Interact {
            action,
            item,
            pointed,
            player,
        });
        // Luanti's client opens a node's own form itself, and the server is
        // not told that it did
        if action == InteractAction::Place
            && let PointedThing::Node { under, .. } = pointed
            && !self.held_keys().sneak
            && self.player.has_privilege("interact")
            && self.has_node_form(under)
        {
            self.shown_form = Some(ShownForm::Node { pos: under });
        }
        Ok(())
    }

    /// Whether the node at `pos` has a form of its own.
    fn has_node_form(&self, pos: V3s16) -> bool {
        self.world
            .metadata(pos)
            .and_then(|meta| meta.text("formspec"))
            .is_some_and(|text| !text.is_empty())
    }

    /// Starts digging the node at `pos` (`interact` with
    /// [`InteractAction::StartDigging`]). `above` is the empty node on the
    /// side being dug from, as Luanti's client sends it. The server only
    /// breaks the node if [`finish_digging`](Self::finish_digging) follows
    /// after about as long as the tool needs: see that method.
    pub fn start_digging(&mut self, pos: V3s16, above: V3s16) -> Result<(), InteractError> {
        self.pending_dig = None;
        self.interact(
            InteractAction::StartDigging,
            PointedThing::Node { under: pos, above },
        )
    }

    /// Says digging finished. The server checks that this node was the one
    /// being dug, that the wielded tool (or the hand) can dig it, and that
    /// enough time has passed since [`start_digging`](Self::start_digging),
    /// by Luanti's digging-time rules and `anticheat_flags` (which may be
    /// off). Ferris Luanti does not compute the dig time; waiting a second or two
    /// is usually enough by hand on soft nodes, longer for hard ones.
    pub fn finish_digging(&mut self, pos: V3s16, above: V3s16) -> Result<(), InteractError> {
        self.interact(
            InteractAction::DiggingCompleted,
            PointedThing::Node { under: pos, above },
        )
    }

    /// Gives up the dig started with [`start_digging`](Self::start_digging)
    /// or [`dig`](Self::dig), as letting go of the dig button does.
    pub fn stop_digging(&mut self) -> Result<(), InteractError> {
        self.interact(InteractAction::StopDigging, PointedThing::Nothing)
    }

    /// Places the wielded item against the node `under`, on the side of the
    /// empty node `above` (the node the item would occupy).
    pub fn place(&mut self, under: V3s16, above: V3s16) -> Result<(), InteractError> {
        self.interact(InteractAction::Place, PointedThing::Node { under, above })
    }

    /// Punches an object (for a player or a mob, that is
    /// [`InteractAction::StartDigging`] pointed at it).
    pub fn punch(&mut self, object_id: u16) -> Result<(), InteractError> {
        self.interact(
            InteractAction::StartDigging,
            PointedThing::Object(object_id),
        )
    }

    /// Right-clicks an object, such as a mob or a boat: the server runs the
    /// object's own response, with the wielded item.
    pub fn interact_object(&mut self, object_id: u16) -> Result<(), InteractError> {
        self.interact(InteractAction::Place, PointedThing::Object(object_id))
    }

    /// Uses the wielded item on what is pointed at, as a left click does with
    /// an item that has a use of its own (such as food).
    pub fn use_item(&mut self, pointed: PointedThing) -> Result<(), InteractError> {
        self.interact(InteractAction::Use, pointed)
    }

    /// Uses the wielded item on nothing, as a right click on air does.
    pub fn activate(&mut self) -> Result<(), InteractError> {
        self.interact(InteractAction::Activate, PointedThing::Nothing)
    }

    /// Queues a line of chat for sending. It goes out at once if the
    /// allowance ([`ChatLimits`]) permits, otherwise as soon as it refills;
    /// the timer is part of [`next_timeout`](Self::next_timeout).
    ///
    /// A line starting with `/` is a command; see
    /// [`send_command`](Self::send_command). Answers arrive later as
    /// [`Event::Chat`].
    pub fn send_chat(&mut self, text: &str, now: Duration) -> Result<(), ChatError> {
        if self.state != State::Ready {
            return Err(ChatError::NotJoined);
        }
        if text.trim().is_empty() {
            return Err(ChatError::Empty);
        }
        if text.contains(['\r', '\n']) {
            return Err(ChatError::Newline);
        }
        if text.encode_utf16().count() > ferris_luanti_proto::wire::WIDE_STRING_MAX_LEN {
            return Err(ChatError::TooLong);
        }
        if self
            .config
            .chat
            .max_queue
            .is_some_and(|max| self.chat.queue.len() >= max)
        {
            return Err(ChatError::QueueFull);
        }
        self.chat.queue.push_back(text.to_string());
        self.drain_chat(now);
        Ok(())
    }

    /// Runs a server chat command: sends `/command args`, or `/command` if
    /// `args` is empty. A leading `/` on `command` is accepted. The server's
    /// answer is an ordinary [`Event::Chat`]; the protocol does not tie it to
    /// the command that caused it.
    pub fn send_command(
        &mut self,
        command: &str,
        args: &str,
        now: Duration,
    ) -> Result<(), ChatError> {
        let command = command.strip_prefix('/').unwrap_or(command);
        if command.is_empty() || command.contains([' ', '\r', '\n']) {
            return Err(ChatError::BadCommand);
        }
        let line = if args.trim().is_empty() {
            format!("/{command}")
        } else {
            format!("/{command} {}", args.trim_start())
        };
        self.send_chat(&line, now)
    }

    /// How many chat lines are waiting for their turn.
    pub fn queued_chat(&self) -> usize {
        self.chat.queue.len()
    }

    /// Tops up the allowance and sends as many queued lines as it covers.
    fn drain_chat(&mut self, now: Duration) {
        let limits = self.config.chat;
        let elapsed = now.saturating_sub(self.chat.refilled).as_secs_f32();
        self.chat.refilled = now;
        self.chat.allowance =
            (self.chat.allowance + elapsed * limits.per_second.max(0.0)).min(limits.burst);
        while self.chat.allowance >= 1.0 {
            let Some(text) = self.chat.queue.pop_front() else {
                break;
            };
            self.chat.allowance -= 1.0;
            // the text was checked when it was queued, so this cannot fail
            let _ = self.send(&ToServer::Chat { message: text });
        }
        self.chat.next = if self.chat.queue.is_empty() || limits.per_second <= 0.0 {
            None
        } else {
            let wait = (1.0 - self.chat.allowance) / limits.per_second;
            Some(now + Duration::from_secs_f32(wait.max(0.0)))
        };
    }

    /// Describes what the join is currently waiting for.
    fn waiting_for(&self) -> String {
        match self.state {
            State::AwaitingHello => "the server's hello".into(),
            State::Authenticating(_) => "authentication to finish".into(),
            _ => {
                let mut parts = Vec::new();
                if self.content.item_defs.is_none() {
                    parts.push("item definitions".to_string());
                }
                if self.content.node_defs.is_none() {
                    parts.push("node definitions".to_string());
                }
                match &self.content.media_pending {
                    None => parts.push("the media announcement".to_string()),
                    Some(p) if !p.is_empty() => parts.push(format!("{} media file(s)", p.len())),
                    Some(_) => {}
                }
                parts.join(", ")
            }
        }
    }

    /// A value that changes whenever the join advances.
    fn progress(&self) -> (State, bool, bool, Option<usize>) {
        (
            self.state,
            self.content.item_defs.is_some(),
            self.content.node_defs.is_some(),
            self.content.media_pending.as_ref().map(HashMap::len),
        )
    }

    fn queue_init(&mut self, now: Duration) {
        let init = ToServer::init(&self.config.player_name);
        self.outbox.push_back(Outgoing {
            channel: init.channel(),
            reliable: init.reliable(),
            payload: self.init_payload.clone(),
        });
        self.next_init = Some(now + INIT_RESEND_INTERVAL);
    }

    fn send(&mut self, msg: &ToServer) -> Result<(), SessionError> {
        self.outbox.push_back(Outgoing {
            channel: msg.channel(),
            reliable: msg.reliable(),
            payload: msg.encode()?,
        });
        Ok(())
    }

    fn fail(&mut self, error: SessionError) -> Result<(), SessionError> {
        self.state = State::Failed;
        self.next_init = None;
        self.error = Some(error.clone());
        Err(error)
    }

    /// Processes one payload received from the server (command id first).
    ///
    /// Messages that make no sense in the current state are ignored, as
    /// Luanti's client does. A payload that fails to decode returns an error
    /// without changing state. Protocol-level failures move the session to
    /// [`State::Failed`] and return the error.
    pub fn handle_payload(&mut self, payload: &[u8], now: Duration) -> Result<(), SessionError> {
        if matches!(self.state, State::Denied | State::Failed) {
            return Ok(());
        }
        let before = self.progress();
        let result = self.dispatch(payload, now);
        if std::mem::take(&mut self.logged_in)
            && self
                .server_protocol
                .is_some_and(|p| p < PROTOCOL_REJOIN_SAFE)
        {
            self.ready_not_before = Some(now + REJOIN_PAUSE);
        }
        if self.progress() != before {
            self.join_deadline = self.config.join_timeout.map(|t| now + t);
        }
        result
    }

    fn dispatch(&mut self, payload: &[u8], now: Duration) -> Result<(), SessionError> {
        // before the hello, nothing depends on the version
        let protocol = self.server_protocol.unwrap_or(LATEST_PROTOCOL_VERSION);
        let message = ToClient::decode_for(payload, protocol)?;
        self.handle_message(message, now)
    }

    fn handle_message(&mut self, message: ToClient, now: Duration) -> Result<(), SessionError> {
        let handled = self.take_in(message, now);
        // a node's form goes with the node, or with its metadata
        if let Some(ShownForm::Node { pos }) = self.shown_form
            && !self.has_node_form(pos)
        {
            self.shown_form = None;
        }
        handled
    }

    fn take_in(&mut self, message: ToClient, now: Duration) -> Result<(), SessionError> {
        if let ToClient::Movement(movement) = &message {
            // kept for [`Session::walk`]; the message still goes on as usual
            self.player.set_movement(*movement);
        }
        // kept for screenshots and the like; also passed on as usual
        self.daylight.follow(&message, now);
        match (self.state, message) {
            (
                _,
                ToClient::AccessDenied {
                    reason,
                    custom_reason,
                    reconnect,
                },
            ) => {
                self.state = State::Denied;
                self.next_init = None;
                self.events.push_back(Event::Denied {
                    reason,
                    custom_reason,
                    reconnect,
                });
                Ok(())
            }
            (
                State::AwaitingHello,
                ToClient::Hello {
                    serialization_version,
                    protocol_version,
                    auth_methods,
                },
            ) => self.on_hello(serialization_version, protocol_version, auth_methods),
            (
                State::Authenticating(Mechanism::Srp | Mechanism::LegacyPassword),
                ToClient::SrpBytesSB { bytes_s, bytes_b },
            ) => match self.auth.challenge(&bytes_s, &bytes_b) {
                Ok(msg) => self.send(&msg),
                Err(e) => self.fail(e.into()),
            },
            (
                State::Authenticating(_),
                ToClient::AuthAccept {
                    map_seed,
                    send_interval,
                    sudo_auth_methods,
                },
            ) => {
                self.state = State::Joining;
                // the server's recommended interval between position
                // reports; a nonsense value keeps the default
                if send_interval.is_finite() && (0.02..=2.0).contains(&send_interval) {
                    self.pos_interval = Duration::from_secs_f32(send_interval);
                }
                self.events.push_back(Event::Authenticated {
                    map_seed,
                    send_interval,
                    sudo_auth_methods,
                });
                self.logged_in = true;
                let init2 = ToServer::Init2 {
                    language: self.config.language.clone().into_bytes(),
                };
                self.send(&init2)
            }
            (
                State::Joining | State::Ready,
                ToClient::ChatMessage {
                    kind,
                    sender,
                    message,
                    timestamp,
                },
            ) => {
                self.hud.hear(kind, &sender, &message, now);
                self.events.push_back(Event::Chat {
                    kind,
                    sender,
                    message,
                    timestamp,
                });
                Ok(())
            }
            (
                State::Joining | State::Ready,
                ToClient::MovePlayer {
                    position,
                    pitch,
                    yaw,
                },
            ) => {
                let position = V3f {
                    x: position.x / BS,
                    y: position.y / BS,
                    z: position.z / BS,
                };
                self.player.set_position(position);
                self.player.set_look(pitch, yaw);
                // tell the server where we are (and how far we want to see)
                self.position_changed();
                self.events.push_back(Event::Moved {
                    position,
                    pitch,
                    yaw,
                });
                Ok(())
            }
            (State::Joining | State::Ready, ToClient::EyeOffset { first, third, .. }) => {
                self.eye_offsets = [first, third].map(|offset| V3f {
                    x: offset.x / BS,
                    y: offset.y / BS,
                    z: offset.z / BS,
                });
                Ok(())
            }
            (State::Joining | State::Ready, ToClient::MovePlayerRel { delta }) => {
                self.player.add_position(V3f {
                    x: delta.x / BS,
                    y: delta.y / BS,
                    z: delta.z / BS,
                });
                self.position_changed();
                Ok(())
            }
            (State::Joining | State::Ready, ToClient::Hp { hp, damage_effect }) => {
                self.player.set_hp(hp);
                if hp == 0
                    && !matches!(&self.shown_form,
                        Some(ShownForm::Server { formname, .. }) if formname == DEATH_FORMNAME)
                {
                    self.shown_form = None;
                }
                self.events
                    .push_back(Event::HealthChanged { hp, damage_effect });
                Ok(())
            }
            (
                State::Joining | State::Ready,
                ToClient::Inventory {
                    data,
                    skip_wield_anim,
                },
            ) => {
                // a malformed inventory is an error in Luanti's client too
                self.inventory.update(&data)?;
                self.events
                    .push_back(Event::InventoryChanged { skip_wield_anim });
                Ok(())
            }
            (State::Joining | State::Ready, ToClient::DetachedInventory { name, data }) => {
                match data {
                    None => {
                        self.detached.remove(&name);
                    }
                    Some(data) => {
                        // apply to a copy, so that a bad update (a mod's, not
                        // the game's own) changes nothing and does not end the
                        // session; whether Luanti's client does the same on a
                        // bad one is not verified
                        let mut inventory = self.detached.get(&name).cloned().unwrap_or_default();
                        if inventory.update(&data).is_err() {
                            return Ok(());
                        }
                        self.detached.insert(name.clone(), inventory);
                    }
                }
                self.events
                    .push_back(Event::DetachedInventoryChanged { name });
                Ok(())
            }
            (
                State::Joining | State::Ready,
                message @ (ToClient::HudAdd { .. }
                | ToClient::HudRemove { .. }
                | ToClient::HudChange { .. }
                | ToClient::HudSetFlags { .. }),
            ) => {
                self.hud.handle(&message);
                Ok(())
            }
            (State::Joining | State::Ready, ToClient::HudSetParam { param, value }) => {
                self.hud.handle(&ToClient::HudSetParam {
                    param,
                    value: value.clone(),
                });
                // only the hotbar size is used: four bytes, a big-endian
                // number from 1 to 32 (`handleCommand_HudSetParam`)
                if param == ferris_luanti_proto::message::HUD_PARAM_HOTBAR_ITEMCOUNT
                    && let Ok(bytes) = <[u8; 4]>::try_from(value.as_slice())
                {
                    let count = i32::from_be_bytes(bytes);
                    if let Ok(count @ 1..=32) = u8::try_from(count) {
                        self.player.set_hotbar_itemcount(count);
                        self.events
                            .push_back(Event::HotbarSizeChanged { slots: count });
                    }
                }
                Ok(())
            }
            (State::Joining | State::Ready, ToClient::Breath(breath)) => {
                self.player.set_breath(breath);
                self.events.push_back(Event::BreathChanged { breath });
                Ok(())
            }
            (State::Joining | State::Ready, ToClient::Privileges(list)) => {
                self.player.set_privileges(list.into_iter().collect());
                self.events.push_back(Event::PrivilegesChanged);
                Ok(())
            }
            (State::Joining | State::Ready, ToClient::BlockData { pos, data }) => {
                // The server stops sending after about 50 unacknowledged
                // blocks, so acknowledge whether or not the map is kept.
                self.block_acks.push(pos);
                if self.config.track_map {
                    // a block Luanti cannot read is an error there too
                    let block = MapBlock::decode_network(&data)?;
                    // the server may report changes by sending the whole block
                    // again instead of one by one
                    let changes = self.world.replace_block(pos, block);
                    self.events.push_back(Event::BlockReceived { pos });
                    let nodes = changes.nodes.into_iter();
                    self.events
                        .extend(nodes.map(|(pos, node)| Event::NodeChanged { pos, node }));
                    let metadata = changes.metadata.into_iter();
                    self.events
                        .extend(metadata.map(|pos| Event::NodeMetadataChanged { pos }));
                }
                Ok(())
            }
            (
                State::Joining | State::Ready,
                ToClient::AddNode {
                    pos,
                    node,
                    keep_metadata,
                },
            ) => {
                let old = self.world.node(pos);
                if self.config.track_map && self.world.set_node(pos, node) {
                    self.relight(pos, old);
                    if !keep_metadata {
                        self.world.remove_metadata(pos);
                    }
                    self.events.push_back(Event::NodeChanged { pos, node });
                }
                Ok(())
            }
            (State::Joining | State::Ready, ToClient::ShowFormspec { formspec, formname }) => {
                let died = formname == DEATH_FORMNAME && !formspec.is_empty();
                if !formspec.is_empty() {
                    self.shown_form = Some(ShownForm::Server {
                        formname: formname.clone(),
                        formspec: formspec.clone(),
                    });
                } else if formname.is_empty()
                    || matches!(&self.shown_form,
                        Some(ShownForm::Server { formname: shown, .. }) if *shown == formname)
                {
                    self.shown_form = None;
                }
                self.events
                    .push_back(Event::ShowFormspec { formname, formspec });
                if died {
                    self.events.push_back(Event::Died);
                }
                Ok(())
            }
            (State::Joining | State::Ready, ToClient::InventoryFormspec(text)) => {
                self.inventory_formspec = Some(text);
                self.events.push_back(Event::InventoryFormspecChanged);
                Ok(())
            }
            (State::Joining | State::Ready, ToClient::FormspecPrepend(text)) => {
                self.formspec_prepend = text;
                Ok(())
            }
            (State::Joining | State::Ready, ToClient::NodeMetaChanged(entries)) => {
                if self.config.track_map {
                    for (pos, meta) in entries {
                        if self.world.set_metadata(pos, meta) {
                            self.events.push_back(Event::NodeMetadataChanged { pos });
                        }
                    }
                }
                Ok(())
            }
            (State::Joining | State::Ready, ToClient::RemoveNode { pos }) => {
                let old = self.world.node(pos);
                if self.config.track_map && self.world.remove_node(pos) {
                    self.relight(pos, old);
                    self.world.remove_metadata(pos);
                    let node = self.world.node(pos).unwrap_or_default();
                    self.events.push_back(Event::NodeChanged { pos, node });
                }
                Ok(())
            }
            (State::Joining | State::Ready, ToClient::ActiveObjectRemoveAdd { removed, added }) => {
                if self.config.track_map {
                    for id in removed {
                        self.playback.forget(id);
                        if self.world.remove_object(id) {
                            self.events.push_back(Event::ObjectRemoved { id });
                        }
                    }
                    for added in added {
                        // A bad init is logged and the object kept by
                        // Luanti's release client, so it is here too.
                        let (mut object, messages) = match ObjectInit::decode(&added.init) {
                            Ok(init) => (ActiveObject::from_init(added.id, &init), init.messages),
                            Err(_) => (ActiveObject::unknown(added.id), Vec::new()),
                        };
                        self.playback.forget(added.id);
                        // messages that come with the object may place it
                        for m in &messages {
                            match ObjectCommand::decode(m) {
                                Ok(ObjectCommand::UpdatePosition(update)) => {
                                    object.apply_position(&update)
                                }
                                Ok(command) => {
                                    self.playback.follow(added.id, &command, now);
                                    object.apply(command);
                                }
                                Err(_) => {}
                            }
                        }
                        if self.world.add_object(object) {
                            self.events.push_back(Event::ObjectAdded { id: added.id });
                        }
                    }
                }
                Ok(())
            }
            (State::Joining | State::Ready, ToClient::ActiveObjectMessages(messages)) => {
                if self.config.track_map {
                    for m in messages {
                        // an unknown object, or a message too short to read,
                        // is ignored (logged only, in Luanti)
                        if self.world.object(m.id).is_none() {
                            continue;
                        }
                        match ObjectCommand::decode(&m.data) {
                            Ok(ObjectCommand::UpdatePosition(update)) => {
                                if let Some(object) = self.world.object_mut(m.id) {
                                    object.apply_position(&update);
                                    self.events.push_back(Event::ObjectMoved { id: m.id });
                                }
                            }
                            Ok(command) => {
                                self.playback.follow(m.id, &command, now);
                                if self.world.apply_to_object(m.id, command) {
                                    self.events.push_back(Event::ObjectChanged { id: m.id });
                                }
                            }
                            Err(_) => {}
                        }
                    }
                }
                Ok(())
            }
            (State::Joining | State::Ready, ToClient::UpdatePlayerList { kind, names }) => {
                if self.config.track_map {
                    match kind {
                        // an init adds names like an add does; it does not clear
                        // the list first (`handleCommand_UpdatePlayerList`)
                        PlayerListKind::Init | PlayerListKind::Add => {
                            self.world.add_player_names(names)
                        }
                        PlayerListKind::Remove => self.world.remove_player_names(&names),
                    }
                    self.events.push_back(Event::PlayerListChanged);
                }
                Ok(())
            }
            (State::Joining, message) => self.on_joining(message),
            (State::Ready, other) => {
                self.events.push_back(Event::Message(other));
                Ok(())
            }
            // Duplicate hellos (from resent Inits), challenges out of turn,
            // and the like.
            _ => Ok(()),
        }
    }

    fn on_joining(&mut self, message: ToClient) -> Result<(), SessionError> {
        match message {
            ToClient::ItemDef { data } => {
                let protocol = self.server_protocol.unwrap_or(LATEST_PROTOCOL_VERSION);
                let defs = LazyItemDefinitions::index_for(data, protocol)?;
                if self.config.validate_definitions {
                    // what Luanti always does: a definition it rejects is an
                    // error, before anything is recorded
                    defs.parse_all()?;
                }
                self.events
                    .push_back(Event::ItemDefinitions { count: defs.len() });
                self.content.item_defs = Some(defs);
            }
            ToClient::NodeDef { data } => {
                let defs = LazyNodeDefinitions::index(data)?;
                if self.config.validate_definitions {
                    defs.parse_all()?;
                }
                self.events
                    .push_back(Event::NodeDefinitions { count: defs.len() });
                self.content.node_defs = Some(defs);
            }
            ToClient::AnnounceMedia {
                files,
                remote_servers,
            } => {
                // Luanti accepts one announcement only
                if self.content.media_pending.is_none() {
                    self.on_announce(files, remote_servers)?;
                }
            }
            ToClient::Media { files, .. } => {
                for file in files {
                    // a file that was not announced or wanted, or came twice, is
                    // ignored
                    let Some(expected) = self
                        .content
                        .media_pending
                        .as_mut()
                        .and_then(|pending| pending.remove(&file.name))
                    else {
                        continue;
                    };
                    if sha1_of(&file.data) == expected {
                        self.media_arrived(file.name, expected, file.data, MediaSource::Server);
                    } else {
                        self.events
                            .push_back(Event::MediaRejected { name: file.name });
                    }
                }
            }
            other => self.events.push_back(Event::Message(other)),
        }
        self.check_ready()
    }

    fn on_announce(
        &mut self,
        files: Vec<MediaAnnouncement>,
        remote_servers: String,
    ) -> Result<(), SessionError> {
        let announced = files.len();
        let mut pending: HashMap<String, [u8; 20]> = HashMap::new();
        // a repeated name is handled once
        let mut seen = HashSet::new();
        let mut names = Vec::new();
        let mut cached_events = Vec::new();
        let mut wanted = 0;
        for file in files {
            if !self.config.media.wants(&file.name) || !seen.insert(file.name.clone()) {
                continue;
            }
            wanted += 1;
            // Take what the cache already has. Contents are read, and
            // checked against the announced hash, only if they are going to
            // be delivered; otherwise the cache's size is enough and the
            // file is not touched.
            let hit = self.config.media_cache.as_ref().and_then(|cache| {
                if self.config.deliver_media {
                    let data = cache.get(&file.sha1).filter(|d| sha1_of(d) == file.sha1)?;
                    Some((data.len(), Some(data)))
                } else {
                    Some((usize::try_from(cache.size(&file.sha1)?).ok()?, None))
                }
            });
            match hit {
                Some((size, data)) => {
                    self.content
                        .media_files
                        .insert(file.name.clone(), file.sha1);
                    cached_events.push(Event::MediaReceived {
                        name: file.name,
                        sha1: file.sha1,
                        size,
                        data,
                        source: MediaSource::Cache,
                    });
                }
                None => {
                    names.push(file.name.clone());
                    pending.insert(file.name, file.sha1);
                }
            }
        }
        self.events.push_back(Event::MediaAnnounced {
            count: announced,
            wanted,
            remote_servers: remote_servers.clone(),
        });
        self.events.extend(cached_events);
        // Remote servers: a comma separated list of base URLs, trimmed, with
        // empty entries dropped (`handleCommand_AnnounceMedia`).
        let servers: Vec<String> = remote_servers
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if self.config.remote_media && !servers.is_empty() && !pending.is_empty() {
            // Luanti tries the remote servers first and asks the game server
            // only for what they could not provide.
            let files = names
                .iter()
                .map(|n| MediaAnnouncement {
                    name: n.clone(),
                    sha1: pending[n],
                })
                .collect();
            self.content.remote_job = Some(RemoteMediaJob { servers, files });
            self.content.awaiting_remote = true;
            self.content.media_pending = Some(pending);
            return Ok(());
        }
        self.content.media_pending = Some(pending);
        self.request_media(&names)
    }

    /// Records a media file that arrived with the right contents: stores it
    /// in the cache (unless it came from there) and reports it.
    fn media_arrived(&mut self, name: String, sha1: [u8; 20], data: Vec<u8>, source: MediaSource) {
        if source != MediaSource::Cache
            && let Some(cache) = &self.config.media_cache
        {
            cache.put(&sha1, &data);
        }
        let size = data.len();
        self.content.media_files.insert(name.clone(), sha1);
        self.events.push_back(Event::MediaReceived {
            name,
            sha1,
            size,
            data: self.config.deliver_media.then_some(data),
            source,
        });
    }

    fn request_media(&mut self, names: &[String]) -> Result<(), SessionError> {
        for chunk in names.chunks(MAX_MEDIA_REQUEST) {
            self.send(&ToServer::RequestMedia {
                names: chunk.to_vec(),
            })?;
        }
        Ok(())
    }

    /// Takes the pending remote media download, once. It is `Some` right after
    /// the announcement when [`Config::remote_media`] is on, the server named
    /// remote servers, and some files were not in the cache.
    ///
    /// The caller downloads what it can, reports each file with
    /// [`remote_media_fetched`](Self::remote_media_fetched), and finally calls
    /// [`remote_media_finished`](Self::remote_media_finished), which requests
    /// whatever is left from the game server.
    pub fn take_remote_media_job(&mut self) -> Option<RemoteMediaJob> {
        self.content.remote_job.take()
    }

    /// Reports a file downloaded from a remote server. It is accepted only if
    /// it was announced, is still needed, and matches its announced SHA-1;
    /// otherwise it is ignored and the file stays needed. Returns whether it
    /// was accepted.
    pub fn remote_media_fetched(
        &mut self,
        name: &str,
        data: Vec<u8>,
    ) -> Result<bool, SessionError> {
        let Some(pending) = self.content.media_pending.as_mut() else {
            return Ok(false);
        };
        let Some(&expected) = pending.get(name) else {
            return Ok(false);
        };
        if sha1_of(&data) != expected {
            return Ok(false);
        }
        pending.remove(name);
        self.media_arrived(name.to_string(), expected, data, MediaSource::Http);
        self.check_ready()?;
        Ok(true)
    }

    /// Reports that the remote download has ended. Requests every file still
    /// missing from the game server, the way Luanti falls back
    /// (`ClientMediaDownloader::step`).
    pub fn remote_media_finished(&mut self) -> Result<(), SessionError> {
        if !self.content.awaiting_remote {
            return Ok(());
        }
        self.content.awaiting_remote = false;
        let mut names: Vec<String> = self
            .content
            .media_pending
            .as_ref()
            .map(|p| p.keys().cloned().collect())
            .unwrap_or_default();
        names.sort();
        self.request_media(&names)
    }

    /// Sends `CLIENT_READY` once everything has arrived, and no sooner than
    /// the server can take it (see `REJOIN_PAUSE`).
    fn check_ready(&mut self) -> Result<(), SessionError> {
        if self.state != State::Joining
            || !self.content.complete()
            || self.ready_not_before.is_some()
        {
            return Ok(());
        }
        let part = |v: &str| v.parse::<u8>().unwrap_or(0);
        let ready = ToServer::ClientReady {
            major: part(env!("CARGO_PKG_VERSION_MAJOR")),
            minor: part(env!("CARGO_PKG_VERSION_MINOR")),
            patch: part(env!("CARGO_PKG_VERSION_PATCH")),
            version: format!("ferris-luanti {}", env!("CARGO_PKG_VERSION")),
            formspec_api: self.config.formspec_version,
        };
        self.send(&ready)?;
        self.state = State::Ready;
        self.events.push_back(Event::Ready);
        Ok(())
    }

    fn on_hello(
        &mut self,
        serialization_version: u8,
        protocol_version: u16,
        methods: AuthMethods,
    ) -> Result<(), SessionError> {
        // `ser_ver_supported_read`: Luanti reads versions 0 through its
        // highest (verified, `serialization.h`).
        // Only version 29 is handled: the map block format changed at 29, and
        // Ferris Luanti asks for 29, so a server that offers less is too old.
        if serialization_version != SERIALIZATION_VERSION {
            return self.fail(SessionError::UnsupportedSerialization(
                serialization_version,
            ));
        }
        // `Init` asks for no less, so a server that goes on with less is wrong
        if protocol_version < PROTOCOL_VERSION_MIN {
            return self.fail(SessionError::UnsupportedProtocol(protocol_version));
        }
        self.server_protocol = Some(protocol_version);
        self.next_init = None;

        // Same preference order as `Client::choseAuthMech` (verified).
        let mechanism = if methods.contains(AuthMethods::SRP) {
            Mechanism::Srp
        } else if methods.contains(AuthMethods::FIRST_SRP) {
            Mechanism::FirstSrp
        } else if methods.contains(AuthMethods::LEGACY_PASSWORD) {
            Mechanism::LegacyPassword
        } else {
            return self.fail(SessionError::NoAuthMechanism);
        };

        let registering = mechanism == Mechanism::FirstSrp;
        match self.config.intent {
            AuthIntent::LoginOnly if registering => {
                return self.fail(SessionError::NotRegistered);
            }
            AuthIntent::RegisterOnly if !registering => {
                return self.fail(SessionError::NameTaken);
            }
            _ => {}
        }

        match self.auth.start(mechanism, &self.config.player_name) {
            Ok(first) => {
                self.state = State::Authenticating(mechanism);
                self.send(&first)
            }
            Err(e) => self.fail(e.into()),
        }
    }
}

/// What walking needs to know about one kind of node: its collision boxes
/// (for those that do not depend on the neighbors) and its medium.
#[derive(Debug)]
struct CachedNode {
    boxes: Vec<ferris_luanti_proto::content::Aabb>,
    medium: Option<physics::Medium>,
    /// The node's boxes depend on its neighbors, so `boxes` is not used.
    needs_neighbors: bool,
}

/// The loaded map as [`physics`] sees it.
struct MapSolids<'a> {
    world: &'a World,
    /// Blocks to go by where none is loaded.
    remembered: Option<&'a HashMap<V3s16, MapBlock>>,
    defs: Option<&'a ferris_luanti_proto::content::LazyNodeDefinitions>,
    cache: &'a mut HashMap<(u16, u8), CachedNode>,
    objects: Vec<ferris_luanti_proto::content::Aabb>,
}

impl MapSolids<'_> {
    /// The node at `pos`, from the loaded map or else from memory.
    fn map_node(&self, pos: V3s16) -> Option<ferris_luanti_proto::map::Node> {
        self.world.node(pos).or_else(|| {
            let block = self.remembered?.get(&block_pos_of(pos))?;
            let within = |v: i16| v.rem_euclid(16);
            Some(block.node(V3s16 {
                x: within(pos.x),
                y: within(pos.y),
                z: within(pos.z),
            }))
        })
    }

    fn features(&self, content: u16) -> Option<ferris_luanti_proto::content::ContentFeatures> {
        self.defs?.get(content).ok().flatten()
    }

    /// The entry for a node, made on first use.
    fn entry(&mut self, node: ferris_luanti_proto::map::Node) -> &CachedNode {
        let defs = self.defs;
        self.cache
            .entry((node.content, node.param2))
            .or_insert_with(
                || match defs.and_then(|d| d.get(node.content).ok().flatten()) {
                    Some(f) => CachedNode {
                        boxes: physics::collision_boxes(&f, node, 0),
                        medium: Some(physics::Medium::of(&f)),
                        needs_neighbors: physics::needs_neighbors(&f),
                    },
                    // no definitions at all: everything but air is solid
                    None if defs.is_none()
                        && node.content != ferris_luanti_proto::content::CONTENT_AIR =>
                    {
                        CachedNode {
                            boxes: vec![physics::FULL_NODE],
                            medium: Some(physics::Medium::default()),
                            needs_neighbors: false,
                        }
                    }
                    None => CachedNode {
                        boxes: Vec::new(),
                        medium: Some(physics::Medium::default()),
                        needs_neighbors: false,
                    },
                },
            )
    }
}

impl physics::Solids for MapSolids<'_> {
    fn boxes(&mut self, pos: V3s16, out: &mut Vec<ferris_luanti_proto::content::Aabb>) {
        let Some(node) = self.map_node(pos) else {
            // an unloaded block: a wall
            out.push(physics::FULL_NODE);
            return;
        };
        let entry = self.entry(node);
        if !entry.needs_neighbors {
            out.extend_from_slice(&entry.boxes);
            return;
        }
        // boxes that follow the neighbors are made each time
        let Some(features) = self.features(node.content) else {
            return;
        };
        let neighbors = physics::connected_neighbors(&features, node, |d| {
            let at = V3s16 {
                x: pos.x.checked_add(d.x)?,
                y: pos.y.checked_add(d.y)?,
                z: pos.z.checked_add(d.z)?,
            };
            let n = self.map_node(at)?;
            Some((n, self.features(n.content)?))
        });
        out.extend(physics::collision_boxes(&features, node, neighbors));
    }

    fn medium(&mut self, pos: V3s16) -> Option<physics::Medium> {
        let node = self.map_node(pos)?;
        self.entry(node).medium
    }

    fn objects(&self) -> &[ferris_luanti_proto::content::Aabb] {
        &self.objects
    }
}

mod mirror;
pub use mirror::{Mirror, NoLogin};

#[cfg(test)]
mod tests {
    use super::*;
    use ferris_luanti_proto::message::LoginBase;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Records calls and returns canned messages.
    #[derive(Default, Debug)]
    struct FakeAuth {
        started: Vec<(Mechanism, String)>,
        challenged: Vec<(Vec<u8>, Vec<u8>)>,
        fail: bool,
    }

    impl AuthProvider for FakeAuth {
        fn start(&mut self, m: Mechanism, name: &str) -> Result<ToServer, AuthError> {
            self.started.push((m, name.to_string()));
            if self.fail {
                return Err(AuthError("boom".into()));
            }
            Ok(match m {
                Mechanism::FirstSrp => ToServer::FirstSrp {
                    salt: vec![1],
                    verifier: vec![2],
                    is_empty: false,
                },
                Mechanism::Srp => ToServer::SrpBytesA {
                    bytes_a: vec![0xa],
                    based_on: LoginBase::Password,
                },
                Mechanism::LegacyPassword => ToServer::SrpBytesA {
                    bytes_a: vec![0xa],
                    based_on: LoginBase::LegacyHash,
                },
            })
        }

        fn challenge(&mut self, salt: &[u8], b: &[u8]) -> Result<ToServer, AuthError> {
            self.challenged.push((salt.to_vec(), b.to_vec()));
            if self.fail {
                return Err(AuthError("boom".into()));
            }
            Ok(ToServer::SrpBytesM { bytes_m: vec![0xc] })
        }
    }

    fn session_with(config: Config) -> Session<FakeAuth> {
        Session::new(config, FakeAuth::default(), ms(0)).unwrap()
    }

    fn session() -> Session<FakeAuth> {
        session_with(Config::new("alice"))
    }

    fn drain(s: &mut Session<FakeAuth>) -> Vec<Outgoing> {
        std::iter::from_fn(|| s.poll_send()).collect()
    }

    fn events(s: &mut Session<FakeAuth>) -> Vec<Event> {
        std::iter::from_fn(|| s.poll_event()).collect()
    }

    // Server payloads, hand-written from the layouts in PROTOCOL.md.
    fn hello(methods: u32) -> Vec<u8> {
        let mut v = vec![0x00, 0x02, 29, 0, 0, 0, 54];
        v.extend_from_slice(&methods.to_be_bytes());
        v.extend_from_slice(&[0, 0]);
        v
    }

    fn srp_s_b() -> Vec<u8> {
        vec![0x00, 0x60, 0, 2, 0xaa, 0xbb, 0, 1, 0xcc]
    }

    fn auth_accept() -> Vec<u8> {
        let mut v = vec![0x00, 0x03];
        v.extend_from_slice(&[0; 12]);
        v.extend_from_slice(&7u64.to_be_bytes());
        v.extend_from_slice(&0.09f32.to_be_bytes());
        v.extend_from_slice(&2u32.to_be_bytes());
        v
    }

    fn denied() -> Vec<u8> {
        vec![0x00, 0x0a, 0, 0, 0, 0]
    }

    const SRP: u32 = 2;
    const FIRST_SRP: u32 = 4;
    const LEGACY: u32 = 1;

    #[test]
    fn starts_by_sending_an_unreliable_init_on_channel_1() {
        let mut s = session();
        assert_eq!(s.state(), State::AwaitingHello);
        assert_eq!(
            drain(&mut s),
            vec![Outgoing {
                channel: 1,
                reliable: false,
                payload: vec![
                    0x00, 0x02, 29, 0, 0, 0, 46, 0, 54, 0, 5, b'a', b'l', b'i', b'c', b'e'
                ],
            }]
        );
    }

    #[test]
    fn init_is_resent_until_hello_arrives() {
        let mut s = session();
        drain(&mut s);
        assert_eq!(s.next_timeout(), Some(INIT_RESEND_INTERVAL));

        s.handle_timeout(ms(1499));
        assert!(drain(&mut s).is_empty());
        s.handle_timeout(ms(1500));
        assert_eq!(drain(&mut s).len(), 1);
        assert_eq!(s.next_timeout(), Some(ms(3000)));

        s.handle_payload(&hello(SRP), ms(3100)).unwrap();
        // no more Init resends; only the join deadline is left
        assert_eq!(s.next_timeout(), Some(ms(3100) + DEFAULT_JOIN_TIMEOUT));
        s.handle_timeout(ms(10_000));
        // only the auth message from the hello, no more Inits
        assert_eq!(drain(&mut s).len(), 1);
    }

    #[test]
    fn full_srp_login_flow() {
        let mut s = session();
        drain(&mut s);

        s.handle_payload(&hello(SRP), ms(10)).unwrap();
        assert_eq!(s.state(), State::Authenticating(Mechanism::Srp));
        assert_eq!(s.server_protocol(), Some(54));
        let out = drain(&mut s);
        assert_eq!(
            out,
            vec![Outgoing {
                channel: 1,
                reliable: true,
                payload: vec![0x00, 0x51, 0, 1, 0xa, 1],
            }]
        );

        s.handle_payload(&srp_s_b(), ms(20)).unwrap();
        assert_eq!(s.auth.challenged, vec![(vec![0xaa, 0xbb], vec![0xcc])]);
        assert_eq!(
            drain(&mut s),
            vec![Outgoing {
                channel: 1,
                reliable: true,
                payload: vec![0x00, 0x52, 0, 1, 0xc],
            }]
        );

        let mut cfg = Config::new("alice");
        cfg.language = "en".into();
        let mut s2 = session_with(cfg);
        s2.handle_payload(&hello(SRP), ms(10)).unwrap();
        s2.handle_payload(&srp_s_b(), ms(20)).unwrap();
        drain(&mut s2);
        s2.handle_payload(&auth_accept(), ms(30)).unwrap();
        assert_eq!(s2.state(), State::Joining);
        assert_eq!(
            events(&mut s2),
            vec![Event::Authenticated {
                map_seed: 7,
                send_interval: 0.09,
                sudo_auth_methods: AuthMethods::SRP
            }]
        );
        assert_eq!(
            drain(&mut s2),
            vec![Outgoing {
                channel: 1,
                reliable: true,
                payload: vec![0x00, 0x11, 0, 2, b'e', b'n'],
            }]
        );
    }

    #[test]
    fn first_login_registers_and_is_accepted_without_a_challenge() {
        let mut s = session();
        drain(&mut s);
        s.handle_payload(&hello(FIRST_SRP), ms(10)).unwrap();
        assert_eq!(s.state(), State::Authenticating(Mechanism::FirstSrp));
        assert_eq!(
            drain(&mut s)[0].payload,
            vec![0x00, 0x50, 0, 1, 1, 0, 1, 2, 0]
        );
        // a challenge makes no sense for first-SRP and is ignored
        s.handle_payload(&srp_s_b(), ms(20)).unwrap();
        assert!(s.auth.challenged.is_empty());
        s.handle_payload(&auth_accept(), ms(30)).unwrap();
        assert_eq!(s.state(), State::Joining);
    }

    #[test]
    fn mechanism_preference_is_srp_then_first_srp_then_legacy() {
        for (methods, expected) in [
            (SRP | FIRST_SRP | LEGACY, Mechanism::Srp),
            (FIRST_SRP | LEGACY, Mechanism::FirstSrp),
            (LEGACY, Mechanism::LegacyPassword),
        ] {
            let mut s = session();
            s.handle_payload(&hello(methods), ms(1)).unwrap();
            assert_eq!(s.auth.started, vec![(expected, "alice".to_string())]);
        }
    }

    #[test]
    fn legacy_challenge_is_answered_too() {
        let mut s = session();
        s.handle_payload(&hello(LEGACY), ms(1)).unwrap();
        s.handle_payload(&srp_s_b(), ms(2)).unwrap();
        assert_eq!(s.auth.challenged.len(), 1);
    }

    #[test]
    fn no_supported_mechanism_fails() {
        let mut s = session();
        assert_eq!(
            s.handle_payload(&hello(0), ms(1)),
            Err(SessionError::NoAuthMechanism)
        );
        assert_eq!(s.state(), State::Failed);
        assert_eq!(s.error(), Some(&SessionError::NoAuthMechanism));
        assert_eq!(s.next_timeout(), None);
        assert!(s.auth.started.is_empty());
    }

    #[test]
    fn intent_gates_login_and_registration() {
        let mut cfg = Config::new("alice");
        cfg.intent = AuthIntent::LoginOnly;
        let mut s = session_with(cfg);
        assert_eq!(
            s.handle_payload(&hello(FIRST_SRP), ms(1)),
            Err(SessionError::NotRegistered)
        );
        assert!(s.auth.started.is_empty());

        let mut cfg = Config::new("alice");
        cfg.intent = AuthIntent::RegisterOnly;
        let mut s = session_with(cfg);
        assert_eq!(
            s.handle_payload(&hello(SRP), ms(1)),
            Err(SessionError::NameTaken)
        );

        // and the matching intents proceed
        let mut cfg = Config::new("alice");
        cfg.intent = AuthIntent::RegisterOnly;
        let mut s = session_with(cfg);
        s.handle_payload(&hello(FIRST_SRP), ms(1)).unwrap();
        let mut cfg = Config::new("alice");
        cfg.intent = AuthIntent::LoginOnly;
        let mut s = session_with(cfg);
        s.handle_payload(&hello(SRP), ms(1)).unwrap();
    }

    #[test]
    fn newer_serialization_version_is_rejected() {
        let mut s = session();
        let mut h = hello(SRP);
        h[2] = 30;
        assert_eq!(
            s.handle_payload(&h, ms(1)),
            Err(SessionError::UnsupportedSerialization(30))
        );
        assert_eq!(s.state(), State::Failed);
        // older ones are refused too: see `an_older_serialization_version_is_refused`
    }

    /// A hello from a server speaking `protocol`.
    fn hello_from(protocol: u16) -> Vec<u8> {
        let mut h = hello(SRP);
        h[5..7].copy_from_slice(&protocol.to_be_bytes());
        h
    }

    #[test]
    fn servers_older_than_5_10_are_refused() {
        // announced in the first message, so that such a server says no itself
        let mut s = session();
        let init = drain(&mut s).remove(0).payload;
        assert_eq!(&init[5..9], &[0, 46, 0, 54]);
        // and not believed if it goes on anyway
        assert_eq!(
            s.handle_payload(&hello_from(45), ms(1)),
            Err(SessionError::UnsupportedProtocol(45))
        );
        assert_eq!(s.state(), State::Failed);
        let mut s = session();
        s.handle_payload(&hello_from(46), ms(1)).unwrap();
        assert_eq!(s.server_protocol(), Some(46));
    }

    /// Everything a server of that protocol sends for an empty join.
    fn empty_content(protocol: u16) -> Vec<Vec<u8>> {
        use ferris_luanti_proto::compress::zlib_compress;
        if protocol >= 48 {
            return vec![
                defs(0x3d, &EMPTY_ITEMS),
                defs(0x3a, &EMPTY_NODES),
                announce(&[], ""),
            ];
        }
        let mut payloads: Vec<Vec<u8>> = [(0x3d, &EMPTY_ITEMS[..]), (0x3a, &EMPTY_NODES[..])]
            .into_iter()
            .map(|(command, body)| {
                let mut payload = vec![0x00, command];
                payload.extend(long(&zlib_compress(body)));
                payload
            })
            .collect();
        // the older media list: no files, no remote server
        payloads.push(vec![0x00, 0x3c, 0, 0, 0, 0]);
        payloads
    }

    #[test]
    fn servers_before_5_18_are_given_time_before_the_client_says_it_is_ready() {
        // logged in at 100 ms, with all content at `arrives`
        let join = |protocol, arrives: u64| {
            let mut s = session();
            s.handle_payload(&hello_from(protocol), ms(1)).unwrap();
            s.handle_payload(&srp_s_b(), ms(2)).unwrap();
            drain(&mut s);
            s.handle_payload(&auth_accept(), ms(100)).unwrap();
            // the world is asked for at once
            assert!(drain(&mut s).iter().any(|o| command_of(o) == 0x11));
            for payload in empty_content(protocol) {
                s.handle_payload(&payload, ms(arrives)).unwrap();
            }
            s
        };
        let said = |s: &mut Session<FakeAuth>| drain(s).iter().any(|o| command_of(o) == 0x43);

        // these crash, or lose track of the player, on a quick rejoin
        for protocol in [46, 47, 53] {
            let mut s = join(protocol, 200);
            assert!(!said(&mut s), "{protocol}");
            assert_eq!(s.state(), State::Joining);
            assert_eq!(s.next_timeout(), Some(ms(1600)));
            s.handle_timeout(ms(1599));
            assert!(!said(&mut s));
            s.handle_timeout(ms(1600));
            assert!(said(&mut s));
            assert_eq!(s.state(), State::Ready);
            assert!(events(&mut s).contains(&Event::Ready));
            s.handle_timeout(ms(5000));
            assert!(!said(&mut s), "said once only");
        }

        // a join that has taken that long anyway does not wait
        let mut s = join(53, 100);
        s.handle_timeout(ms(1600));
        assert!(said(&mut s));
        let mut s = session();
        s.handle_payload(&hello_from(47), ms(1)).unwrap();
        s.handle_payload(&srp_s_b(), ms(2)).unwrap();
        s.handle_payload(&auth_accept(), ms(100)).unwrap();
        s.handle_timeout(ms(1700));
        drain(&mut s);
        for payload in empty_content(47) {
            s.handle_payload(&payload, ms(9000)).unwrap();
        }
        assert!(said(&mut s));

        // nothing is said for a session that ended while waiting
        let mut s = join(46, 200);
        s.handle_payload(&denied(), ms(300)).unwrap();
        s.handle_timeout(ms(1600));
        assert!(!said(&mut s));

        // 5.18.0 refuses a quick rejoin cleanly, so there is no wait
        let mut s = join(54, 200);
        assert!(said(&mut s));
    }

    #[test]
    fn an_older_servers_payloads_are_read_as_it_writes_them() {
        use ferris_luanti_proto::compress::zlib_compress;
        let mut s = session();
        s.handle_payload(&hello_from(47), ms(1)).unwrap();
        s.handle_payload(&srp_s_b(), ms(2)).unwrap();
        s.handle_payload(&auth_accept(), ms(3)).unwrap();
        events(&mut s);
        for (command, body) in [(0x3d, &EMPTY_ITEMS[..]), (0x3a, &EMPTY_NODES[..])] {
            let mut payload = vec![0x00, command];
            payload.extend(long(&zlib_compress(body)));
            feed(&mut s, &payload);
        }
        // an empty media list of the older kind: no files, no remote server
        feed(&mut s, &[0x00, 0x3c, 0, 0, 0, 0]);
        s.handle_timeout(ms(5000));
        assert_eq!(s.state(), State::Ready);
        events(&mut s);
        // and a bare inventory
        let mut inventory = vec![0x00, 0x27];
        inventory
            .extend_from_slice(b"List main 1\nWidth 0\nEmpty\nEndInventoryList\nEndInventory\n");
        feed(&mut s, &inventory);
        assert_eq!(s.inventory().list("main").unwrap().items.len(), 1);
    }

    #[test]
    fn access_denied_ends_the_session_from_any_state() {
        let mut s = session();
        drain(&mut s);
        s.handle_payload(&denied(), ms(1)).unwrap();
        assert_eq!(s.state(), State::Denied);
        assert_eq!(
            events(&mut s),
            vec![Event::Denied {
                reason: DenyReason::WrongPassword,
                custom_reason: String::new(),
                reconnect: false
            }]
        );
        assert_eq!(s.next_timeout(), None);
        // later payloads are ignored
        s.handle_payload(&hello(SRP), ms(2)).unwrap();
        assert!(s.auth.started.is_empty());

        // also during authentication
        let mut s = session();
        s.handle_payload(&hello(SRP), ms(1)).unwrap();
        s.handle_payload(&denied(), ms(2)).unwrap();
        assert_eq!(s.state(), State::Denied);
    }

    #[test]
    fn out_of_turn_messages_are_ignored() {
        let mut s = session();
        drain(&mut s);
        // before hello
        s.handle_payload(&srp_s_b(), ms(1)).unwrap();
        s.handle_payload(&auth_accept(), ms(2)).unwrap();
        s.handle_payload(&[0x00, 0x3f, 1], ms(3)).unwrap();
        assert_eq!(s.state(), State::AwaitingHello);
        assert!(s.auth.challenged.is_empty());
        assert!(drain(&mut s).is_empty());
        assert!(events(&mut s).is_empty());

        // a duplicate hello (answer to a resent Init) does not restart auth
        s.handle_payload(&hello(SRP), ms(4)).unwrap();
        drain(&mut s);
        s.handle_payload(&hello(SRP), ms(5)).unwrap();
        assert_eq!(s.auth.started.len(), 1);
        assert!(drain(&mut s).is_empty());
    }

    #[test]
    fn auth_provider_errors_fail_the_session() {
        let mut s = session();
        s.auth.fail = true;
        assert_eq!(
            s.handle_payload(&hello(SRP), ms(1)),
            Err(SessionError::Auth(AuthError("boom".into())))
        );
        assert_eq!(s.state(), State::Failed);

        let mut s = session();
        s.handle_payload(&hello(SRP), ms(1)).unwrap();
        s.auth.fail = true;
        assert!(s.handle_payload(&srp_s_b(), ms(2)).is_err());
        assert_eq!(s.state(), State::Failed);
    }

    #[test]
    fn malformed_payloads_return_errors_without_changing_state() {
        let mut s = session();
        assert_eq!(
            s.handle_payload(&[0x00], ms(1)),
            Err(SessionError::Wire(WireError::Truncated))
        );
        assert_eq!(
            s.handle_payload(&[0x00, 0x02, 29], ms(1)),
            Err(SessionError::Wire(WireError::Truncated))
        );
        assert_eq!(s.state(), State::AwaitingHello);
        assert_eq!(s.error(), None);
        // the session still works afterward
        s.handle_payload(&hello(SRP), ms(2)).unwrap();
        assert_eq!(s.state(), State::Authenticating(Mechanism::Srp));
    }

    #[test]
    fn content_after_acceptance_is_passed_through() {
        let mut s = session();
        s.handle_payload(&hello(SRP), ms(1)).unwrap();
        s.handle_payload(&srp_s_b(), ms(2)).unwrap();
        s.handle_payload(&auth_accept(), ms(3)).unwrap();
        events(&mut s);
        s.handle_payload(&[0x00, 0x3f, 9, 9], ms(4)).unwrap();
        s.handle_payload(&[0x00, 0x04], ms(5)).unwrap();
        assert_eq!(
            events(&mut s),
            vec![
                Event::Message(ToClient::Other {
                    command: 0x3f,
                    data: vec![9, 9]
                }),
                Event::Message(ToClient::AcceptSudoMode),
            ]
        );
    }

    #[test]
    fn overlong_player_name_is_rejected_up_front() {
        let cfg = Config::new("a".repeat(0x10000));
        assert!(matches!(
            Session::new(cfg, FakeAuth::default(), ms(0)),
            Err(SessionError::Wire(WireError::StringTooLong))
        ));
    }

    #[test]
    fn arbitrary_payloads_never_panic() {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..3000 {
            let mut s = session();
            for _ in 0..6 {
                let len = (next() % 30) as usize;
                let mut bytes: Vec<u8> = (0..len).map(|_| next() as u8).collect();
                if bytes.len() >= 2 {
                    bytes[0] = 0;
                    bytes[1] = [0x02, 0x03, 0x04, 0x0a, 0x60, 0x3a, 0x38, 0x3c, 0x3d]
                        [(next() % 9) as usize];
                }
                let _ = s.handle_payload(&bytes, ms(1));
                drain(&mut s);
                events(&mut s);
            }
        }
    }

    // ---- joining: definitions and media ------------------------------------

    use ferris_luanti_proto::compress::zstd_compress;

    fn long(bytes: &[u8]) -> Vec<u8> {
        let mut v = (bytes.len() as u32).to_be_bytes().to_vec();
        v.extend_from_slice(bytes);
        v
    }

    /// An item manager with no items, and a node manager with no nodes.
    const EMPTY_ITEMS: [u8; 5] = [0, 0, 0, 0, 0];
    const EMPTY_NODES: [u8; 7] = [1, 0, 0, 0, 0, 0, 0];

    fn defs(cmd: u8, body: &[u8]) -> Vec<u8> {
        let mut v = vec![0x00, cmd];
        v.extend(long(&zstd_compress(body)));
        v
    }

    fn announce(files: &[(&str, &[u8])], remote: &str) -> Vec<u8> {
        let mut table = (files.len() as u32).to_be_bytes().to_vec();
        for (n, _) in files {
            table.extend_from_slice(&(n.len() as u16).to_be_bytes());
        }
        for (n, _) in files {
            table.extend_from_slice(n.as_bytes());
        }
        let mut v = vec![0x00, 0x3c];
        v.extend(long(&zstd_compress(&table)));
        for (_, data) in files {
            v.extend_from_slice(&sha1_of(data));
        }
        v.extend_from_slice(&(remote.len() as u16).to_be_bytes());
        v.extend_from_slice(remote.as_bytes());
        v
    }

    fn media(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut v = vec![0x00, 0x38, 0, 1, 0, 0];
        v.extend_from_slice(&(files.len() as u32).to_be_bytes());
        for (n, data) in files {
            v.extend_from_slice(&(n.len() as u16).to_be_bytes());
            v.extend_from_slice(n.as_bytes());
            v.extend(long(&zstd_compress(data)));
        }
        v
    }

    /// The event for a media file that arrived intact, with contents.
    fn received(name: &str, data: &[u8], source: MediaSource) -> Event {
        Event::MediaReceived {
            name: name.into(),
            sha1: sha1_of(data),
            size: data.len(),
            data: Some(data.to_vec()),
            source,
        }
    }

    /// A session that has just sent `Init2`.
    fn joining() -> Session<FakeAuth> {
        // these tests cover the Luanti protocol path; the HTTP path has its own
        let mut config = Config::new("alice");
        config.remote_media = false;
        config.deliver_media = true;
        let mut s = session_with(config);
        s.handle_payload(&hello(SRP), ms(1)).unwrap();
        s.handle_payload(&srp_s_b(), ms(2)).unwrap();
        s.handle_payload(&auth_accept(), ms(3)).unwrap();
        drain(&mut s);
        events(&mut s);
        assert_eq!(s.state(), State::Joining);
        s
    }

    fn feed(s: &mut Session<FakeAuth>, payload: &[u8]) {
        s.handle_payload(payload, ms(10)).unwrap();
    }

    fn command_of(o: &Outgoing) -> u16 {
        u16::from_be_bytes([o.payload[0], o.payload[1]])
    }

    #[test]
    fn the_time_of_day_runs_on_at_the_servers_speed() {
        let mut s = ready();
        assert_eq!(s.time_of_day(ms(10)), None);
        // nothing known yet: daylight, as Luanti's client starts out
        assert_eq!(s.day_night_ratio(ms(10)), 1000);

        // 72 game seconds a second is 20 of the day's 24000 steps a second
        let message = ToClient::TimeOfDay {
            time: 23_900,
            speed: 72.0,
        };
        feed(&mut s, &message.encode().unwrap());
        assert_eq!(s.time_of_day(ms(10)), Some(23_900));
        assert_eq!(s.time_of_day(ms(2_010)), Some(23_940));
        assert_eq!(s.time_of_day(ms(10_010)), Some(100));
    }

    #[test]
    fn sunlight_follows_the_time_of_day_until_the_server_overrides_it() {
        let mut s = ready();
        for (time, ratio) in [(0, 175), (5_250, 425), (12_000, 1000), (19_000, 300)] {
            let message = ToClient::TimeOfDay { time, speed: 0.0 };
            feed(&mut s, &message.encode().unwrap());
            assert_eq!(s.day_night_ratio(ms(60_000)), ratio, "at {time}");
        }

        let half = ToClient::DayNightOverride {
            enabled: true,
            ratio: 0x8000,
        };
        feed(&mut s, &half.encode().unwrap());
        assert_eq!(s.day_night_ratio(ms(60_000)), 500);

        let off = ToClient::DayNightOverride {
            enabled: false,
            ratio: 0,
        };
        feed(&mut s, &off.encode().unwrap());
        assert_eq!(s.day_night_ratio(ms(60_000)), 300);
    }

    #[test]
    fn the_lighting_the_server_sets_is_kept_and_passed_on() {
        let mut s = ready();
        assert_eq!(*s.lighting(), Lighting::default());
        while s.poll_event().is_some() {}

        let lighting = Lighting {
            ambient_occlusion_gamma: 2.5,
            ..Lighting::default()
        };
        feed(&mut s, &ToClient::Lighting(lighting).encode().unwrap());
        assert_eq!(*s.lighting(), lighting);
        assert_eq!(
            s.poll_event(),
            Some(Event::Message(ToClient::Lighting(lighting)))
        );
    }

    #[test]
    fn full_join_sequence_ends_with_client_ready() {
        let mut s = joining();
        let png: &[u8] = b"\x89PNG data";
        let ogg: &[u8] = b"OggS data";

        feed(&mut s, &defs(0x3d, &EMPTY_ITEMS));
        feed(&mut s, &defs(0x3a, &EMPTY_NODES));
        assert_eq!(s.state(), State::Joining);
        assert!(
            drain(&mut s).is_empty(),
            "no request before the announcement"
        );

        feed(
            &mut s,
            &announce(&[("a.png", png), ("b.ogg", ogg)], "http://media/"),
        );
        let sent = drain(&mut s);
        assert_eq!(sent.len(), 1);
        assert_eq!(command_of(&sent[0]), 0x40);
        assert_eq!(
            sent[0].payload,
            [
                &[0x00, 0x40, 0, 2][..],
                &[0, 5],
                b"a.png",
                &[0, 5],
                b"b.ogg"
            ]
            .concat()
        );
        assert_eq!((sent[0].channel, sent[0].reliable), (1, true));

        feed(&mut s, &media(&[("a.png", png)]));
        assert_eq!(s.state(), State::Joining, "one file still missing");
        assert!(drain(&mut s).is_empty());
        feed(&mut s, &media(&[("b.ogg", ogg)]));
        assert_eq!(s.state(), State::Ready);

        let sent = drain(&mut s);
        assert_eq!(sent.len(), 1);
        assert_eq!(command_of(&sent[0]), 0x43);
        assert_eq!((sent[0].channel, sent[0].reliable), (1, true));
        // major, minor, patch, reserved, string, then the formspec version
        assert_eq!(sent[0].payload[5], 0);
        assert_eq!(sent[0].payload[sent[0].payload.len() - 2..], [0, 12]);

        assert_eq!(
            events(&mut s),
            vec![
                Event::ItemDefinitions { count: 0 },
                Event::NodeDefinitions { count: 0 },
                Event::MediaAnnounced {
                    count: 2,
                    wanted: 2,
                    remote_servers: "http://media/".into()
                },
                received("a.png", png, MediaSource::Server),
                received("b.ogg", ogg, MediaSource::Server),
                Event::Ready,
            ]
        );
    }

    #[test]
    fn order_of_definitions_and_media_does_not_matter() {
        let mut s = joining();
        feed(&mut s, &announce(&[("a", b"x")], ""));
        feed(&mut s, &media(&[("a", b"x")]));
        feed(&mut s, &defs(0x3a, &EMPTY_NODES));
        assert_eq!(s.state(), State::Joining);
        feed(&mut s, &defs(0x3d, &EMPTY_ITEMS));
        assert_eq!(s.state(), State::Ready);
    }

    #[test]
    fn no_media_means_no_request_and_ready_with_the_definitions() {
        let mut s = joining();
        feed(&mut s, &defs(0x3d, &EMPTY_ITEMS));
        feed(&mut s, &defs(0x3a, &EMPTY_NODES));
        feed(&mut s, &announce(&[], ""));
        assert_eq!(s.state(), State::Ready);
        let sent = drain(&mut s);
        assert_eq!(sent.len(), 1, "only CLIENT_READY: {sent:?}");
        assert_eq!(command_of(&sent[0]), 0x43);
    }

    #[test]
    fn media_with_a_wrong_hash_is_rejected_but_counts_as_received() {
        let cache = Arc::new(MemoryMediaCache::new());
        let mut s = joining_with_cache(&cache);
        feed(&mut s, &defs(0x3d, &EMPTY_ITEMS));
        feed(&mut s, &defs(0x3a, &EMPTY_NODES));
        feed(&mut s, &announce(&[("a", b"expected")], ""));
        feed(&mut s, &media(&[("a", b"tampered")]));
        let got = events(&mut s);
        assert!(got.contains(&Event::MediaRejected { name: "a".into() }));
        assert!(!got.iter().any(|e| matches!(e, Event::MediaReceived { .. })));
        // as in Luanti the file is neither used nor cached, and the join
        // does not wait for it forever
        assert!(cache.is_empty());
        assert_eq!(s.state(), State::Ready);
    }

    #[test]
    fn unannounced_duplicate_and_early_media_are_ignored() {
        let mut s = joining();
        // before any announcement
        feed(&mut s, &media(&[("a", b"x")]));
        feed(&mut s, &announce(&[("a", b"x")], ""));
        feed(&mut s, &media(&[("zzz", b"?"), ("a", b"x"), ("a", b"x")]));
        let received = events(&mut s)
            .into_iter()
            .filter(|e| matches!(e, Event::MediaReceived { .. }))
            .count();
        assert_eq!(received, 1);
    }

    #[test]
    fn a_second_announcement_is_ignored() {
        let mut s = joining();
        feed(&mut s, &announce(&[("a", b"x")], ""));
        drain(&mut s);
        feed(&mut s, &announce(&[("b", b"y")], ""));
        assert!(drain(&mut s).is_empty(), "no second request");
    }

    #[test]
    fn repeated_announced_names_are_requested_once() {
        let mut s = joining();
        feed(&mut s, &announce(&[("a", b"x"), ("a", b"x")], ""));
        let sent = drain(&mut s);
        assert_eq!(&sent[0].payload[..4], [0x00, 0x40, 0, 1]);
        feed(&mut s, &defs(0x3d, &EMPTY_ITEMS));
        feed(&mut s, &defs(0x3a, &EMPTY_NODES));
        feed(&mut s, &media(&[("a", b"x")]));
        assert_eq!(s.state(), State::Ready);
    }

    #[test]
    fn corrupt_content_is_an_error_and_changes_nothing() {
        let mut s = joining();
        let mut bad = vec![0x00, 0x3d];
        bad.extend(long(b"not zstd"));
        assert!(s.handle_payload(&bad, ms(5)).is_err());
        assert_eq!(s.state(), State::Joining);
        assert!(events(&mut s).is_empty());
        // and the session carries on
        feed(&mut s, &defs(0x3d, &EMPTY_ITEMS));
        assert_eq!(events(&mut s), vec![Event::ItemDefinitions { count: 0 }]);
    }

    #[test]
    fn other_messages_while_joining_pass_through() {
        let mut s = joining();
        feed(&mut s, &[0x00, 0x3f, 1]);
        assert!(matches!(
            events(&mut s).as_slice(),
            [Event::Message(ToClient::Other { command: 0x3f, .. })]
        ));
    }

    #[test]
    fn after_ready_everything_passes_through() {
        let mut s = joining();
        feed(&mut s, &defs(0x3d, &EMPTY_ITEMS));
        feed(&mut s, &defs(0x3a, &EMPTY_NODES));
        feed(&mut s, &announce(&[], ""));
        events(&mut s);
        feed(&mut s, &defs(0x3d, &EMPTY_ITEMS));
        assert_eq!(
            events(&mut s),
            vec![Event::Message(ToClient::ItemDef {
                data: EMPTY_ITEMS.to_vec()
            })]
        );
        assert_eq!(s.state(), State::Ready);
    }

    // ---- join timeout ------------------------------------------------------

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    fn timed_out_waiting_for(s: &Session<FakeAuth>) -> String {
        match s.error() {
            Some(SessionError::JoinTimedOut(w)) => w.clone(),
            other => panic!("expected a join timeout, got {other:?}"),
        }
    }

    #[test]
    fn silence_before_hello_times_out() {
        let mut s = session();
        assert_eq!(s.next_timeout(), Some(INIT_RESEND_INTERVAL));
        s.handle_timeout(ms(29_999));
        assert_eq!(s.state(), State::AwaitingHello);
        s.handle_timeout(secs(30));
        assert_eq!(s.state(), State::Failed);
        assert_eq!(timed_out_waiting_for(&s), "the server's hello");
        assert_eq!(s.next_timeout(), None);
    }

    #[test]
    fn progress_restarts_the_clock() {
        let mut s = session();
        s.handle_payload(&hello(SRP), secs(20)).unwrap();
        // the deadline moved from 30s to 50s
        s.handle_timeout(secs(49));
        assert_eq!(s.state(), State::Authenticating(Mechanism::Srp));
        s.handle_timeout(secs(50));
        assert_eq!(s.state(), State::Failed);
        assert_eq!(timed_out_waiting_for(&s), "authentication to finish");
    }

    #[test]
    fn a_stall_on_content_says_what_is_missing() {
        let mut s = joining();
        s.handle_payload(&defs(0x3d, &EMPTY_ITEMS), secs(5))
            .unwrap();
        s.handle_payload(&announce(&[("a", b"1"), ("b", b"2")], ""), secs(6))
            .unwrap();
        s.handle_payload(&media(&[("a", b"1")]), secs(7)).unwrap();
        s.handle_timeout(secs(36));
        assert_eq!(s.state(), State::Joining, "deadline is 37s");
        s.handle_timeout(secs(37));
        assert_eq!(s.state(), State::Failed);
        assert_eq!(
            timed_out_waiting_for(&s),
            "node definitions, 1 media file(s)"
        );
    }

    #[test]
    fn unrelated_traffic_does_not_count_as_progress() {
        let mut s = joining();
        for t in 1..40 {
            s.handle_payload(&[0x00, 0x3f, 1], secs(t)).unwrap();
        }
        s.handle_timeout(secs(40));
        assert_eq!(s.state(), State::Failed);
    }

    #[test]
    fn the_timeout_can_be_disabled_and_stops_at_ready() {
        let mut cfg = Config::new("alice");
        cfg.join_timeout = None;
        let mut s = Session::new(cfg, FakeAuth::default(), ms(0)).unwrap();
        s.handle_timeout(secs(10_000));
        assert_eq!(s.state(), State::AwaitingHello);

        let mut s = joining();
        s.handle_payload(&defs(0x3d, &EMPTY_ITEMS), ms(10)).unwrap();
        s.handle_payload(&defs(0x3a, &EMPTY_NODES), ms(11)).unwrap();
        s.handle_payload(&announce(&[], ""), ms(12)).unwrap();
        assert_eq!(s.state(), State::Ready);
        assert_eq!(s.next_timeout(), None);
        s.handle_timeout(secs(10_000));
        assert_eq!(s.state(), State::Ready);
    }

    // ---- media cache -------------------------------------------------------

    use crate::media_cache::MemoryMediaCache;

    fn joining_with_cache(cache: &Arc<MemoryMediaCache>) -> Session<FakeAuth> {
        let mut cfg = Config::new("alice");
        let shared: Arc<dyn MediaCache> = cache.clone();
        cfg.media_cache = Some(shared);
        cfg.remote_media = true;
        cfg.deliver_media = true;
        let mut s = Session::new(cfg, FakeAuth::default(), ms(0)).unwrap();
        s.handle_payload(&hello(SRP), ms(1)).unwrap();
        s.handle_payload(&srp_s_b(), ms(2)).unwrap();
        s.handle_payload(&auth_accept(), ms(3)).unwrap();
        drain(&mut s);
        events(&mut s);
        s
    }

    fn requested_names(sent: &[Outgoing]) -> Vec<String> {
        let Some(first) = sent.first() else {
            return vec![];
        };
        let Some(names) = parse_request(&first.payload) else {
            panic!("not a request: {first:?}");
        };
        names
    }

    /// Decodes a `REQUEST_MEDIA` payload into its names.
    fn parse_request(payload: &[u8]) -> Option<Vec<String>> {
        let mut r = ferris_luanti_proto::wire::Reader::new(payload);
        if r.u16().ok()? != 0x40 {
            return None;
        }
        let count = r.u16().ok()?;
        (0..count).map(|_| r.text().ok()).collect()
    }

    #[test]
    fn cached_media_is_not_requested() {
        let cache = Arc::new(MemoryMediaCache::new());
        cache.put(&sha1_of(b"AAA"), b"AAA");
        let mut s = joining_with_cache(&cache);
        feed(&mut s, &announce(&[("a", b"AAA"), ("b", b"BBB")], ""));
        let sent = drain(&mut s);
        assert_eq!(sent.len(), 1);
        assert_eq!(requested_names(&sent), vec!["b".to_string()]);
        let got = events(&mut s);
        assert!(got.contains(&received("a", b"AAA", MediaSource::Cache)));
    }

    #[test]
    fn a_fully_cached_announcement_sends_no_request_and_can_finish() {
        let cache = Arc::new(MemoryMediaCache::new());
        cache.put(&sha1_of(b"AAA"), b"AAA");
        let mut s = joining_with_cache(&cache);
        feed(&mut s, &defs(0x3d, &EMPTY_ITEMS));
        feed(&mut s, &defs(0x3a, &EMPTY_NODES));
        feed(&mut s, &announce(&[("a", b"AAA")], ""));
        assert_eq!(s.state(), State::Ready);
        let sent = drain(&mut s);
        assert_eq!(sent.len(), 1, "only CLIENT_READY: {sent:?}");
        assert_eq!(command_of(&sent[0]), 0x43);
    }

    #[test]
    fn a_damaged_cache_entry_is_a_miss() {
        let cache = Arc::new(MemoryMediaCache::new());
        // stored under the hash of "AAA" but holding other bytes
        cache.put(&sha1_of(b"AAA"), b"tampered");
        let mut s = joining_with_cache(&cache);
        feed(&mut s, &announce(&[("a", b"AAA")], ""));
        assert_eq!(requested_names(&drain(&mut s)), vec!["a".to_string()]);
        assert!(
            !events(&mut s)
                .iter()
                .any(|e| matches!(e, Event::MediaReceived { .. }))
        );
    }

    #[test]
    fn verified_downloads_are_cached_and_bad_ones_are_not() {
        let cache = Arc::new(MemoryMediaCache::new());
        let mut s = joining_with_cache(&cache);
        feed(
            &mut s,
            &announce(&[("good", b"GOOD"), ("bad", b"EXPECTED")], ""),
        );
        feed(&mut s, &media(&[("good", b"GOOD"), ("bad", b"WRONG")]));
        assert_eq!(cache.get(&sha1_of(b"GOOD")), Some(b"GOOD".to_vec()));
        assert_eq!(cache.get(&sha1_of(b"WRONG")), None);
        assert_eq!(cache.get(&sha1_of(b"EXPECTED")), None);
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn the_files_that_arrived_are_remembered_by_name() {
        let cache = Arc::new(MemoryMediaCache::new());
        cache.put(&sha1_of(b"AAA"), b"AAA");
        let mut s = joining_with_cache(&cache);
        assert!(s.media_files().is_empty());
        assert!(s.media_cache().is_some());
        let files: [(&str, &[u8]); 3] = [("a", b"AAA"), ("b", b"BBB"), ("bad", b"EXPECTED")];
        feed(&mut s, &announce(&files, ""));
        feed(&mut s, &media(&[("b", b"BBB"), ("bad", b"WRONG")]));
        let expected = [("a", b"AAA"), ("b", b"BBB")].map(|(n, d)| (n.to_string(), sha1_of(d)));
        assert_eq!(s.media_files(), &BTreeMap::from(expected));
        assert!(joining().media_cache().is_none());
    }

    // ---- remote (HTTP) media -------------------------------------------------

    fn joining_remote(remote_media: bool) -> Session<FakeAuth> {
        let mut cfg = Config::new("alice");
        cfg.remote_media = remote_media;
        cfg.deliver_media = true;
        let mut s = Session::new(cfg, FakeAuth::default(), ms(0)).unwrap();
        s.handle_payload(&hello(SRP), ms(1)).unwrap();
        s.handle_payload(&srp_s_b(), ms(2)).unwrap();
        s.handle_payload(&auth_accept(), ms(3)).unwrap();
        drain(&mut s);
        events(&mut s);
        s
    }

    #[test]
    fn remote_servers_defer_the_request_and_hand_out_a_job() {
        let mut s = joining_remote(true);
        feed(
            &mut s,
            &announce(
                &[("a", b"AAA"), ("b", b"BBB")],
                " http://one/ , ,http://two/",
            ),
        );
        assert!(
            drain(&mut s).is_empty(),
            "nothing asked of the game server yet"
        );
        let job = s.take_remote_media_job().unwrap();
        assert_eq!(job.servers, vec!["http://one/", "http://two/"]);
        assert_eq!(
            job.files
                .iter()
                .map(|f| (f.name.as_str(), f.sha1))
                .collect::<Vec<_>>(),
            vec![("a", sha1_of(b"AAA")), ("b", sha1_of(b"BBB"))]
        );
        assert!(s.take_remote_media_job().is_none(), "only once");
    }

    #[test]
    fn what_remote_servers_cannot_supply_is_requested_afterward() {
        let mut s = joining_remote(true);
        feed(
            &mut s,
            &announce(&[("a", b"AAA"), ("b", b"BBB"), ("c", b"CCC")], "http://x/"),
        );
        s.take_remote_media_job().unwrap();
        events(&mut s);

        assert!(s.remote_media_fetched("a", b"AAA".to_vec()).unwrap());
        let got = events(&mut s);
        assert_eq!(got, vec![received("a", b"AAA", MediaSource::Http)]);
        // a wrong body, an unknown name and a repeat are all refused
        assert!(!s.remote_media_fetched("b", b"nope".to_vec()).unwrap());
        assert!(!s.remote_media_fetched("zzz", b"AAA".to_vec()).unwrap());
        assert!(!s.remote_media_fetched("a", b"AAA".to_vec()).unwrap());
        assert!(events(&mut s).is_empty());
        assert!(drain(&mut s).is_empty());

        s.remote_media_finished().unwrap();
        let sent = drain(&mut s);
        assert_eq!(sent.len(), 1);
        assert_eq!(
            parse_request(&sent[0].payload).unwrap(),
            vec!["b".to_string(), "c".to_string()]
        );
        // the fallback is requested once only
        s.remote_media_finished().unwrap();
        assert!(drain(&mut s).is_empty());
        // and files can still arrive the usual way
        feed(&mut s, &media(&[("b", b"BBB")]));
        assert!(
            events(&mut s)
                .iter()
                .any(|e| matches!(e, Event::MediaReceived { name, .. } if name == "b"))
        );
    }

    #[test]
    fn everything_from_remote_servers_means_no_request_at_all() {
        let mut s = joining_remote(true);
        feed(&mut s, &defs(0x3d, &EMPTY_ITEMS));
        feed(&mut s, &defs(0x3a, &EMPTY_NODES));
        feed(&mut s, &announce(&[("a", b"AAA")], "http://x/"));
        s.take_remote_media_job().unwrap();
        assert_eq!(s.state(), State::Joining);
        assert!(s.remote_media_fetched("a", b"AAA".to_vec()).unwrap());
        assert_eq!(s.state(), State::Ready);
        s.remote_media_finished().unwrap();
        let sent = drain(&mut s);
        assert_eq!(sent.len(), 1, "only CLIENT_READY: {sent:?}");
        assert_eq!(command_of(&sent[0]), 0x43);
    }

    #[test]
    fn remote_media_can_be_turned_off_or_unused() {
        // turned off: the request goes out at once, whatever the server says
        let mut s = joining_remote(false);
        feed(&mut s, &announce(&[("a", b"AAA")], "http://x/"));
        assert_eq!(drain(&mut s).len(), 1);
        assert!(s.take_remote_media_job().is_none());
        // on, but the server named none: also at once
        let mut s = joining_remote(true);
        feed(&mut s, &announce(&[("a", b"AAA")], " , "));
        assert_eq!(drain(&mut s).len(), 1);
        assert!(s.take_remote_media_job().is_none());
        // on, but the cache already has everything: nothing to download
        let cache = Arc::new(MemoryMediaCache::new());
        cache.put(&sha1_of(b"AAA"), b"AAA");
        let mut s = joining_with_cache(&cache);
        feed(&mut s, &announce(&[("a", b"AAA")], "http://x/"));
        assert!(drain(&mut s).is_empty());
        assert!(s.take_remote_media_job().is_none());
    }

    #[test]
    fn remote_downloads_are_cached_and_count_as_progress() {
        let cache = Arc::new(MemoryMediaCache::new());
        let mut s = joining_with_cache(&cache);
        feed(
            &mut s,
            &announce(&[("a", b"AAA"), ("b", b"BBB")], "http://x/"),
        );
        s.take_remote_media_job().unwrap();
        s.remote_media_fetched("a", b"AAA".to_vec()).unwrap();
        assert_eq!(cache.get(&sha1_of(b"AAA")), Some(b"AAA".to_vec()));
        assert_eq!(cache.len(), 1);
    }

    // ---- media policy, delivery and lazy definitions -----------------------

    fn joining_with(configure: impl FnOnce(&mut Config)) -> Session<FakeAuth> {
        let mut cfg = Config::new("alice");
        cfg.remote_media = false;
        configure(&mut cfg);
        let mut s = Session::new(cfg, FakeAuth::default(), ms(0)).unwrap();
        s.handle_payload(&hello(SRP), ms(1)).unwrap();
        s.handle_payload(&srp_s_b(), ms(2)).unwrap();
        s.handle_payload(&auth_accept(), ms(3)).unwrap();
        drain(&mut s);
        events(&mut s);
        s
    }

    #[test]
    fn the_formspec_version_asked_for_is_the_one_the_server_is_told() {
        let version_sent = |configure: fn(&mut Config)| {
            let mut s = joining_with(configure);
            feed(&mut s, &defs(0x3d, &EMPTY_ITEMS));
            feed(&mut s, &defs(0x3a, &EMPTY_NODES));
            feed(&mut s, &announce(&[], ""));
            let sent = drain(&mut s);
            assert_eq!(command_of(&sent[0]), 0x43);
            sent[0].payload[sent[0].payload.len() - 2..].to_vec()
        };
        // what Luanti 5.18.0's own client says, unless the program says another
        assert_eq!(version_sent(|_| {}), [0, 12]);
        assert_eq!(version_sent(|c| c.formspec_version = 1), [0, 1]);
        assert_eq!(version_sent(|c| c.formspec_version = 8), [0, 8]);
    }

    #[test]
    fn media_none_asks_for_nothing_and_finishes_with_the_definitions() {
        let mut s = joining_with(|c| c.media = MediaPolicy::None);
        feed(&mut s, &defs(0x3d, &EMPTY_ITEMS));
        feed(&mut s, &defs(0x3a, &EMPTY_NODES));
        feed(
            &mut s,
            &announce(&[("a", b"AAA"), ("b", b"BBB")], "http://x/"),
        );
        assert_eq!(s.state(), State::Ready);
        let sent = drain(&mut s);
        assert_eq!(sent.len(), 1, "only CLIENT_READY: {sent:?}");
        assert_eq!(command_of(&sent[0]), 0x43);
        assert!(s.take_remote_media_job().is_none());
        let got = events(&mut s);
        assert!(got.contains(&Event::MediaAnnounced {
            count: 2,
            wanted: 0,
            remote_servers: "http://x/".into()
        }));
        // files sent anyway are ignored
        feed(&mut s, &media(&[("a", b"AAA")]));
        assert!(
            !events(&mut s)
                .iter()
                .any(|e| matches!(e, Event::MediaReceived { .. }))
        );
    }

    #[test]
    fn media_only_requests_just_the_named_files() {
        let mut s = joining_with(|c| c.media = MediaPolicy::Only(vec!["b".into(), "zzz".into()]));
        feed(
            &mut s,
            &announce(&[("a", b"AAA"), ("b", b"BBB"), ("c", b"CCC")], ""),
        );
        let sent = drain(&mut s);
        assert_eq!(requested_names(&sent), vec!["b".to_string()]);
        let got = events(&mut s);
        assert!(matches!(
            got.as_slice(),
            [Event::MediaAnnounced {
                count: 3,
                wanted: 1,
                ..
            }]
        ));
        feed(&mut s, &defs(0x3d, &EMPTY_ITEMS));
        feed(&mut s, &defs(0x3a, &EMPTY_NODES));
        assert_eq!(s.state(), State::Joining, "b is still missing");
        feed(&mut s, &media(&[("a", b"AAA"), ("b", b"BBB")]));
        assert_eq!(s.state(), State::Ready);
        // a was never wanted, so it is not reported
        let names: Vec<String> = events(&mut s)
            .into_iter()
            .filter_map(|e| match e {
                Event::MediaReceived { name, .. } => Some(name),
                _ => None,
            })
            .collect();
        assert_eq!(names, vec!["b".to_string()]);
    }

    #[test]
    fn contents_are_left_out_of_events_unless_asked_for() {
        let cache = Arc::new(MemoryMediaCache::new());
        let mut s = joining_with(|c| {
            let shared: Arc<dyn MediaCache> = cache.clone();
            c.media_cache = Some(shared);
        });
        feed(&mut s, &announce(&[("a", b"AAAA")], ""));
        feed(&mut s, &media(&[("a", b"AAAA")]));
        let got = events(&mut s);
        assert!(got.contains(&Event::MediaReceived {
            name: "a".into(),
            sha1: sha1_of(b"AAAA"),
            size: 4,
            data: None,
            source: MediaSource::Server,
        }));
        // the download went to the cache instead
        assert_eq!(cache.get(&sha1_of(b"AAAA")), Some(b"AAAA".to_vec()));
    }

    /// A cache that counts how often its files are read.
    #[derive(Debug, Default)]
    struct CountingCache {
        inner: MemoryMediaCache,
        gets: std::sync::atomic::AtomicUsize,
    }

    impl MediaCache for CountingCache {
        fn get(&self, sha1: &[u8; 20]) -> Option<Vec<u8>> {
            self.gets.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.inner.get(sha1)
        }

        fn size(&self, sha1: &[u8; 20]) -> Option<u64> {
            self.inner.size(sha1)
        }

        fn put(&self, sha1: &[u8; 20], data: &[u8]) {
            self.inner.put(sha1, data);
        }
    }

    #[test]
    fn cache_hits_are_not_read_when_contents_are_not_delivered() {
        let cache = Arc::new(CountingCache::default());
        cache.put(&sha1_of(b"AAAA"), b"AAAA");
        let mut s = joining_with(|c| {
            let shared: Arc<dyn MediaCache> = cache.clone();
            c.media_cache = Some(shared);
        });
        feed(&mut s, &announce(&[("a", b"AAAA")], ""));
        assert!(drain(&mut s).is_empty(), "nothing to request");
        assert_eq!(cache.gets.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert!(events(&mut s).contains(&Event::MediaReceived {
            name: "a".into(),
            sha1: sha1_of(b"AAAA"),
            size: 4,
            data: None,
            source: MediaSource::Cache,
        }));

        // asking for contents does read, and check, them
        let mut s = joining_with(|c| {
            let shared: Arc<dyn MediaCache> = cache.clone();
            c.media_cache = Some(shared);
            c.deliver_media = true;
        });
        feed(&mut s, &announce(&[("a", b"AAAA")], ""));
        assert_eq!(cache.gets.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert!(events(&mut s).contains(&received("a", b"AAAA", MediaSource::Cache)));
    }

    /// An item manager whose one entry has a valid name and nothing else.
    fn broken_item_defs() -> Vec<u8> {
        // version 0, one entry of 5 bytes (item version 6, type 1, name "x"),
        // no aliases
        vec![0, 0, 1, 0, 5, 6, 1, 0, 1, 0x78, 0, 0]
    }

    #[test]
    fn definitions_are_indexed_and_parsed_on_demand() {
        let mut s = joining_with(|_| {});
        feed(&mut s, &defs(0x3d, &broken_item_defs()));
        assert_eq!(events(&mut s), vec![Event::ItemDefinitions { count: 1 }]);
        let items = s.item_defs().unwrap();
        assert!(items.contains("x"));
        assert!(items.get("x").is_err(), "its contents do not parse");
        assert_eq!(items.get("other").unwrap(), None);
    }

    #[test]
    fn validating_definitions_rejects_what_luanti_would() {
        let mut s = joining_with(|c| c.validate_definitions = true);
        let err = s
            .handle_payload(&defs(0x3d, &broken_item_defs()), ms(10))
            .unwrap_err();
        assert!(matches!(err, SessionError::Wire(_)), "{err:?}");
        assert!(s.item_defs().is_none(), "nothing was recorded");
        assert!(events(&mut s).is_empty());
    }

    // ---- chat -----------------------------------------------------------------

    /// A session that has finished joining, at time 100 ms.
    fn ready_with(configure: impl FnOnce(&mut Config)) -> Session<FakeAuth> {
        let mut s = joining_with(configure);
        feed(&mut s, &defs(0x3d, &EMPTY_ITEMS));
        feed(&mut s, &defs(0x3a, &EMPTY_NODES));
        feed(&mut s, &announce(&[], ""));
        assert_eq!(s.state(), State::Ready);
        drain(&mut s);
        events(&mut s);
        s
    }

    fn ready() -> Session<FakeAuth> {
        ready_with(|_| {})
    }

    /// The text of a sent chat payload (`TOSERVER_CHAT_MESSAGE`).
    fn chat_text(out: &Outgoing) -> String {
        let mut r = ferris_luanti_proto::wire::Reader::new(&out.payload);
        assert_eq!(r.u16().unwrap(), 0x32, "not a chat message");
        r.wide_string().unwrap()
    }

    fn sent_chat(s: &mut Session<FakeAuth>) -> Vec<String> {
        drain(s)
            .iter()
            .inspect(|o| assert_eq!((o.channel, o.reliable), (0, true)))
            .map(chat_text)
            .collect()
    }

    #[test]
    fn chat_waits_for_the_join_to_finish() {
        let mut s = joining();
        assert_eq!(s.send_chat("hi", ms(10)), Err(ChatError::NotJoined));
        assert_eq!(
            s.send_command("help", "", ms(10)),
            Err(ChatError::NotJoined)
        );
        assert!(drain(&mut s).is_empty());
        // and a denied or failed session cannot chat either
        let mut s = session();
        s.handle_payload(&denied(), ms(1)).unwrap();
        assert_eq!(s.send_chat("hi", ms(2)), Err(ChatError::NotJoined));
    }

    #[test]
    fn chat_goes_out_at_once_on_channel_0() {
        let mut s = ready();
        s.send_chat("hello ☃ world", ms(200)).unwrap();
        assert_eq!(sent_chat(&mut s), vec!["hello ☃ world".to_string()]);
        assert_eq!(s.queued_chat(), 0);
    }

    #[test]
    fn bad_chat_is_refused_before_it_costs_anything() {
        let mut s = ready();
        for (text, error) in [
            ("", ChatError::Empty),
            ("   \t ", ChatError::Empty),
            ("two\nlines", ChatError::Newline),
            ("carriage\rreturn", ChatError::Newline),
        ] {
            assert_eq!(s.send_chat(text, ms(200)), Err(error), "{text:?}");
        }
        let too_long = "x".repeat(65536);
        assert_eq!(s.send_chat(&too_long, ms(200)), Err(ChatError::TooLong));
        // exactly the wire limit is accepted (a pair counts as two units)
        assert!(s.send_chat(&"x".repeat(65535), ms(200)).is_ok());
        assert_eq!(
            s.send_chat(&"😀".repeat(32768), ms(200)),
            Err(ChatError::TooLong)
        );
        assert_eq!(drain(&mut s).len(), 1, "only the one that was accepted");
    }

    #[test]
    fn commands_are_chat_lines_starting_with_a_slash() {
        let mut s = ready();
        s.send_command("status", "", ms(200)).unwrap();
        s.send_command("/give", "alice default:stone 3", ms(200))
            .unwrap();
        s.send_command("msg", "  bob hi there ", ms(200)).unwrap();
        assert_eq!(
            sent_chat(&mut s),
            vec![
                "/status".to_string(),
                "/give alice default:stone 3".to_string(),
                "/msg bob hi there ".to_string(),
            ]
        );
        for bad in ["", "/", "two words", "new\nline"] {
            assert_eq!(
                s.send_command(bad, "", ms(200)),
                Err(ChatError::BadCommand),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn chat_is_paced_like_luantis_client() {
        // Luanti: 5 in the allowance to start, refilled at 1.25 a second
        let mut s = ready();
        // (the session began at time 0, so none has been refilled yet)
        for i in 0..8 {
            s.send_chat(&format!("m{i}"), ms(0)).unwrap();
        }
        assert_eq!(sent_chat(&mut s).len(), 5, "the starting allowance");
        assert_eq!(s.queued_chat(), 3);
        // the next one is due when the allowance reaches 1: 0.8 s later
        let due = s.next_timeout().unwrap();
        assert!(due >= ms(790) && due <= ms(810), "{due:?}");
        s.handle_timeout(due - ms(1));
        assert!(drain(&mut s).is_empty(), "not yet");
        s.handle_timeout(due);
        assert_eq!(sent_chat(&mut s), vec!["m5".to_string()]);
        assert_eq!(s.queued_chat(), 2);
        // the rest follow, one per 0.8 s
        let mut last = due;
        for expected in ["m6", "m7"] {
            let next = s.next_timeout().unwrap();
            assert!(next - last >= ms(790) && next - last <= ms(810), "{next:?}");
            s.handle_timeout(next);
            assert_eq!(sent_chat(&mut s), vec![expected.to_string()]);
            last = next;
        }
        assert_eq!(s.queued_chat(), 0);
        assert_eq!(s.next_timeout(), None);
    }

    #[test]
    fn a_long_idle_refills_only_up_to_the_burst() {
        let mut s = ready();
        for i in 0..15 {
            s.send_chat(&format!("m{i}"), secs(3600)).unwrap();
        }
        assert_eq!(sent_chat(&mut s).len(), 10, "the burst, not the idle time");
        assert_eq!(s.queued_chat(), 5);
    }

    #[test]
    fn the_queue_has_a_limit() {
        let mut s = ready_with(|c| {
            c.chat = ChatLimits {
                burst: 1.0,
                per_second: 1.0,
                max_queue: Some(2),
            }
        });
        // an allowance of 5 is capped to the burst of 1 on first use
        s.send_chat("a", ms(200)).unwrap();
        s.send_chat("b", ms(200)).unwrap();
        s.send_chat("c", ms(200)).unwrap();
        assert_eq!(s.queued_chat(), 2);
        assert_eq!(s.send_chat("d", ms(200)), Err(ChatError::QueueFull));
        assert_eq!(sent_chat(&mut s), vec!["a".to_string()]);
        // an unlimited queue never refuses
        let mut s = ready_with(|c| c.chat.max_queue = None);
        for i in 0..500 {
            s.send_chat(&format!("m{i}"), ms(200)).unwrap();
        }
        assert_eq!(s.queued_chat(), 495);
    }

    #[test]
    fn without_a_refill_rate_a_spent_allowance_stays_spent() {
        let mut s = ready_with(|c| c.chat.per_second = 0.0);
        for i in 0..7 {
            s.send_chat(&format!("m{i}"), ms(200)).unwrap();
        }
        assert_eq!(sent_chat(&mut s).len(), 5);
        assert_eq!(
            s.next_timeout(),
            None,
            "no timer for something that never comes"
        );
        s.handle_timeout(secs(9999));
        assert!(drain(&mut s).is_empty());
    }

    #[test]
    fn chat_arrives_as_events_while_joining_and_after() {
        let line = |kind, sender: &str, message: &str| {
            ToClient::ChatMessage {
                kind,
                sender: sender.into(),
                message: message.into(),
                timestamp: 1234,
            }
            .encode()
            .unwrap()
        };
        let mut s = joining();
        feed(&mut s, &line(ChatKind::Raw, "", "<bob> hello"));
        let mut s2 = ready();
        feed(
            &mut s2,
            &line(ChatKind::System, "", "-!- You don't have permission"),
        );
        feed(&mut s2, &line(ChatKind::Normal, "bob", "hi"));
        assert_eq!(
            events(&mut s),
            vec![Event::Chat {
                kind: ChatKind::Raw,
                sender: String::new(),
                message: "<bob> hello".into(),
                timestamp: 1234
            }]
        );
        let got = events(&mut s2);
        assert_eq!(got.len(), 2);
        assert!(matches!(
            &got[0],
            Event::Chat {
                kind: ChatKind::System,
                ..
            }
        ));
        assert!(matches!(
            &got[1],
            Event::Chat { sender, message, .. } if sender == "bob" && message == "hi"
        ));
        // a dropped (unknown version) message produces nothing
        feed(&mut s2, &[0x00, 0x2f, 9, 0]);
        assert!(matches!(
            events(&mut s2).as_slice(),
            [Event::Message(ToClient::Other { command: 0x2f, .. })]
        ));
    }

    // ---- the map ----------------------------------------------------------------

    fn v(x: i16, y: i16, z: i16) -> V3s16 {
        V3s16 { x, y, z }
    }

    fn block_message(pos: V3s16, fill: u16) -> Vec<u8> {
        ToClient::BlockData {
            pos,
            data: MapBlock::filled(Node::new(fill)).encode_network(),
        }
        .encode()
        .unwrap()
    }

    /// The positions in every `GotBlocks` the session wants sent.
    fn acked(s: &mut Session<FakeAuth>) -> Vec<Vec<V3s16>> {
        drain(s)
            .iter()
            .filter(|o| command_of(o) == 0x24)
            .map(|o| {
                assert_eq!((o.channel, o.reliable), (2, true));
                let mut r = ferris_luanti_proto::wire::Reader::new(&o.payload[2..]);
                let count = r.u8().unwrap();
                (0..count).map(|_| r.v3s16().unwrap()).collect()
            })
            .collect()
    }

    #[test]
    fn blocks_are_stored_reported_and_acknowledged() {
        let mut s = ready();
        feed(&mut s, &block_message(v(0, 0, 0), 5));
        feed(&mut s, &block_message(v(-1, 2, 3), 6));
        assert_eq!(
            events(&mut s),
            vec![
                Event::BlockReceived { pos: v(0, 0, 0) },
                Event::BlockReceived { pos: v(-1, 2, 3) },
            ]
        );
        assert_eq!(s.world().block_count(), 2);
        assert_eq!(s.world().node(v(3, 3, 3)), Some(Node::new(5)));
        assert_eq!(s.world().node(v(-16, 32, 48)), Some(Node::new(6)));
        // both blocks are acknowledged in one message
        assert_eq!(acked(&mut s), vec![vec![v(0, 0, 0), v(-1, 2, 3)]]);
        assert!(acked(&mut s).is_empty(), "each only once");
    }

    #[test]
    fn a_resent_block_reports_every_node_that_differs() {
        let mut s = ready();
        let send = |s: &mut Session<FakeAuth>, block: &MapBlock| {
            feed(
                s,
                &ToClient::BlockData {
                    pos: v(-1, 0, 2),
                    data: block.encode_network(),
                }
                .encode()
                .unwrap(),
            )
        };
        let mut block = MapBlock::filled(Node::new(5));
        send(&mut s, &block);
        // there was nothing to compare the first one with
        assert_eq!(
            events(&mut s),
            vec![Event::BlockReceived { pos: v(-1, 0, 2) }]
        );
        // the same again changes nothing
        send(&mut s, &block);
        assert_eq!(
            events(&mut s),
            vec![Event::BlockReceived { pos: v(-1, 0, 2) }]
        );
        // two nodes differ: another kind of node, and only another param2
        let turned = Node {
            param2: 3,
            ..Node::new(5)
        };
        block.set_node(v(-16, 0, 32), Node::new(9));
        block.set_node(v(-1, 15, 47), turned);
        send(&mut s, &block);
        assert_eq!(
            events(&mut s),
            vec![
                Event::BlockReceived { pos: v(-1, 0, 2) },
                Event::NodeChanged {
                    pos: v(-16, 0, 32),
                    node: Node::new(9)
                },
                Event::NodeChanged {
                    pos: v(-1, 15, 47),
                    node: turned
                },
            ]
        );
        // a block that was forgotten and comes again has nothing to compare with
        s.world.remove_block(v(-1, 0, 2));
        send(&mut s, &MapBlock::filled(Node::new(7)));
        assert_eq!(
            events(&mut s),
            vec![Event::BlockReceived { pos: v(-1, 0, 2) }]
        );
    }

    #[test]
    fn many_blocks_are_acknowledged_255_to_a_message() {
        let mut s = ready();
        for i in 0..300 {
            feed(&mut s, &block_message(v(i, 0, 0), 1));
        }
        let acks = acked(&mut s);
        assert_eq!(acks.iter().map(Vec::len).collect::<Vec<_>>(), [255, 45]);
        assert_eq!(acks[0][0], v(0, 0, 0));
        assert_eq!(acks[1][0], v(255, 0, 0));
    }

    #[test]
    fn without_track_map_blocks_are_acknowledged_but_not_kept() {
        let mut s = joining_with(|c| c.track_map = false);
        feed(&mut s, &defs(0x3d, &EMPTY_ITEMS));
        feed(&mut s, &defs(0x3a, &EMPTY_NODES));
        feed(&mut s, &announce(&[], ""));
        drain(&mut s);
        events(&mut s);
        // even garbage is not looked at when the map is not wanted
        feed(
            &mut s,
            &ToClient::BlockData {
                pos: v(0, 0, 0),
                data: vec![1, 2, 3],
            }
            .encode()
            .unwrap(),
        );
        assert!(events(&mut s).is_empty());
        assert_eq!(s.world().block_count(), 0);
        assert_eq!(acked(&mut s), vec![vec![v(0, 0, 0)]]);
    }

    #[test]
    fn a_block_that_cannot_be_read_is_an_error() {
        let mut s = ready();
        let bad = ToClient::BlockData {
            pos: v(0, 0, 0),
            data: vec![1, 2, 3, 4],
        }
        .encode()
        .unwrap();
        assert!(matches!(
            s.handle_payload(&bad, ms(300)),
            Err(SessionError::Wire(_))
        ));
        assert_eq!(s.world().block_count(), 0);
    }

    #[test]
    fn single_node_changes_apply_where_the_block_is_loaded() {
        let mut s = ready();
        let add = |pos, content| {
            ToClient::AddNode {
                pos,
                node: Node::new(content),
                keep_metadata: false,
            }
            .encode()
            .unwrap()
        };
        // nothing is loaded, so nothing happens
        feed(&mut s, &add(v(1, 1, 1), 9));
        feed(
            &mut s,
            &ToClient::RemoveNode { pos: v(1, 1, 1) }.encode().unwrap(),
        );
        assert!(events(&mut s).is_empty());

        feed(&mut s, &block_message(v(0, 0, 0), 5));
        events(&mut s);
        feed(&mut s, &add(v(1, 1, 1), 9));
        assert_eq!(s.world().node(v(1, 1, 1)), Some(Node::new(9)));
        feed(
            &mut s,
            &ToClient::RemoveNode { pos: v(1, 1, 1) }.encode().unwrap(),
        );
        assert_eq!(s.world().node(v(1, 1, 1)), Some(Node::new(126)));
        assert_eq!(
            events(&mut s),
            vec![
                Event::NodeChanged {
                    pos: v(1, 1, 1),
                    node: Node::new(9)
                },
                Event::NodeChanged {
                    pos: v(1, 1, 1),
                    node: Node::new(126)
                },
            ]
        );
        // a change just outside the loaded block is dropped
        feed(&mut s, &add(v(16, 0, 0), 3));
        assert!(events(&mut s).is_empty());
    }

    #[test]
    fn node_features_are_parsed_once_and_undefined_nodes_are_unknown() {
        let mut s = joining();
        assert_eq!(s.node_features(5).unwrap(), None, "no definitions yet");
        feed(&mut s, &defs(0x3a, &EMPTY_NODES));
        // built-ins have features although the server never sends them
        let air = s.node_features(126).unwrap().unwrap();
        assert_eq!(air.name, "air");
        assert!(!air.walkable);
        // an undefined id is the unknown node, as Luanti shows it
        let unknown = s.node_features(5).unwrap().unwrap();
        assert_eq!(unknown.name, "unknown");
        // asked again, the same allocation comes back
        assert!(Arc::ptr_eq(&unknown, &s.node_features(5).unwrap().unwrap()));
        assert_eq!(s.node_name(126), Some("air"));
        assert_eq!(s.node_name(5), None);
    }

    #[test]
    fn an_older_serialization_version_is_refused() {
        let mut s = session();
        let mut old = hello(SRP);
        old[2] = 28;
        // the map format changed at 29, so 28 is too old to read blocks of
        s.handle_payload(&old, ms(1)).unwrap_err();
        assert_eq!(s.state(), State::Failed);
        assert_eq!(s.error(), Some(&SessionError::UnsupportedSerialization(28)));
    }

    // ---- the player -------------------------------------------------------------

    fn move_player(x: f32, y: f32, z: f32) -> Vec<u8> {
        ToClient::MovePlayer {
            position: V3f { x, y, z },
            pitch: 5.0,
            yaw: 90.0,
        }
        .encode()
        .unwrap()
    }

    /// What a `PlayerPos` payload says: position in nodes and the range.
    fn position_report(o: &Outgoing) -> (V3f, u8) {
        assert_eq!((o.channel, o.reliable), (0, false));
        let mut r = ferris_luanti_proto::wire::Reader::new(&o.payload);
        assert_eq!(r.u16().unwrap(), 0x23);
        let hundredths =
            |r: &mut ferris_luanti_proto::wire::Reader<'_>| r.i32().unwrap() as f32 / 1000.0;
        let position = V3f {
            x: hundredths(&mut r),
            y: hundredths(&mut r),
            z: hundredths(&mut r),
        };
        // skip speed (12), pitch, yaw, keys (12), fov (1), then the range
        r.take(12 + 4 + 4 + 4 + 1).unwrap();
        (position, r.u8().unwrap())
    }

    fn reports(s: &mut Session<FakeAuth>) -> Vec<(V3f, u8)> {
        drain(s)
            .iter()
            .filter(|o| command_of(o) == 0x23)
            .map(position_report)
            .collect()
    }

    #[test]
    fn the_servers_placement_is_reported_back_with_the_view_range() {
        let mut s = ready_with(|c| c.view_range = 6);
        assert_eq!(s.player().position(), None);
        assert_eq!(s.player().view_range(), 6);
        // nothing to report until the server has placed the player
        s.handle_timeout(secs(5));
        assert!(reports(&mut s).is_empty());

        // the wire has ten units to the node
        feed(&mut s, &move_player(35.0, 15.0, -20.0));
        assert_eq!(
            events(&mut s),
            vec![Event::Moved {
                position: V3f {
                    x: 3.5,
                    y: 1.5,
                    z: -2.0
                },
                pitch: 5.0,
                yaw: 90.0
            }]
        );
        assert_eq!(s.player().yaw(), 90.0);
        // due at once, then every interval (0.09 s from the server) five times
        assert_eq!(s.next_timeout(), Some(Duration::ZERO));
        let mut sent = Vec::new();
        let mut t = ms(0);
        for _ in 0..8 {
            let Some(due) = s.next_timeout() else { break };
            t = t.max(due);
            s.handle_timeout(t);
            sent.extend(reports(&mut s));
        }
        assert_eq!(sent.len(), 5, "one report and four repeats");
        for (position, range) in sent {
            assert_eq!(
                position,
                V3f {
                    x: 3.5,
                    y: 1.5,
                    z: -2.0
                }
            );
            assert_eq!(range, 6);
        }
        assert_eq!(
            s.next_timeout(),
            None,
            "then it stops until something changes"
        );
        // 5 reports at 0.09 s apart take 0.36 s
        assert!(t >= ms(350) && t <= ms(370), "{t:?}");
    }

    /// The keys a `PlayerPos` payload reports.
    fn keys_report(o: &Outgoing) -> u32 {
        let mut r = ferris_luanti_proto::wire::Reader::new(&o.payload);
        assert_eq!(r.u16().unwrap(), 0x23);
        // skip position (12), speed (12), pitch, yaw
        r.take(12 + 12 + 4 + 4).unwrap();
        r.u32().unwrap()
    }

    #[test]
    fn walking_with_noclip_is_noted_only_with_the_privilege() {
        let mut s = ready();
        feed(&mut s, &move_player(0.0, 0.0, 0.0));
        let ghost = WalkInput {
            noclip: true,
            ..WalkInput::default()
        };
        s.walk(ghost, 0.09).unwrap();
        assert!(!s.noclip(), "no privilege");
        let privileges = ToClient::Privileges(vec!["noclip".into()]);
        feed(&mut s, &privileges.encode().unwrap());
        s.walk(ghost, 0.09).unwrap();
        assert!(s.noclip());
        s.walk(WalkInput::default(), 0.09).unwrap();
        assert!(!s.noclip());
    }

    #[test]
    fn a_node_looked_at_is_pointed_at_within_reach() {
        let mut s = ready();
        feed(&mut s, &move_player(0.0, 0.0, 0.0));
        use ferris_luanti_proto::content::{CONTENT_AIR, CONTENT_UNKNOWN};
        let mut block = MapBlock::filled(Node::new(CONTENT_AIR));
        // at the height of the eyes, three nodes ahead
        let node = V3s16 { x: 0, y: 2, z: 3 };
        block.set_node(node, Node::new(CONTENT_UNKNOWN));
        let message = ToClient::BlockData {
            pos: V3s16 { x: 0, y: 0, z: 0 },
            data: block.encode_network(),
        };
        feed(&mut s, &message.encode().unwrap());
        let pointed = s.pointed_toward(0.0, 0.0).unwrap().expect("a node");
        assert_eq!(
            pointed.thing,
            PointedThing::Node {
                under: node,
                above: V3s16 { x: 0, y: 2, z: 2 },
            }
        );
        assert_eq!(pointed.boxes.len(), 1);
        assert_eq!(pointed.boxes[0].min.z, 2.5);
        // looking the other way there is nothing
        assert_eq!(s.pointed_toward(0.0, 180.0).unwrap(), None);
        s.set_look(0.0, 0.0);
        assert_eq!(s.pointed().unwrap(), Some(pointed));
    }

    #[test]
    fn an_object_in_front_of_a_node_is_what_is_pointed_at() {
        use ferris_luanti_proto::content::{CONTENT_AIR, CONTENT_UNKNOWN};
        use ferris_luanti_proto::object::{ObjectCommand, ObjectProperties, Pointable};
        let behind = V3s16 { x: 4, y: 2, z: 0 };
        // a thing of a node's size, three nodes along +x at eye height
        let thing = |pointable| {
            let mut s = ready();
            feed(&mut s, &move_player(0.0, 0.0, 0.0));
            let mut added = object_init("mob", false, 4, 30.0);
            let mut init = ObjectInit::decode(&added.init).unwrap();
            let properties = ObjectProperties {
                pointable,
                ..ObjectProperties::default()
            };
            init.messages = vec![ObjectCommand::SetProperties(Box::new(properties)).encode()];
            added.init = init.encode().unwrap();
            let add = ToClient::ActiveObjectRemoveAdd {
                removed: vec![],
                added: vec![added],
            };
            feed(&mut s, &add.encode().unwrap());
            // and a node behind it
            let mut block = MapBlock::filled(Node::new(CONTENT_AIR));
            block.set_node(behind, Node::new(CONTENT_UNKNOWN));
            let message = ToClient::BlockData {
                pos: V3s16 { x: 0, y: 0, z: 0 },
                data: block.encode_network(),
            };
            feed(&mut s, &message.encode().unwrap());
            s.pointed_toward(0.0, 270.0).unwrap()
        };
        let pointed = thing(Pointable::Yes).expect("the object");
        assert_eq!(pointed.thing, PointedThing::Object(4));
        assert_eq!(pointed.boxes[0].min.x, 2.5);
        // pointed through, the node behind is what is left
        assert_eq!(
            thing(Pointable::Not).expect("the node").thing,
            PointedThing::Node {
                under: behind,
                above: V3s16 { x: 3, ..behind },
            }
        );
        assert_eq!(thing(Pointable::Blocking), None);
    }

    #[test]
    fn the_keys_held_are_reported() {
        let mut s = ready();
        feed(&mut s, &move_player(0.0, 0.0, 0.0));
        s.handle_timeout(ms(0));
        let first = drain(&mut s);
        let sent: Vec<u32> = first
            .iter()
            .filter(|o| command_of(o) == 0x23)
            .map(keys_report)
            .collect();
        assert_eq!(sent, [0], "none held");

        s.set_held_keys(Keys {
            sneak: true,
            jump: true,
            ..Keys::default()
        });
        assert!(s.held_keys().sneak);
        s.handle_timeout(secs(1));
        let sent: Vec<u32> = drain(&mut s)
            .iter()
            .filter(|o| command_of(o) == 0x23)
            .map(keys_report)
            .collect();
        // jump is bit 4, sneak bit 6
        assert_eq!(sent, [0b101_0000], "reported at once");
    }

    #[test]
    fn walking_holds_the_keys_for_its_direction_as_the_player_looks() {
        let keys = |heading: f32, yaw: f32| {
            let k = Keys::for_walk(&WalkInput::new(heading, 1.0), yaw);
            (k.up, k.down, k.left, k.right)
        };
        assert_eq!(keys(0.0, 0.0), (true, false, false, false));
        assert_eq!(keys(180.0, 0.0), (false, true, false, false));
        // 90 is toward -x: to the left of a player looking toward +z
        assert_eq!(keys(90.0, 0.0), (false, false, true, false));
        assert_eq!(keys(270.0, 0.0), (false, false, false, true));
        assert_eq!(keys(45.0, 0.0), (true, false, true, false));
        // relative to the look
        assert_eq!(keys(90.0, 90.0), (true, false, false, false));
        assert_eq!(keys(0.0, 270.0), (false, false, true, false));
        // standing still holds none
        let still = Keys::for_walk(&WalkInput::new(0.0, 0.0), 0.0);
        assert_eq!(still, Keys::default());
        // and the others come from the input
        let input = WalkInput::new(0.0, 0.0).with_sneak(true).with_jump(true);
        let k = Keys::for_walk(&input, 0.0);
        assert!(k.sneak && k.jump && !k.aux1);
        let all = Keys {
            up: true,
            down: true,
            left: true,
            right: true,
            jump: true,
            aux1: true,
            sneak: true,
            dig: true,
            place: true,
            zoom: true,
        };
        assert_eq!(all.bits(), 0b11_1111_1111);
    }

    #[test]
    fn changes_are_reported_no_faster_than_the_interval() {
        let mut s = ready();
        feed(&mut s, &move_player(0.0, 0.0, 0.0));
        s.handle_timeout(ms(1000));
        assert_eq!(reports(&mut s).len(), 1);
        // a burst of changes inside one interval becomes one report
        s.set_position(V3f {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        });
        s.set_position(V3f {
            x: 2.0,
            y: 0.0,
            z: 0.0,
        });
        s.set_look(10.0, 20.0);
        s.handle_timeout(ms(1050));
        assert!(reports(&mut s).is_empty(), "the interval has not passed");
        s.handle_timeout(ms(1095));
        let sent = reports(&mut s);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0.x, 2.0, "the latest state");
        assert_eq!((s.player().pitch(), s.player().yaw()), (10.0, 20.0));
    }

    #[test]
    fn the_view_range_can_change_and_is_zero_without_the_map() {
        let mut s = ready_with(|c| c.view_range = 2);
        feed(&mut s, &move_player(0.0, 0.0, 0.0));
        s.set_view_range(9);
        s.handle_timeout(secs(10));
        assert_eq!(reports(&mut s)[0].1, 9);

        let s = ready_with(|c| {
            c.view_range = 7;
            c.track_map = false;
        });
        assert_eq!(s.player().view_range(), 0);
    }

    #[test]
    fn nothing_is_sent_before_the_join_is_complete() {
        let mut s = joining();
        feed(&mut s, &move_player(1.0, 2.0, 3.0));
        s.set_look(1.0, 2.0);
        assert_eq!(s.next_timeout().map(|t| t <= secs(40)), Some(true));
        s.handle_timeout(secs(1));
        assert!(reports(&mut s).is_empty());
    }

    #[test]
    fn relative_moves_health_breath_and_privileges_update_the_player() {
        let mut s = ready();
        feed(&mut s, &move_player(10.0, 10.0, 10.0));
        feed(
            &mut s,
            &ToClient::MovePlayerRel {
                delta: V3f {
                    x: 5.0,
                    y: -10.0,
                    z: 0.0,
                },
            }
            .encode()
            .unwrap(),
        );
        assert_eq!(
            s.player().position(),
            Some(V3f {
                x: 1.5,
                y: 0.0,
                z: 1.0
            })
        );
        events(&mut s);
        feed(
            &mut s,
            &ToClient::Hp {
                hp: 17,
                damage_effect: false,
            }
            .encode()
            .unwrap(),
        );
        feed(&mut s, &ToClient::Breath(9).encode().unwrap());
        feed(
            &mut s,
            &ToClient::Privileges(vec!["shout".into(), "interact".into()])
                .encode()
                .unwrap(),
        );
        assert_eq!(
            events(&mut s),
            vec![
                Event::HealthChanged {
                    hp: 17,
                    damage_effect: false
                },
                Event::BreathChanged { breath: 9 },
                Event::PrivilegesChanged,
            ]
        );
        assert_eq!((s.player().hp(), s.player().breath()), (Some(17), Some(9)));
        assert!(s.player().has_privilege("shout") && !s.player().has_privilege("fly"));
    }

    fn object_init(
        name: &str,
        is_player: bool,
        id: u16,
        x: f32,
    ) -> ferris_luanti_proto::message::AddedObject {
        use ferris_luanti_proto::object::ObjectInit;
        ferris_luanti_proto::message::AddedObject {
            id,
            kind: 101,
            init: ObjectInit {
                name: name.into(),
                is_player,
                id,
                position: V3f { x, y: 20.0, z: 0.0 },
                rotation: V3f::default(),
                hp: 20,
                messages: vec![],
            }
            .encode()
            .unwrap(),
        }
    }

    fn move_object(id: u16, x: f32) -> ferris_luanti_proto::message::ObjectMessage {
        use ferris_luanti_proto::object::{ObjectCommand, PositionUpdate};
        let v = |x| V3f { x, y: 0.0, z: 0.0 };
        ferris_luanti_proto::message::ObjectMessage {
            id,
            data: ObjectCommand::UpdatePosition(PositionUpdate {
                position: v(x),
                velocity: v(10.0),
                acceleration: v(0.0),
                rotation: v(0.0),
                interpolate: true,
                is_end: false,
                update_interval: 0.1,
            })
            .encode(),
        }
    }

    #[test]
    fn objects_are_added_moved_and_removed() {
        let mut s = ready();
        events(&mut s);
        feed(
            &mut s,
            &ToClient::ActiveObjectRemoveAdd {
                removed: vec![99], // never announced: nothing to report
                added: vec![
                    object_init("alice", true, 3, 50.0),
                    object_init("__builtin:item", false, 4, 0.0),
                ],
            }
            .encode()
            .unwrap(),
        );
        assert_eq!(
            events(&mut s),
            vec![Event::ObjectAdded { id: 3 }, Event::ObjectAdded { id: 4 }]
        );
        let alice = s.world().player_object("alice").unwrap();
        // 50 wire units are 5 nodes
        assert_eq!((alice.id, alice.position.x, alice.hp), (3, 5.0, 20));
        assert!(!s.world().object(4).unwrap().is_player);
        assert_eq!(s.world().objects().count(), 2);

        feed(
            &mut s,
            &ToClient::ActiveObjectMessages(vec![
                move_object(3, 100.0),
                move_object(77, 1.0), // unknown object: ignored
            ])
            .encode()
            .unwrap(),
        );
        assert_eq!(events(&mut s), vec![Event::ObjectMoved { id: 3 }]);
        let alice = s.world().object(3).unwrap();
        assert_eq!((alice.position.x, alice.velocity.x), (10.0, 1.0));

        feed(
            &mut s,
            &ToClient::ActiveObjectRemoveAdd {
                removed: vec![3],
                added: vec![],
            }
            .encode()
            .unwrap(),
        );
        assert_eq!(events(&mut s), vec![Event::ObjectRemoved { id: 3 }]);
        assert!(s.world().object(3).is_none());
    }

    #[test]
    fn a_reused_id_replaces_nothing_until_the_old_object_is_removed() {
        let mut s = ready();
        feed(
            &mut s,
            &ToClient::ActiveObjectRemoveAdd {
                removed: vec![],
                added: vec![object_init("a", false, 1, 0.0)],
            }
            .encode()
            .unwrap(),
        );
        events(&mut s);
        // a duplicate id is refused, as in Luanti
        feed(
            &mut s,
            &ToClient::ActiveObjectRemoveAdd {
                removed: vec![],
                added: vec![object_init("b", false, 1, 0.0)],
            }
            .encode()
            .unwrap(),
        );
        assert!(events(&mut s).is_empty());
        assert_eq!(s.world().object(1).unwrap().name, "a");
        // removal first, then the add, in one message
        feed(
            &mut s,
            &ToClient::ActiveObjectRemoveAdd {
                removed: vec![1],
                added: vec![object_init("b", false, 1, 0.0)],
            }
            .encode()
            .unwrap(),
        );
        assert_eq!(s.world().object(1).unwrap().name, "b");
    }

    #[test]
    fn an_object_with_unreadable_init_data_is_still_kept() {
        let mut s = ready();
        events(&mut s);
        feed(
            &mut s,
            &ToClient::ActiveObjectRemoveAdd {
                removed: vec![],
                added: vec![ferris_luanti_proto::message::AddedObject {
                    id: 8,
                    kind: 101,
                    init: vec![1, 0, 5], // cut short
                }],
            }
            .encode()
            .unwrap(),
        );
        assert_eq!(events(&mut s), vec![Event::ObjectAdded { id: 8 }]);
        assert!(s.world().object(8).is_some());
        // and a cut-short position update is ignored
        feed(
            &mut s,
            &ToClient::ActiveObjectMessages(vec![ferris_luanti_proto::message::ObjectMessage {
                id: 8,
                data: vec![1, 0, 0],
            }])
            .encode()
            .unwrap(),
        );
        assert!(events(&mut s).is_empty());
    }

    #[test]
    fn the_player_list_adds_and_removes_names() {
        use ferris_luanti_proto::message::PlayerListKind::{Add, Init, Remove};
        let mut s = ready();
        events(&mut s);
        for (kind, names) in [
            (Init, vec!["alice", "bob"]),
            (Add, vec!["carol"]),
            (Remove, vec!["bob", "nobody"]),
        ] {
            feed(
                &mut s,
                &ToClient::UpdatePlayerList {
                    kind,
                    names: names.into_iter().map(String::from).collect(),
                }
                .encode()
                .unwrap(),
            );
        }
        assert_eq!(events(&mut s), vec![Event::PlayerListChanged; 3]);
        let names: Vec<_> = s.world().players().iter().map(String::as_str).collect();
        assert_eq!(names, ["alice", "carol"]);
    }

    #[test]
    fn without_track_map_objects_and_players_are_not_kept() {
        let mut s = ready_with(|c| c.track_map = false);
        events(&mut s);
        feed(
            &mut s,
            &ToClient::ActiveObjectRemoveAdd {
                removed: vec![],
                added: vec![object_init("a", true, 1, 0.0)],
            }
            .encode()
            .unwrap(),
        );
        feed(
            &mut s,
            &ToClient::UpdatePlayerList {
                kind: PlayerListKind::Add,
                names: vec!["a".into()],
            }
            .encode()
            .unwrap(),
        );
        assert!(events(&mut s).is_empty());
        assert_eq!(s.world().objects().count(), 0);
        assert!(s.world().players().is_empty());
    }

    /// The payloads of everything the session wants sent, as raw bytes.
    fn sent_payloads(s: &mut Session<FakeAuth>) -> Vec<Vec<u8>> {
        drain(s).into_iter().map(|o| o.payload).collect()
    }

    #[test]
    fn interactions_carry_the_selected_slot_and_the_players_state() {
        let mut s = ready();
        feed(&mut s, &with_hotbar());
        feed(&mut s, &move_player(10.0, 20.0, 30.0));
        sent_payloads(&mut s);
        s.set_wield_index(2).unwrap();
        let under = V3s16 { x: 1, y: 2, z: 3 };
        let above = V3s16 { x: 1, y: 3, z: 3 };
        s.start_digging(under, above).unwrap();
        s.place(under, above).unwrap();
        s.punch(9).unwrap();
        s.activate().unwrap();
        let sent = sent_payloads(&mut s);
        assert_eq!(sent[0], [0x00, 0x37, 0, 2]);
        let interact = |i: usize| {
            let mut r = ferris_luanti_proto::wire::Reader::new(&sent[i]);
            assert_eq!(r.u16().unwrap(), 0x39);
            let action = r.u8().unwrap();
            let item = r.u16().unwrap();
            let pointed = PointedThing::decode(r.long_string().unwrap()).unwrap();
            // the position follows: 10 wire units are 1 node, and it is sent
            // as hundredths of wire units
            let x = r.i32().unwrap();
            (action, item, pointed, x)
        };
        assert_eq!(
            interact(1),
            (0, 2, PointedThing::Node { under, above }, 1000)
        );
        assert_eq!(interact(2).0, 3);
        assert_eq!(interact(3), (0, 2, PointedThing::Object(9), 1000));
        assert_eq!(interact(4).2, PointedThing::Nothing);
        assert_eq!(interact(4).0, 5);
        assert_eq!(s.player().wield_index(), 2);

        // a right click on an object is a placement pointed at it
        s.interact_object(9).unwrap();
        let sent = sent_payloads(&mut s);
        let mut r = ferris_luanti_proto::wire::Reader::new(&sent[0]);
        assert_eq!(r.u16().unwrap(), 0x39);
        assert_eq!(r.u8().unwrap(), 3);
        assert_eq!(r.u16().unwrap(), 2);
        assert_eq!(
            PointedThing::decode(r.long_string().unwrap()).unwrap(),
            PointedThing::Object(9)
        );
    }

    #[test]
    fn interactions_wait_for_the_join_and_for_a_position() {
        let mut s = joining();
        assert_eq!(s.activate(), Err(InteractError::NotJoined));
        assert_eq!(s.set_wield_index(1), Err(InteractError::NotJoined));
        let mut s = ready();
        // joined, but the server has not placed the player: sending the
        // origin would move the player there
        assert_eq!(s.player().position(), None);
        assert_eq!(s.activate(), Err(InteractError::NoPosition));
    }

    /// An inventory with a `main` list of eight empty slots.
    fn with_hotbar() -> Vec<u8> {
        let mut text = String::from(
            "List main 8
Width 8
",
        );
        text.push_str(
            &"Empty
"
            .repeat(8),
        );
        text.push_str(
            "EndInventoryList
EndInventory
",
        );
        ToClient::Inventory {
            data: text.into_bytes(),
            skip_wield_anim: false,
        }
        .encode()
        .unwrap()
    }

    fn inventory_message(text: &[u8]) -> Vec<u8> {
        ToClient::Inventory {
            data: text.to_vec(),
            skip_wield_anim: false,
        }
        .encode()
        .unwrap()
    }

    #[test]
    fn the_inventory_is_kept_and_the_wielded_item_is_read_from_it() {
        let mut s = ready();
        events(&mut s);
        assert_eq!(s.wielded_item(), None);
        feed(
            &mut s,
            &inventory_message(
                b"List main 3
Width 3
Item default:dirt 5
Item default:stick 2
Empty
EndInventoryList
EndInventory
",
            ),
        );
        assert_eq!(
            events(&mut s),
            vec![Event::InventoryChanged {
                skip_wield_anim: false
            }]
        );
        assert_eq!(s.wielded_item().unwrap().name, "default:dirt");
        s.set_wield_index(1).unwrap();
        assert_eq!(s.wielded_item().unwrap().count, 2);
        s.set_wield_index(2).unwrap();
        assert!(s.wielded_item().unwrap().is_empty());
        // the list has three slots, so a fourth is no hotbar slot
        assert_eq!(s.hotbar_size(), 3);
        assert_eq!(s.set_wield_index(3), Err(InteractError::NoSuchSlot));
        assert_eq!(s.set_wield_index(9), Err(InteractError::NoSuchSlot));
        assert!(s.wielded_item().unwrap().is_empty());
    }

    #[test]
    fn the_hotbar_is_as_big_as_the_server_says_and_the_list_allows() {
        let mut s = ready();
        events(&mut s);
        // nothing to select before the main list: the server would ignore it
        assert_eq!(s.hotbar_size(), 0);
        assert_eq!(s.set_wield_index(0), Err(InteractError::NoSuchSlot));
        feed(&mut s, &with_hotbar());
        assert_eq!(s.player().hotbar_itemcount(), 8);
        assert_eq!(s.hotbar_size(), 8);
        s.set_wield_index(7).unwrap();
        assert_eq!(s.set_wield_index(8), Err(InteractError::NoSuchSlot));
        assert_eq!(
            s.player().wield_index(),
            7,
            "a refused slot changes nothing"
        );
        // the server shrinks it (param 1, a big-endian s32 of 4 bytes)
        events(&mut s);
        let set = |value: Vec<u8>| ToClient::HudSetParam { param: 1, value }.encode().unwrap();
        feed(&mut s, &set(vec![0, 0, 0, 3]));
        assert_eq!(events(&mut s), vec![Event::HotbarSizeChanged { slots: 3 }]);
        assert_eq!(s.hotbar_size(), 3);
        assert_eq!(s.set_wield_index(3), Err(InteractError::NoSuchSlot));
        s.set_wield_index(2).unwrap();
        // nonsense is ignored: 0, too many, the wrong length, another param
        for bad in [
            vec![0, 0, 0, 0],
            vec![0, 0, 0, 33],
            vec![0, 0, 3],
            vec![255, 255, 255, 255],
        ] {
            feed(&mut s, &set(bad));
        }
        feed(
            &mut s,
            &ToClient::HudSetParam {
                param: 2,
                value: vec![0, 0, 0, 5],
            }
            .encode()
            .unwrap(),
        );
        assert_eq!(events(&mut s), vec![]);
        assert_eq!(s.hotbar_size(), 3);
        // and a larger hotbar than the list has is still the list's size
        feed(&mut s, &set(vec![0, 0, 0, 32]));
        assert_eq!(s.hotbar_size(), 8);
    }

    #[test]
    fn the_servers_hud_is_kept() {
        use ferris_luanti_proto::hud::{HUD_FLAG_CROSSHAIR, HudChange, HudElement, HudKind};
        let mut s = ready();
        events(&mut s);
        let element = HudElement {
            kind: HudKind::Statbar,
            text: "heart.png".into(),
            number: 20,
            ..HudElement::default()
        };
        for message in [
            ToClient::HudAdd { id: 1, element },
            ToClient::HudChange {
                id: 1,
                change: HudChange::Number(14),
            },
            ToClient::HudSetFlags {
                flags: 0,
                mask: HUD_FLAG_CROSSHAIR,
            },
            ToClient::HudSetParam {
                param: 2,
                value: b"slots.png".to_vec(),
            },
        ] {
            feed(&mut s, &message.encode().unwrap());
        }
        let hud = s.hud();
        assert_eq!(hud.elements()[&1].number, 14);
        assert!(!hud.shows(HUD_FLAG_CROSSHAIR));
        assert_eq!(hud.hotbar_image(), "slots.png");
        feed(&mut s, &ToClient::HudRemove { id: 1 }.encode().unwrap());
        assert!(s.hud().elements().is_empty());
        let said = ToClient::ChatMessage {
            kind: ChatKind::Raw,
            sender: String::new(),
            message: "<ada> hi".into(),
            timestamp: 0,
        };
        feed(&mut s, &said.encode().unwrap());
        // `feed` stamps what it gives with some early time
        assert_eq!(
            s.hud().chat(Duration::ZERO).collect::<Vec<_>>(),
            ["<ada> hi"]
        );
    }

    #[test]
    fn the_camera_is_at_the_eyes_moved_by_the_servers_offsets() {
        let mut s = ready();
        assert_eq!(s.camera_position(false), None);
        let v = |x, y, z| V3f { x, y, z };
        let placed = ToClient::MovePlayer {
            position: v(100.0, 20.0, 30.0),
            pitch: 0.0,
            yaw: 90.0,
        };
        feed(&mut s, &placed.encode().unwrap());
        let close = |a: Option<V3f>, b: V3f| {
            let a = a.unwrap();
            (a.x - b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4 && (a.z - b.z).abs() < 1e-4
        };
        // the feet are at 10, 2, 3 nodes
        let eyes = v(10.0, 2.0 + s.eye_height(), 3.0);
        assert!(close(s.camera_position(false), eyes));
        let moved = ToClient::EyeOffset {
            first: v(10.0, 5.0, 0.0),
            third: v(0.0, 0.0, 20.0),
            third_front: v(0.0, 0.0, 0.0),
        };
        feed(&mut s, &moved.encode().unwrap());
        // facing 90 degrees, to the right is +z and ahead is -x
        let first = v(eyes.x, eyes.y + 0.5, eyes.z + 1.0);
        assert!(close(s.camera_position(false), first), "{first:?}");
        let third = v(eyes.x - 2.0, eyes.y, eyes.z);
        assert!(close(s.camera_position(true), third), "{third:?}");
    }

    #[test]
    fn detached_inventories_are_kept_updated_and_removed() {
        let mut s = ready();
        events(&mut s);
        let send = |name: &str, data: Option<&[u8]>| {
            ToClient::DetachedInventory {
                name: name.into(),
                data: data.map(<[u8]>::to_vec),
            }
            .encode()
            .unwrap()
        };
        assert!(s.detached_inventory("trash").is_none());
        feed(
            &mut s,
            &send(
                "trash",
                Some(
                    b"List main 2
Width 0
Item default:dirt 3
Empty
EndInventoryList
EndInventory
",
                ),
            ),
        );
        assert_eq!(
            events(&mut s),
            vec![Event::DetachedInventoryChanged {
                name: "trash".into()
            }]
        );
        let trash = s.detached_inventory("trash").unwrap();
        assert_eq!(trash.item("main", 0).unwrap().name, "default:dirt");
        assert_eq!(s.detached_inventory_names().collect::<Vec<_>>(), ["trash"]);
        // a bad update changes nothing, and is no event
        feed(
            &mut s,
            &send(
                "trash",
                Some(
                    b"List main nonsense
",
                ),
            ),
        );
        assert_eq!(events(&mut s), vec![]);
        assert_eq!(
            s.detached_inventory("trash")
                .unwrap()
                .item("main", 0)
                .unwrap()
                .count,
            3
        );
        // by location, as a form names it
        let at = |l: &InventoryLocation| s.inventory_at(l).and_then(|i| i.list("main")).is_some();
        assert!(at(&InventoryLocation::Detached("trash".into())));
        assert!(!at(&InventoryLocation::Detached("other".into())));
        assert!(!at(&InventoryLocation::CurrentPlayer));
        assert!(!at(&InventoryLocation::Player("someone".into())));
        assert!(!at(&InventoryLocation::NodeMeta(V3s16 {
            x: 1,
            y: 2,
            z: 3
        })));
        // the player's own inventory is a different thing
        assert!(s.inventory().list("main").is_none());
        feed(&mut s, &send("trash", None));
        assert_eq!(
            events(&mut s),
            vec![Event::DetachedInventoryChanged {
                name: "trash".into()
            }]
        );
        assert!(s.detached_inventory("trash").is_none());
    }

    #[test]
    fn a_malformed_inventory_is_an_error_and_changes_nothing() {
        let mut s = ready();
        feed(
            &mut s,
            &inventory_message(
                b"List main 1
Item a:b 1
EndInventoryList
EndInventory
",
            ),
        );
        let payload = inventory_message(
            b"List main 1
Item a:b",
        );
        assert!(matches!(
            s.handle_payload(&payload, Duration::ZERO),
            Err(SessionError::Wire(_))
        ));
        assert_eq!(s.inventory().item("main", 0).unwrap().name, "a:b");
    }

    #[test]
    fn inventory_actions_are_sent_as_text() {
        let mut s = ready();
        sent_payloads(&mut s);
        s.move_items(0, "main", 1, "main", 0).unwrap();
        s.drop_items(1, "main", 0).unwrap();
        s.craft(0).unwrap();
        let sent = sent_payloads(&mut s);
        let text = |i: usize| {
            (
                sent[i][..2].to_vec(),
                String::from_utf8_lossy(&sent[i][2..]).into_owned(),
            )
        };
        assert_eq!(
            text(0),
            (
                vec![0x00, 0x31],
                "Move 0 current_player main 1 current_player main 0".into()
            )
        );
        assert_eq!(text(1).1, "Drop 1 current_player main 0");
        assert_eq!(text(2).1, "Craft 0 current_player");
        assert_eq!(
            s.drop_items(1, "bad name", 0),
            Err(InteractError::BadAction)
        );
        assert_eq!(joining().craft(1), Err(InteractError::NotJoined));
    }

    /// A joined session with the player at the origin and a block of
    /// undefined nodes around it. Undefined nodes are the built-in
    /// `unknown`, which is in group `dig_immediate` 2: half a second by hand.
    fn digger() -> Session<FakeAuth> {
        let mut s = ready();
        feed(&mut s, &move_player(0.0, 0.0, 0.0));
        feed(
            &mut s,
            &block_message(v(0, 0, 0), ferris_luanti_proto::content::CONTENT_UNKNOWN),
        );
        drain(&mut s);
        events(&mut s);
        s
    }

    #[test]
    fn dig_params_follow_the_servers_rules_for_the_hand() {
        let s = digger();
        let p = s.dig_params(v(1, 0, 0)).unwrap();
        assert_eq!((p.diggable, p.time, p.wear), (true, 0.5, 0));
        assert_eq!(s.dig_params(v(40, 0, 0)), Err(DigError::UnknownNode));
        // no tool at all: the default reach
        assert_eq!(s.reach(), Ok(4.0));
    }

    #[test]
    fn reach_is_measured_from_the_eyes_with_the_servers_slack() {
        let s = digger();
        // eyes at y = 1.625: a node 6 away on the ground is sqrt(36 + 2.64)
        let d = s.distance_to_node(v(6, 0, 0)).unwrap();
        assert!((d - 6.216).abs() < 0.01, "{d}");
        assert_eq!(s.in_reach(v(6, 0, 0)), Ok(Some(true)));
        assert_eq!(s.in_reach(v(7, 0, 0)), Ok(Some(false)));
        // nothing is known before the server places the player
        assert_eq!(ready().in_reach(v(0, 0, 0)), Ok(None));
    }

    #[test]
    fn a_dig_starts_now_and_finishes_when_its_time_is_up() {
        let mut s = digger();
        let params = s.dig(v(2, 0, 0), secs(10)).unwrap();
        assert_eq!(params.time, 0.5);
        let first = drain(&mut s);
        assert_eq!(first.len(), 1);
        assert_eq!(command_of(&first[0]), 0x39);
        // the action is START_DIGGING, aimed from the side the player is on
        let mut r = ferris_luanti_proto::wire::Reader::new(&first[0].payload[2..]);
        assert_eq!((r.u8().unwrap(), r.u16().unwrap()), (0, 0));
        assert_eq!(
            PointedThing::decode(r.long_string().unwrap()),
            Ok(PointedThing::Node {
                under: v(2, 0, 0),
                above: v(1, 0, 0)
            })
        );
        // not before the dig time (0.5 s) is up
        s.handle_timeout(secs(10) + ms(400));
        assert!(drain(&mut s).iter().all(|o| command_of(o) != 0x39));
        let at = secs(10) + ms(560);
        assert!(s.next_timeout().unwrap() <= at);
        s.handle_timeout(at);
        let sent = drain(&mut s);
        let finish: Vec<_> = sent.iter().filter(|o| command_of(o) == 0x39).collect();
        assert_eq!(finish.len(), 1);
        assert_eq!(finish[0].payload[2], 2, "DIGGING_COMPLETED");
        assert_eq!(
            events(&mut s),
            vec![Event::DigFinishSent { pos: v(2, 0, 0) }]
        );
        // and only once
        s.handle_timeout(at + secs(5));
        assert!(drain(&mut s).iter().all(|o| command_of(o) != 0x39));
    }

    #[test]
    fn a_dig_that_is_stopped_is_never_completed() {
        type Stop = fn(&mut Session<FakeAuth>) -> Result<(), InteractError>;
        let ways: [Stop; 2] = [
            |s| s.stop_digging(),
            |s| s.interact(InteractAction::StopDigging, PointedThing::Nothing),
        ];
        for stop in ways {
            let mut s = digger();
            s.dig(v(2, 0, 0), secs(10)).unwrap();
            drain(&mut s);
            stop(&mut s).unwrap();
            let sent = drain(&mut s);
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0].payload[2], 1, "STOP_DIGGING");
            s.handle_timeout(secs(20));
            assert!(drain(&mut s).iter().all(|o| command_of(o) != 0x39));
            assert_eq!(events(&mut s), vec![]);
        }
    }

    #[test]
    fn a_dig_that_would_be_refused_is_not_sent() {
        let mut s = digger();
        assert_eq!(s.dig(v(12, 0, 0), secs(1)), Err(DigError::OutOfReach));
        assert_eq!(s.dig(v(0, 0, 90), secs(1)), Err(DigError::UnknownNode));
        assert!(drain(&mut s).is_empty());
        assert_eq!(joining().dig(v(0, 0, 0), secs(1)), Err(DigError::NotJoined));
    }

    #[test]
    fn stopping_or_restarting_cancels_the_pending_finish() {
        let mut s = digger();
        s.dig(v(2, 0, 0), secs(1)).unwrap();
        s.stop_digging().unwrap();
        drain(&mut s);
        s.handle_timeout(secs(60));
        assert!(drain(&mut s).iter().all(|o| command_of(o) != 0x39));
        assert!(events(&mut s).is_empty());
    }

    /// A ready session that may interact, with a node of its own form at
    /// `(1, 2, 3)`.
    fn by_a_furnace() -> Session<FakeAuth> {
        let mut s = ready();
        feed(&mut s, &move_player(10.0, 20.0, 30.0));
        let privileges = ToClient::Privileges(vec!["interact".into()]);
        feed(&mut s, &privileges.encode().unwrap());
        let mut block = MapBlock::filled(Node::new(5));
        let mut meta = ferris_luanti_proto::nodemeta::NodeMetadata::default();
        meta.fields.insert("formspec".into(), b"size[8,9]".to_vec());
        block.set_metadata(v(1, 2, 3), meta);
        let data = ToClient::BlockData {
            pos: v(0, 0, 0),
            data: block.encode_network(),
        };
        feed(&mut s, &data.encode().unwrap());
        s
    }

    fn show(s: &mut Session<FakeAuth>, formname: &str, formspec: &str) {
        let message = ToClient::ShowFormspec {
            formname: formname.into(),
            formspec: formspec.into(),
        };
        feed(s, &message.encode().unwrap());
    }

    fn server_form(formname: &str) -> Option<ShownForm> {
        Some(ShownForm::Server {
            formname: formname.into(),
            formspec: "size[1,1]".into(),
        })
    }

    fn quit() -> Submission {
        Submission {
            fields: [("quit".to_string(), "true".to_string())].into(),
        }
    }

    #[test]
    fn a_form_the_server_shows_is_shown_until_it_closes_it() {
        let mut s = ready();
        assert_eq!(s.shown_form(), None);
        show(&mut s, "chest", "size[1,1]");
        assert_eq!(s.shown_form(), server_form("chest").as_ref());
        // closing another form leaves it
        show(&mut s, "other", "");
        assert_eq!(s.shown_form(), server_form("chest").as_ref());
        show(&mut s, "chest", "");
        assert_eq!(s.shown_form(), None);
        // an empty name closes whatever there is
        show(&mut s, "chest", "size[1,1]");
        show(&mut s, "", "");
        assert_eq!(s.shown_form(), None);
    }

    #[test]
    fn an_answer_that_quits_closes_the_form() {
        let mut s = ready();
        show(&mut s, "chest", "size[1,1]");
        s.send_form_fields("chest", &Submission::default()).unwrap();
        s.send_form_fields("other", &quit()).unwrap();
        assert_eq!(s.shown_form(), server_form("chest").as_ref());
        s.send_form_fields("chest", &quit()).unwrap();
        assert_eq!(s.shown_form(), None);
    }

    #[test]
    fn right_clicking_a_node_with_its_own_form_shows_it() {
        let mut s = by_a_furnace();
        // a node with none shows nothing
        s.place(v(0, 0, 0), v(0, 1, 0)).unwrap();
        assert_eq!(s.shown_form(), None);
        s.place(v(1, 2, 3), v(1, 3, 3)).unwrap();
        let furnace = Some(ShownForm::Node { pos: v(1, 2, 3) });
        assert_eq!(s.shown_form(), furnace.as_ref());
        s.send_node_fields(v(1, 2, 3), "", &quit()).unwrap();
        assert_eq!(s.shown_form(), None);
    }

    #[test]
    fn a_nodes_form_goes_with_the_node() {
        let mut s = by_a_furnace();
        s.place(v(1, 2, 3), v(1, 3, 3)).unwrap();
        let removed = ToClient::RemoveNode { pos: v(1, 2, 3) };
        feed(&mut s, &removed.encode().unwrap());
        assert_eq!(s.shown_form(), None);
    }

    #[test]
    fn dying_leaves_only_the_death_screen() {
        let mut s = ready();
        show(&mut s, "chest", "size[1,1]");
        let dead = ToClient::Hp {
            hp: 0,
            damage_effect: false,
        };
        feed(&mut s, &dead.encode().unwrap());
        assert_eq!(s.shown_form(), None);
        show(&mut s, DEATH_FORMNAME, "size[1,1]");
        feed(&mut s, &dead.encode().unwrap());
        assert_eq!(s.shown_form(), server_form(DEATH_FORMNAME).as_ref());
    }

    fn meta_with(text: &str) -> ferris_luanti_proto::nodemeta::NodeMetadata {
        let mut m = ferris_luanti_proto::nodemeta::NodeMetadata::default();
        m.fields.insert("text".into(), text.as_bytes().to_vec());
        m
    }

    #[test]
    fn a_resent_block_reports_every_node_whose_metadata_differs() {
        let mut s = ready();
        let send = |s: &mut Session<FakeAuth>, block: &MapBlock| {
            feed(
                s,
                &ToClient::BlockData {
                    pos: v(0, 0, 0),
                    data: block.encode_network(),
                }
                .encode()
                .unwrap(),
            )
        };
        let (gains, changes, loses, keeps) = (v(1, 0, 0), v(2, 0, 0), v(3, 0, 0), v(4, 0, 0));
        let mut block = MapBlock::filled(Node::new(5));
        block.set_metadata(changes, meta_with("before"));
        block.set_metadata(loses, meta_with("going"));
        block.set_metadata(keeps, meta_with("same"));
        send(&mut s, &block);
        assert_eq!(
            events(&mut s),
            vec![Event::BlockReceived { pos: v(0, 0, 0) }]
        );
        block.set_metadata(gains, meta_with("new"));
        block.set_metadata(changes, meta_with("after"));
        block.remove_metadata(loses);
        // a changed node too: its event comes before the metadata ones
        block.set_node(gains, Node::new(9));
        send(&mut s, &block);
        assert_eq!(
            events(&mut s),
            vec![
                Event::BlockReceived { pos: v(0, 0, 0) },
                Event::NodeChanged {
                    pos: gains,
                    node: Node::new(9)
                },
                Event::NodeMetadataChanged { pos: gains },
                Event::NodeMetadataChanged { pos: changes },
                Event::NodeMetadataChanged { pos: loses },
            ]
        );
        assert_eq!(
            s.world().metadata(changes).unwrap().text("text").unwrap(),
            "after"
        );
        assert!(s.world().metadata(loses).is_none());
    }

    #[test]
    fn node_metadata_is_stored_in_the_block_and_follows_the_node() {
        let mut s = ready();
        feed(&mut s, &block_message(v(0, 0, 0), 5));
        events(&mut s);
        let at = v(3, 4, 5);
        feed(
            &mut s,
            &ToClient::NodeMetaChanged(vec![
                (at, meta_with("hello")),
                (v(100, 0, 0), meta_with("not loaded")),
            ])
            .encode()
            .unwrap(),
        );
        assert_eq!(events(&mut s), vec![Event::NodeMetadataChanged { pos: at }]);
        assert_eq!(
            s.world().metadata(at).unwrap().text("text").unwrap(),
            "hello"
        );
        assert!(s.world().metadata(v(100, 0, 0)).is_none());
        // a changed node keeps its metadata only if the server says so
        let node = Node::new(6);
        feed(
            &mut s,
            &ToClient::AddNode {
                pos: at,
                node,
                keep_metadata: true,
            }
            .encode()
            .unwrap(),
        );
        assert!(s.world().metadata(at).is_some());
        feed(
            &mut s,
            &ToClient::AddNode {
                pos: at,
                node,
                keep_metadata: false,
            }
            .encode()
            .unwrap(),
        );
        assert!(s.world().metadata(at).is_none());
        // removing a node removes its metadata too
        feed(
            &mut s,
            &ToClient::NodeMetaChanged(vec![(at, meta_with("again"))])
                .encode()
                .unwrap(),
        );
        feed(&mut s, &ToClient::RemoveNode { pos: at }.encode().unwrap());
        assert!(s.world().metadata(at).is_none());
    }

    #[test]
    fn metadata_in_a_block_is_available_with_the_block() {
        let mut s = ready();
        let mut block = MapBlock::filled(Node::new(5));
        block.set_metadata(v(1, 2, 3), meta_with("in the block"));
        feed(
            &mut s,
            &ToClient::BlockData {
                pos: v(-1, 0, 0),
                data: block.encode_network(),
            }
            .encode()
            .unwrap(),
        );
        assert_eq!(
            s.world()
                .metadata(v(-15, 2, 3))
                .unwrap()
                .text("text")
                .unwrap(),
            "in the block"
        );
    }

    /// The blocks named in every `DeletedBlocks` the session wants sent.
    fn deleted(s: &mut Session<FakeAuth>) -> Vec<V3s16> {
        drain(s)
            .iter()
            .filter(|o| command_of(o) == 0x25)
            .flat_map(|o| {
                assert_eq!((o.channel, o.reliable), (2, true));
                let mut r = ferris_luanti_proto::wire::Reader::new(&o.payload[2..]);
                let count = r.u8().unwrap();
                (0..count).map(|_| r.v3s16().unwrap()).collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    fn blocks_the_player_walks_away_from_are_forgotten_and_the_server_told() {
        // range 1 + the block the server adds + margin 1: three blocks
        let mut s = ready_with(|c| {
            c.view_range = 1;
            c.block_margin = Some(1);
        });
        for x in [0, 3, 4, -4, 20] {
            feed(&mut s, &block_message(v(x, 0, 0), 5));
        }
        drain(&mut s);
        events(&mut s);
        feed(&mut s, &move_player(0.0, 0.0, 0.0));
        let mut gone = deleted(&mut s);
        gone.sort_by_key(|p| p.x);
        assert_eq!(gone, vec![v(-4, 0, 0), v(4, 0, 0), v(20, 0, 0)]);
        let mut seen = events(&mut s);
        assert!(matches!(seen.pop(), Some(Event::Moved { .. })));
        // the blocks themselves come with the event, in order of position
        let Some(Event::BlocksForgotten { blocks }) = seen.pop() else {
            unreachable!("no BlocksForgotten");
        };
        let places: Vec<_> = blocks.iter().map(|(pos, _)| *pos).collect();
        assert_eq!(places, vec![v(-4, 0, 0), v(4, 0, 0), v(20, 0, 0)]);
        assert!(seen.is_empty());
        assert_eq!(s.world().block_count(), 2);
        // moving inside the same block does nothing; into another does
        feed(&mut s, &block_message(v(5, 0, 0), 5));
        s.set_position(V3f {
            x: 5.0,
            y: 0.0,
            z: 0.0,
        });
        assert!(deleted(&mut s).is_empty());
        s.set_position(V3f {
            x: 64.0,
            y: 0.0,
            z: 0.0,
        });
        let mut gone = deleted(&mut s);
        gone.sort_by_key(|p| p.x);
        assert_eq!(gone, vec![v(0, 0, 0)]);
        assert!(s.world().block(v(5, 0, 0)).is_some() && s.world().block(v(3, 0, 0)).is_some());
    }

    #[test]
    fn blocks_are_kept_without_a_margin_and_forgotten_on_request() {
        let mut s = ready_with(|c| c.block_margin = None);
        feed(&mut s, &block_message(v(30, 0, 0), 5));
        feed(&mut s, &move_player(0.0, 0.0, 0.0));
        assert_eq!(s.world().block_count(), 1);
        let kept = s.world().block(v(30, 0, 0)).cloned().unwrap();
        events(&mut s);
        assert_eq!(s.forget_blocks_beyond(3), 1);
        assert_eq!(deleted(&mut s), vec![v(30, 0, 0)]);
        // forgetting on request is reported as the automatic kind is
        assert_eq!(
            events(&mut s),
            vec![Event::BlocksForgotten {
                blocks: vec![(v(30, 0, 0), kept)]
            }]
        );
        // 300 blocks go in two messages (255 at most each)
        for x in 10..310 {
            feed(&mut s, &block_message(v(x, 0, 0), 5));
        }
        drain(&mut s);
        assert_eq!(s.forget_blocks_beyond(3), 300);
        assert_eq!(deleted(&mut s).len(), 300);
    }

    /// A block of solid undefined nodes below y = 8 and air above, whose
    /// floor top is at y = 7.5. The blocks around it are not loaded, which
    /// makes them walls.
    fn room() -> Vec<u8> {
        let mut block = MapBlock::filled(Node::new(ferris_luanti_proto::content::CONTENT_AIR));
        for x in 0..16 {
            for y in 0..8 {
                for z in 0..16 {
                    block.set_node(
                        v(x, y, z),
                        Node::new(ferris_luanti_proto::content::CONTENT_UNKNOWN),
                    );
                }
            }
        }
        ToClient::BlockData {
            pos: v(0, 0, 0),
            data: block.encode_network(),
        }
        .encode()
        .unwrap()
    }

    /// A player 30 nodes above [`room`]'s floor, after it has walked until
    /// it landed. Returns the damage it told the server of.
    fn fall_from_high(s: &mut Session<FakeAuth>) -> Vec<u16> {
        feed(s, &room());
        for y in [1, 2] {
            let block = MapBlock::filled(Node::new(ferris_luanti_proto::content::CONTENT_AIR));
            let data = ToClient::BlockData {
                pos: v(0, y, 0),
                data: block.encode_network(),
            };
            feed(s, &data.encode().unwrap());
        }
        feed(s, &move_player(30.0, 380.0, 30.0));
        set_hp(s, 20);
        drain(s);
        let mut told = Vec::new();
        for _ in 0..60 {
            s.walk(WalkInput::default(), 0.1).unwrap();
            for sent in drain(s) {
                if sent.payload[..2] == [0x00, 0x35] {
                    told.push(u16::from_be_bytes([sent.payload[2], sent.payload[3]]));
                }
            }
        }
        assert!(s.player().on_ground(), "it landed");
        told
    }

    #[test]
    fn a_hard_landing_is_reported_to_the_server_once() {
        let mut s = ready();
        let told = fall_from_high(&mut s);
        // some 30 nodes under twice 9.81: about 34 nodes a second
        assert_eq!(told.len(), 1, "{told:?}");
        assert!((18..=23).contains(&told[0]), "{told:?}");
        // the server answers with the health; nothing is guessed here
        assert_eq!(s.player().hp(), Some(20));
    }

    #[test]
    fn a_short_fall_hurts_nobody() {
        let mut s = ready();
        feed(&mut s, &room());
        // four and a half nodes above the floor, within Luanti's five
        feed(&mut s, &move_player(30.0, 120.0, 30.0));
        set_hp(&mut s, 20);
        drain(&mut s);
        for _ in 0..30 {
            s.walk(WalkInput::default(), 0.1).unwrap();
        }
        assert!(s.player().on_ground());
        assert!(drain(&mut s).iter().all(|o| o.payload[..2] != [0x00, 0x35]));
    }

    #[test]
    fn an_immortal_player_reports_no_fall_damage() {
        let mut s = ready();
        let name = s.config.player_name.clone();
        let add = ToClient::ActiveObjectRemoveAdd {
            removed: vec![],
            added: vec![object_init(&name, true, 1, 30.0)],
        };
        feed(&mut s, &add.encode().unwrap());
        let armor =
            ToClient::ActiveObjectMessages(vec![ferris_luanti_proto::message::ObjectMessage {
                id: 1,
                data: ObjectCommand::ArmorGroups(vec![("immortal".into(), 1)]).encode(),
            }]);
        feed(&mut s, &armor.encode().unwrap());
        assert_eq!(fall_from_high(&mut s), Vec::<u16>::new());
    }

    #[test]
    fn walking_falls_onto_the_map_and_stops_at_its_edge() {
        let mut s = ready();
        feed(&mut s, &room());
        // the server puts the player in the air (wire units are tenths)
        feed(&mut s, &move_player(30.0, 120.0, 30.0));
        drain(&mut s);
        for _ in 0..40 {
            s.walk(WalkInput::default(), 0.1).unwrap();
        }
        let p = s.player().position().unwrap();
        assert!(s.player().on_ground());
        assert!((p.y - 7.5).abs() < 0.01, "{p:?}");
        // walking east, which is heading 270, until the unloaded block beyond
        // x = 15.5 stops it: 0.3 short, for the width of the body
        for _ in 0..100 {
            s.walk(
                WalkInput {
                    heading: 270.0,
                    speed: 1.0,
                    jump: false,
                    ..WalkInput::default()
                },
                0.1,
            )
            .unwrap();
        }
        let p = s.player().position().unwrap();
        assert!((p.x - 15.2).abs() < 0.01, "{p:?}");
        assert!((p.y - 7.5).abs() < 0.01, "{p:?}");
        assert_eq!(s.player().speed().x, 0.0);
        // and the new position is what the server hears
        s.handle_timeout(secs(100));
        assert!(!drain(&mut s).is_empty());
    }

    #[test]
    fn one_whose_footing_is_gone_would_fall() {
        let mut s = ready();
        feed(&mut s, &room());
        feed(&mut s, &move_player(30.0, 120.0, 30.0));
        for _ in 0..40 {
            s.walk(WalkInput::default(), 0.1).unwrap();
        }
        let at = s.player().position().unwrap();
        assert!(!s.would_fall(WalkInput::default()));
        // dig out the floor under all of the body
        for x in 2..5 {
            for z in 2..5 {
                for y in 0..=7 {
                    let removed = ToClient::RemoveNode { pos: v(x, y, z) };
                    feed(&mut s, &removed.encode().unwrap());
                }
            }
        }
        assert!(s.would_fall(WalkInput::default()));
        // only asked, not done
        assert_eq!(s.player().position(), Some(at));
    }

    #[test]
    fn object_commands_other_than_moves_change_the_object() {
        use ferris_luanti_proto::object::{ObjectCommand, ObjectInit, ObjectProperties};
        let mut s = ready();
        let props = ObjectProperties {
            eye_height: 1.0,
            ..ObjectProperties::default()
        };
        let mut init = ObjectInit::decode(&object_init("x", true, 3, 0.0).init).unwrap();
        init.messages = vec![ObjectCommand::SetProperties(Box::new(props)).encode()];
        feed(
            &mut s,
            &ToClient::ActiveObjectRemoveAdd {
                removed: vec![],
                added: vec![ferris_luanti_proto::message::AddedObject {
                    id: 3,
                    kind: 101,
                    init: init.encode().unwrap(),
                }],
            }
            .encode()
            .unwrap(),
        );
        events(&mut s);
        let msg = |c: ObjectCommand| ferris_luanti_proto::message::ObjectMessage {
            id: 3,
            data: c.encode(),
        };
        feed(
            &mut s,
            &ToClient::ActiveObjectMessages(vec![
                msg(ObjectCommand::Punched { hp: 5 }),
                msg(ObjectCommand::Other(10)), // not read: no event
                msg(ObjectCommand::ArmorGroups(vec![("fleshy".into(), 90)])),
                ferris_luanti_proto::message::ObjectMessage {
                    id: 3,
                    data: vec![0, 9], // properties of an unknown version
                },
            ])
            .encode()
            .unwrap(),
        );
        assert_eq!(
            events(&mut s),
            vec![
                Event::ObjectChanged { id: 3 },
                Event::ObjectChanged { id: 3 }
            ]
        );
        let o = s.world().object(3).unwrap();
        assert_eq!(o.hp, 5);
        assert_eq!(o.armor_groups, vec![("fleshy".to_string(), 90)]);
        assert_eq!(o.properties.as_ref().unwrap().eye_height, 1.0);
    }

    /// Feeds one command about one object.
    fn tell(s: &mut Session<FakeAuth>, id: u16, c: ferris_luanti_proto::object::ObjectCommand) {
        let m = ferris_luanti_proto::message::ObjectMessage {
            id,
            data: c.encode(),
        };
        feed(
            s,
            &ToClient::ActiveObjectMessages(vec![m]).encode().unwrap(),
        );
    }

    fn add_and_remove(
        s: &mut Session<FakeAuth>,
        added: Vec<ferris_luanti_proto::message::AddedObject>,
        removed: Vec<u16>,
    ) {
        let m = ToClient::ActiveObjectRemoveAdd { removed, added };
        feed(s, &m.encode().unwrap());
    }

    #[test]
    fn animations_play_on_from_when_they_were_set() {
        use ferris_luanti_proto::object::{Animation, ObjectCommand, TrackId};
        let mut s = ready();
        let walk = Animation {
            frame_range: ferris_luanti_proto::wire::V2f { x: 0.0, y: 80.0 },
            fps: 15.0,
            blend: 0.0,
            looping: true,
            priority: 0,
            current_frame: None,
        };
        let track = TrackId::Number(0);
        let set = ObjectCommand::SetAnimation {
            track: track.clone(),
            animation: walk,
        };
        let mut init = ObjectInit::decode(&object_init("mobs:cow", false, 3, 0.0).init).unwrap();
        init.messages = vec![set.encode()];
        let added = ferris_luanti_proto::message::AddedObject {
            id: 3,
            kind: 101,
            init: init.encode().unwrap(),
        };
        // `feed` is at 10 ms
        add_and_remove(&mut s, vec![added], vec![]);
        let at = |s: &Session<FakeAuth>, millis| s.animation_progress(3, &track, ms(millis));
        assert_eq!(at(&s, 10), Some(0.0));
        assert_eq!(at(&s, 2010), Some(30.0));
        assert_eq!(s.animation_progress(4, &track, ms(10)), None);

        let slower = ObjectCommand::SetAnimationSpeed {
            track: track.clone(),
            fps: -4.0,
        };
        let m = ferris_luanti_proto::message::ObjectMessage {
            id: 3,
            data: slower.encode(),
        };
        let m = ToClient::ActiveObjectMessages(vec![m]).encode().unwrap();
        s.handle_payload(&m, ms(1010)).unwrap();
        // 15 frames in the first second, then 4 back each second
        assert_eq!(at(&s, 3010), Some(7.0));

        tell(
            &mut s,
            3,
            ObjectCommand::StopAnimation {
                track: track.clone(),
            },
        );
        assert_eq!(at(&s, 3010), None);
        tell(&mut s, 3, set);
        add_and_remove(&mut s, vec![], vec![3]);
        assert_eq!(at(&s, 3010), None);
    }

    #[test]
    fn an_object_keeps_its_looks_tracks_and_bones() {
        use ferris_luanti_proto::object::{
            Animation, BoneOverride, BoneProperty, ObjectCommand, Sprite, TrackId,
        };
        let mut s = ready();
        add_and_remove(&mut s, vec![object_init("x", false, 3, 0.0)], vec![]);
        events(&mut s);

        let sprite = Sprite {
            base: (1, 2),
            frames: 3,
            frame_length: 0.5,
            select_by_yaw_pitch: false,
        };
        let part = BoneProperty {
            vector: V3f {
                x: 1.0,
                y: 2.0,
                z: 3.0,
            },
            absolute: true,
            interpolation: 0.0,
        };
        let bone = BoneOverride {
            position: part,
            rotation: part,
            scale: part,
        };
        let walk = Animation {
            frame_range: ferris_luanti_proto::wire::V2f { x: 0.0, y: 10.0 },
            fps: 15.0,
            blend: 0.0,
            looping: true,
            priority: 1,
            current_frame: Some(0.0),
        };
        let named = TrackId::Name("wave".into());
        tell(
            &mut s,
            3,
            ObjectCommand::SetTextureModifier("^[invert:rgb".into()),
        );
        tell(&mut s, 3, ObjectCommand::SetSprite(sprite));
        for bone_name in ["Head", "Arm"] {
            tell(
                &mut s,
                3,
                ObjectCommand::SetBone {
                    bone: bone_name.into(),
                    change: bone,
                },
            );
        }
        for track in [TrackId::Number(0), named.clone()] {
            tell(
                &mut s,
                3,
                ObjectCommand::SetAnimation {
                    track,
                    animation: walk,
                },
            );
        }
        tell(
            &mut s,
            3,
            ObjectCommand::SetAnimationSpeed {
                track: named.clone(),
                fps: 4.0,
            },
        );
        assert_eq!(events(&mut s), vec![Event::ObjectChanged { id: 3 }; 7]);
        let o = s.world().object(3).unwrap();
        assert_eq!(o.texture_modifier, "^[invert:rgb");
        assert_eq!(o.sprite, Some(sprite));
        assert_eq!(o.bones.keys().collect::<Vec<_>>(), ["Arm", "Head"]);
        assert_eq!(o.bones["Head"], bone);
        assert_eq!(o.animations.len(), 2);
        assert_eq!(o.animations[&TrackId::Number(0)].fps, 15.0);
        assert_eq!(o.animations[&named].fps, 4.0);

        // stopping ends one track; a track that is not playing changes nothing
        let stop = ObjectCommand::StopAnimation {
            track: named.clone(),
        };
        tell(&mut s, 3, stop.clone());
        assert_eq!(events(&mut s), vec![Event::ObjectChanged { id: 3 }]);
        tell(&mut s, 3, stop);
        tell(
            &mut s,
            3,
            ObjectCommand::SetAnimationSpeed {
                track: named,
                fps: 9.0,
            },
        );
        assert_eq!(events(&mut s), vec![]);
        assert_eq!(s.world().object(3).unwrap().animations.len(), 1);
    }

    #[test]
    fn a_parent_keeps_the_ids_of_what_is_attached_to_it() {
        use ferris_luanti_proto::object::{Attachment, ObjectCommand, ObjectInit};
        let mut s = ready();
        let attach = |parent| {
            ObjectCommand::AttachTo(Attachment {
                parent,
                bone: String::new(),
                position: V3f::default(),
                rotation: V3f::default(),
                force_visible: false,
            })
        };
        let children = |s: &Session<FakeAuth>, id| {
            let o = s.world().object(id).unwrap();
            o.children.iter().copied().collect::<Vec<_>>()
        };
        // a parent's init data names children that may not be known yet
        let mut parent = ObjectInit::decode(&object_init("p", false, 1, 0.0).init).unwrap();
        parent.messages = vec![
            ObjectCommand::SpawnInfant {
                child: 9,
                kind: 101,
            }
            .encode(),
        ];
        let parent = ferris_luanti_proto::message::AddedObject {
            id: 1,
            kind: 101,
            init: parent.encode().unwrap(),
        };
        // and a child's names its parent
        let mut child = ObjectInit::decode(&object_init("c", false, 2, 0.0).init).unwrap();
        child.messages = vec![attach(1).encode()];
        let child = ferris_luanti_proto::message::AddedObject {
            id: 2,
            kind: 101,
            init: child.encode().unwrap(),
        };
        let other = object_init("o", false, 3, 0.0);
        add_and_remove(&mut s, vec![parent, child, other], vec![]);
        assert_eq!(children(&s, 1), [2, 9]);

        // moving to another parent takes it from the first
        tell(&mut s, 2, attach(3));
        assert_eq!(children(&s, 1), [9]);
        assert_eq!(children(&s, 3), [2]);
        // detaching, and then removal, do too
        tell(&mut s, 2, attach(0));
        assert_eq!(children(&s, 3), [] as [u16; 0]);
        tell(&mut s, 2, attach(3));
        add_and_remove(&mut s, vec![], vec![2]);
        assert_eq!(children(&s, 3), [] as [u16; 0]);

        // naming a child twice is no change
        events(&mut s);
        tell(
            &mut s,
            3,
            ObjectCommand::SpawnInfant {
                child: 7,
                kind: 101,
            },
        );
        tell(
            &mut s,
            3,
            ObjectCommand::SpawnInfant {
                child: 7,
                kind: 101,
            },
        );
        assert_eq!(events(&mut s), vec![Event::ObjectChanged { id: 3 }]);
    }

    #[test]
    fn the_players_own_properties_set_eye_height_and_collision_box() {
        use ferris_luanti_proto::object::{ObjectCommand, ObjectProperties};
        let mut s = ready();
        assert_eq!(s.eye_height(), dig::DEFAULT_EYE_HEIGHT);
        let name = s.config.player_name.clone();
        feed(
            &mut s,
            &ToClient::ActiveObjectRemoveAdd {
                removed: vec![],
                added: vec![object_init(&name, true, 8, 0.0)],
            }
            .encode()
            .unwrap(),
        );
        // an object without properties keeps the defaults
        assert_eq!(s.eye_height(), dig::DEFAULT_EYE_HEIGHT);
        let mut props = ObjectProperties {
            eye_height: 0.9,
            ..ObjectProperties::default()
        };
        props.collision_box.min = V3f {
            x: -0.4,
            y: 0.0,
            z: -0.4,
        };
        props.collision_box.max = V3f {
            x: 0.4,
            y: 1.0,
            z: 0.4,
        };
        let send = |s: &mut Session<FakeAuth>, p: &ObjectProperties| {
            feed(
                s,
                &ToClient::ActiveObjectMessages(vec![
                    ferris_luanti_proto::message::ObjectMessage {
                        id: 8,
                        data: ObjectCommand::SetProperties(Box::new(p.clone())).encode(),
                    },
                ])
                .encode()
                .unwrap(),
            )
        };
        send(&mut s, &props);
        assert_eq!(s.eye_height(), 0.9);
        assert_eq!(s.physics_params().collision_box, props.collision_box);
        // a box that is not one is ignored
        props.collision_box.max.y = f32::NAN;
        send(&mut s, &props);
        assert_eq!(
            s.physics_params().collision_box,
            physics::Params::default().collision_box
        );
    }

    #[test]
    fn only_physical_other_objects_are_collided_with_and_attached_ones_follow_their_parent() {
        use ferris_luanti_proto::object::{
            Attachment, ObjectCommand, ObjectInit, ObjectProperties,
        };
        let mut s = ready();
        let name = s.config.player_name.clone();
        let physical = ObjectProperties {
            physical: true,
            ..ObjectProperties::default()
        };
        let add = |id: u16, name: &str, x: f32, props: Option<&ObjectProperties>| {
            let mut init = ObjectInit::decode(&object_init(name, id == 1, id, x).init).unwrap();
            init.messages = props
                .map(|p| vec![ObjectCommand::SetProperties(Box::new(p.clone())).encode()])
                .unwrap_or_default();
            ferris_luanti_proto::message::AddedObject {
                id,
                kind: 101,
                init: init.encode().unwrap(),
            }
        };
        feed(
            &mut s,
            &ToClient::ActiveObjectRemoveAdd {
                removed: vec![],
                added: vec![
                    add(1, &name, 0.0, Some(&physical)), // the player itself
                    add(2, "a", 10.0, Some(&physical)),  // one node east
                    add(3, "b", 10.0, None),             // no properties yet
                    add(4, "c", 10.0, Some(&ObjectProperties::default())), // not physical
                    add(5, "d", 5000.0, Some(&physical)), // far away
                    add(
                        6,
                        "e",
                        10.0,
                        Some(&ObjectProperties {
                            collide_with_objects: false,
                            ..physical.clone()
                        }),
                    ),
                    add(7, "f", 10.0, Some(&physical)), // attached below
                ],
            }
            .encode()
            .unwrap(),
        );
        feed(
            &mut s,
            &ToClient::ActiveObjectMessages(vec![ferris_luanti_proto::message::ObjectMessage {
                id: 7,
                data: ObjectCommand::AttachTo(Attachment {
                    parent: 2,
                    bone: String::new(),
                    position: V3f {
                        x: 0.0,
                        y: 0.0,
                        z: 10.0,
                    },
                    rotation: V3f::default(),
                    force_visible: false,
                })
                .encode(),
            }])
            .encode()
            .unwrap(),
        );
        let mut boxes = s.nearby_object_boxes(V3f::default());
        boxes.sort_by(|a, b| a.min.z.total_cmp(&b.min.z));
        assert_eq!(boxes.len(), 2, "{boxes:?}");
        // the default box is a node wide, around the object at x = 1
        assert_eq!((boxes[0].min.x, boxes[0].max.x), (0.5, 1.5));
        assert_eq!((boxes[0].min.z, boxes[0].max.z), (-0.5, 0.5));
        // and the one attached to it is a node further along z
        assert_eq!((boxes[1].min.x, boxes[1].max.x), (0.5, 1.5));
        assert_eq!((boxes[1].min.z, boxes[1].max.z), (0.5, 1.5));
    }

    #[test]
    fn a_physics_override_scales_walking_speed_jump_and_gravity() {
        use ferris_luanti_proto::object::{ObjectCommand, PhysicsOverride};
        let mut s = ready();
        let base = s.physics_params();
        let name = s.config.player_name.clone();
        feed(
            &mut s,
            &ToClient::ActiveObjectRemoveAdd {
                removed: vec![],
                added: vec![object_init(&name, true, 8, 0.0)],
            }
            .encode()
            .unwrap(),
        );
        events(&mut s);
        assert_eq!(s.physics_override(), PhysicsOverride::default());
        let send = |s: &mut Session<FakeAuth>, p: PhysicsOverride| {
            feed(
                s,
                &ToClient::ActiveObjectMessages(vec![
                    ferris_luanti_proto::message::ObjectMessage {
                        id: 8,
                        data: ObjectCommand::SetPhysicsOverride(p).encode(),
                    },
                ])
                .encode()
                .unwrap(),
            )
        };
        let over = PhysicsOverride {
            speed: 2.0,
            speed_walk: 1.5,
            jump: 0.5,
            gravity: 0.25,
            ..PhysicsOverride::default()
        };
        send(&mut s, over);
        assert_eq!(events(&mut s), vec![Event::ObjectChanged { id: 8 }]);
        assert_eq!(s.physics_override(), over);
        let p = s.physics_params();
        assert_eq!(p.walk_speed, base.walk_speed * 1.5);
        assert_eq!(p.speed_factor, 2.0);
        assert_eq!(p.jump_speed, base.jump_speed * 0.5);
        assert_eq!(p.gravity, base.gravity * 0.25);
        // nonsense changes nothing
        send(
            &mut s,
            PhysicsOverride {
                speed: f32::NAN,
                jump: -1.0,
                ..PhysicsOverride::default()
            },
        );
        assert_eq!(s.physics_params(), base);
    }

    #[test]
    fn privileges_and_the_fast_settings_reach_the_walker() {
        use ferris_luanti_proto::message::Movement;
        let mut s = ready();
        let p = s.physics_params();
        assert!(!p.fly_allowed && !p.fast_allowed && !p.noclip_allowed);
        feed(
            &mut s,
            &ToClient::Privileges(vec!["fly".into(), "noclip".into(), "shout".into()])
                .encode()
                .unwrap(),
        );
        let p = s.physics_params();
        assert!(p.fly_allowed && p.noclip_allowed && !p.fast_allowed);
        let m = Movement {
            speed_fast: 15.0,
            acceleration_fast: 8.0,
            ..Movement::default()
        };
        feed(&mut s, &ToClient::Movement(m).encode().unwrap());
        let p = s.physics_params();
        assert_eq!((p.fast_speed, p.acceleration_fast), (15.0, 80.0));
    }

    #[test]
    fn a_hazard_is_unknown_without_the_map_or_its_definitions() {
        let mut s = ready();
        let at = V3s16 { x: 3, y: 8, z: 3 };
        assert_eq!(s.hazard_at(at), None);
        // a node the definitions say nothing about stays unknown
        let block = MapBlock::filled(Node::new(5000));
        let data = ToClient::BlockData {
            pos: v(0, 0, 0),
            data: block.encode_network(),
        };
        feed(&mut s, &data.encode().unwrap());
        assert!(s.world().node(at).is_some());
        assert_eq!(s.hazard_at(at), None);
    }

    #[test]
    fn remembered_blocks_carry_a_path_beyond_the_loaded_map() {
        use crate::path::{PathError, PathOptions};
        let mut s = ready();
        feed(&mut s, &room());
        feed(&mut s, &move_player(30.0, 75.0, 30.0));
        // the next block east, as it was seen: the same floor
        let mut next = MapBlock::filled(Node::new(ferris_luanti_proto::content::CONTENT_AIR));
        for x in 0..16 {
            for y in 0..8 {
                for z in 0..16 {
                    let floor = Node::new(ferris_luanti_proto::content::CONTENT_UNKNOWN);
                    next.set_node(v(x, y, z), floor);
                }
            }
        }
        let mut remembered = HashMap::from([(v(1, 0, 0), next)]);
        // what is loaded counts over what is remembered
        remembered.insert(
            v(0, 0, 0),
            MapBlock::filled(Node::new(ferris_luanti_proto::content::CONTENT_UNKNOWN)),
        );
        let to = v(20, 8, 3);
        let options = PathOptions::default();
        assert_eq!(s.find_path(to, &options), Err(PathError::GoalNotStandable));
        let path = s.find_path_with(to, &options, &remembered).unwrap();
        assert_eq!(path.last(), Some(&to));
        assert_eq!(path.len(), 18);
    }

    #[test]
    fn a_path_is_found_over_the_loaded_map_only() {
        use crate::path::{PathError, PathOptions};
        let mut s = ready();
        let to = V3s16 { x: 8, y: 8, z: 3 };
        assert_eq!(
            s.find_path(to, &PathOptions::default()),
            Err(PathError::NoPosition)
        );
        feed(&mut s, &room());
        feed(&mut s, &move_player(30.0, 75.0, 30.0));
        let path = s.find_path(to, &PathOptions::default()).unwrap();
        assert_eq!(path.first(), Some(&V3s16 { x: 3, y: 8, z: 3 }));
        assert_eq!(path.last(), Some(&to));
        assert_eq!(path.len(), 6);
        // beyond the loaded block is a wall, and a goal in it cannot be stood on
        assert_eq!(
            s.find_path(V3s16 { x: 20, y: 8, z: 3 }, &PathOptions::default()),
            Err(PathError::GoalNotStandable)
        );
    }

    #[test]
    fn an_attached_player_goes_where_its_vehicle_goes() {
        use ferris_luanti_proto::object::{Attachment, ObjectCommand};
        let mut s = ready();
        feed(&mut s, &room());
        feed(&mut s, &move_player(30.0, 75.0, 30.0));
        drain(&mut s);
        let name = s.config.player_name.clone();
        feed(
            &mut s,
            &ToClient::ActiveObjectRemoveAdd {
                removed: vec![],
                added: vec![
                    object_init(&name, true, 1, 30.0),
                    object_init("boat", false, 2, 80.0),
                ],
            }
            .encode()
            .unwrap(),
        );
        assert!(!s.is_attached());
        let attach = |parent: u16| {
            ToClient::ActiveObjectMessages(vec![ferris_luanti_proto::message::ObjectMessage {
                id: 1,
                data: ObjectCommand::AttachTo(Attachment {
                    parent,
                    bone: String::new(),
                    position: V3f {
                        x: 0.0,
                        y: 5.0,
                        z: 0.0,
                    },
                    rotation: V3f::default(),
                    force_visible: false,
                })
                .encode(),
            }])
            .encode()
            .unwrap()
        };
        feed(&mut s, &attach(2));
        assert!(s.is_attached());
        // the boat is at x = 8, y = 2 (as object_init places things) and the
        // player half a node above it
        s.walk(
            WalkInput {
                heading: 270.0,
                speed: 1.0,
                ..WalkInput::default()
            },
            0.1,
        )
        .unwrap();
        let p = s.player().position().unwrap();
        assert!(
            (p.x - 8.0).abs() < 1e-3 && (p.y - 2.5).abs() < 1e-3,
            "{p:?}"
        );
        assert_eq!(s.player().speed(), V3f::default());
        // detached, it walks and falls like any other
        feed(&mut s, &attach(0));
        assert!(!s.is_attached());
        feed(&mut s, &move_player(30.0, 120.0, 30.0));
        for _ in 0..20 {
            s.walk(WalkInput::default(), 0.1).unwrap();
        }
        let p = s.player().position().unwrap();
        assert!((p.y - 7.5).abs() < 0.1, "{p:?}");
    }

    #[test]
    fn walking_waits_for_the_join_and_a_position() {
        assert_eq!(
            joining().walk(WalkInput::default(), 0.1),
            Err(WalkError::NotJoined)
        );
        assert_eq!(
            ready().walk(WalkInput::default(), 0.1),
            Err(WalkError::NoPosition)
        );
    }

    #[test]
    fn the_servers_movement_settings_drive_the_walker() {
        use ferris_luanti_proto::message::Movement;
        let mut s = ready();
        feed(&mut s, &room());
        feed(&mut s, &move_player(30.0, 120.0, 30.0));
        let m = Movement {
            speed_walk: 1.0,
            speed_jump: 6.5,
            gravity: 9.81,
            acceleration_default: 3.0,
            acceleration_air: 2.0,
            ..Movement::default()
        };
        feed(&mut s, &ToClient::Movement(m).encode().unwrap());
        assert_eq!(s.player().movement(), Some(&m));
        for _ in 0..10 {
            s.walk(WalkInput::default(), 0.1).unwrap();
        }
        let x = s.player().position().unwrap().x;
        for _ in 0..10 {
            s.walk(
                WalkInput {
                    heading: 270.0,
                    speed: 1.0,
                    jump: false,
                    ..WalkInput::default()
                },
                0.1,
            )
            .unwrap();
        }
        // one second at 1 node a second, less what the first tenth of a
        // second of speeding up costs (1 / (2 * 30))
        assert!((s.player().position().unwrap().x - x - 0.983).abs() < 0.02);
    }

    #[test]
    fn a_shown_form_is_reported_opened_and_answered() {
        let mut s = ready();
        events(&mut s);
        feed(
            &mut s,
            &ToClient::FormspecPrepend("bgcolor[red]".into())
                .encode()
                .unwrap(),
        );
        feed(
            &mut s,
            &ToClient::ShowFormspec {
                formspec: "field[name;Name;Al]button_exit[1,1;2,1;ok;OK]".into(),
                formname: "mod:ask".into(),
            }
            .encode()
            .unwrap(),
        );
        let [Event::ShowFormspec { formname, formspec }] = &events(&mut s)[..] else {
            panic!("expected one ShowFormspec");
        };
        assert_eq!(formname, "mod:ask");
        assert_eq!(s.formspec_prepend(), "bgcolor[red]");
        let mut form = s.open_form(formspec);
        // the prepended element came first
        assert_eq!(form.formspec().elements.len(), 3);
        assert!(form.set_text("name", "Bob"));
        let answer = form.press("ok").unwrap();
        drain(&mut s);
        s.send_form_fields(formname, &answer).unwrap();
        let sent = drain(&mut s);
        assert_eq!(sent.len(), 1);
        assert_eq!((sent[0].channel, sent[0].reliable), (0, true));
        let mut r = ferris_luanti_proto::wire::Reader::new(&sent[0].payload);
        assert_eq!(r.u16().unwrap(), 0x3c);
        assert_eq!(r.text().unwrap(), "mod:ask");
        assert_eq!(r.u16().unwrap(), 3, "name, ok and quit");
    }

    fn show_death_form(s: &mut Session<FakeAuth>) {
        feed(
            s,
            &ToClient::ShowFormspec {
                formspec: "size[11,5.5]button_exit[4,3;3,0.5;btn_respawn;Respawn]".into(),
                formname: "__builtin:death".into(),
            }
            .encode()
            .unwrap(),
        );
    }

    fn set_hp(s: &mut Session<FakeAuth>, hp: u16) {
        let message = ToClient::Hp {
            hp,
            damage_effect: true,
        };
        feed(s, &message.encode().unwrap());
    }

    #[test]
    fn the_death_form_is_reported_as_a_death_too() {
        let mut s = ready();
        events(&mut s);
        show_death_form(&mut s);
        assert!(matches!(
            &events(&mut s)[..],
            [Event::ShowFormspec { .. }, Event::Died]
        ));
    }

    #[test]
    fn respawning_answers_the_death_form() {
        let mut s = ready();
        set_hp(&mut s, 0);
        show_death_form(&mut s);
        drain(&mut s);
        s.respawn().unwrap();
        let sent = drain(&mut s);
        assert_eq!(sent.len(), 1);
        let mut r = ferris_luanti_proto::wire::Reader::new(&sent[0].payload);
        assert_eq!(r.u16().unwrap(), 0x3c);
        assert_eq!(r.text().unwrap(), "__builtin:death");
        assert_eq!(r.u16().unwrap(), 2, "btn_respawn and quit");
    }

    #[test]
    fn respawning_is_refused_unless_dead_and_joined() {
        let mut s = ready();
        drain(&mut s);
        assert_eq!(s.respawn(), Err(InteractError::NotDead));
        set_hp(&mut s, 5);
        assert_eq!(s.respawn(), Err(InteractError::NotDead));
        assert!(drain(&mut s).is_empty());
        assert_eq!(joining().respawn(), Err(InteractError::NotJoined));
    }

    #[test]
    fn the_inventory_formspec_is_kept_and_a_node_form_comes_from_its_metadata() {
        let mut s = ready();
        assert_eq!(s.inventory_formspec(), None);
        feed(
            &mut s,
            &ToClient::InventoryFormspec("size[8,7]".into())
                .encode()
                .unwrap(),
        );
        assert_eq!(s.inventory_formspec(), Some("size[8,7]"));

        feed(&mut s, &block_message(v(0, 0, 0), 5));
        let sign = v(1, 2, 3);
        assert!(s.node_formspec(sign).is_none());
        let mut meta = ferris_luanti_proto::nodemeta::NodeMetadata::default();
        meta.fields
            .insert("formspec".into(), b"field[text;;${text}]".to_vec());
        meta.fields.insert("text".into(), b"hello".to_vec());
        feed(
            &mut s,
            &ToClient::NodeMetaChanged(vec![(sign, meta)])
                .encode()
                .unwrap(),
        );
        let mut form = s.node_formspec(sign).unwrap();
        // the sign's text is already in the field
        let answer = form.submit();
        assert_eq!(answer.fields["text"], "hello");
        drain(&mut s);
        s.send_node_fields(sign, "", &answer).unwrap();
        let sent = drain(&mut s);
        assert_eq!(command_of(&sent[0]), 0x3b);
        // too much to send is refused here, not by the server's silence
        let huge = Submission {
            fields: [("x".to_string(), "y".repeat(700 * 1024))].into(),
        };
        assert_eq!(
            s.send_node_fields(sign, "", &huge),
            Err(InteractError::BadAction)
        );
        assert!(drain(&mut s).is_empty());
        assert_eq!(
            joining().send_form_fields("", &answer),
            Err(InteractError::NotJoined)
        );
    }
}
