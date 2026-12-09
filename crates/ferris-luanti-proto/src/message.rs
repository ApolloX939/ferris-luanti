//! Handshake and authentication messages.
//!
//! Every payload starts with a big-endian `u16` command id followed by the
//! command's fields (verified against Luanti 5.18.0, `networkpacket.cpp`).
//! Layouts and ids come from the doc comments in `networkprotocol.h`.
//!
//! Only the commands needed to join a server are modeled so far. Anything
//! else a server sends decodes to [`ToClient::Other`] so a session can skip
//! it. Trailing bytes after a known message are ignored, so newer servers
//! that append fields keep working.

use std::collections::BTreeMap;

use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;

use crate::compress::{MAX_DECOMPRESSED_SIZE, zlib_decompress, zstd_decompress};
use crate::hud::{HudChange, HudElement};
use crate::inventory::InventoryAction;
use crate::map::{Node, block_over_limit};
use crate::nodemeta::{MetaPositions, NodeMetadata, read_list, write_list};
use crate::wire::{Color, Reader, V3f, V3s16, WireError, Writer};

/// Highest protocol version of Luanti 5.18.0 (`LATEST_PROTOCOL_VERSION`,
/// verified).
pub const LATEST_PROTOCOL_VERSION: u16 = 54;

/// Lowest protocol version Ferris Luanti accepts: Luanti 5.10.0's. (Luanti itself
/// goes back to 37.) Sent in `Init`, so that an older server refuses the
/// login.
pub const PROTOCOL_VERSION_MIN: u16 = 46;

/// Highest serialization version Luanti 5.18.0 reads and writes
/// (`SER_FMT_VER_HIGHEST_READ` and `_WRITE` in `serialization.h`, verified).
pub const SERIALIZATION_VERSION: u8 = 29;

/// Command ids (`ToServerCommand` / `ToClientCommand`, verified).
pub mod command {
    /// `TOSERVER_INIT`
    pub const TOSERVER_INIT: u16 = 0x02;
    /// `TOSERVER_INIT2`
    pub const TOSERVER_INIT2: u16 = 0x11;
    /// `TOSERVER_PLAYERPOS`
    pub const TOSERVER_PLAYERPOS: u16 = 0x23;
    /// `TOCLIENT_ACTIVE_OBJECT_REMOVE_ADD`
    pub const TOCLIENT_ACTIVE_OBJECT_REMOVE_ADD: u16 = 0x31;
    /// `TOCLIENT_ACTIVE_OBJECT_MESSAGES`
    pub const TOCLIENT_ACTIVE_OBJECT_MESSAGES: u16 = 0x32;
    /// `TOCLIENT_UPDATE_PLAYER_LIST`
    pub const TOCLIENT_UPDATE_PLAYER_LIST: u16 = 0x56;
    /// `TOCLIENT_INVENTORY_FORMSPEC`
    pub const TOCLIENT_INVENTORY_FORMSPEC: u16 = 0x42;
    /// `TOCLIENT_SHOW_FORMSPEC`
    pub const TOCLIENT_SHOW_FORMSPEC: u16 = 0x44;
    /// `TOCLIENT_FORMSPEC_PREPEND`
    pub const TOCLIENT_FORMSPEC_PREPEND: u16 = 0x61;
    /// `TOSERVER_NODEMETA_FIELDS`
    pub const TOSERVER_NODEMETA_FIELDS: u16 = 0x3B;
    /// `TOSERVER_INVENTORY_FIELDS`
    pub const TOSERVER_INVENTORY_FIELDS: u16 = 0x3C;
    /// `TOCLIENT_NODEMETA_CHANGED`
    pub const TOCLIENT_NODEMETA_CHANGED: u16 = 0x59;
    /// `TOSERVER_DAMAGE`
    pub const TOSERVER_DAMAGE: u16 = 0x35;
    /// `TOSERVER_DELETEDBLOCKS`
    pub const TOSERVER_DELETEDBLOCKS: u16 = 0x25;
    /// `TOCLIENT_INVENTORY`
    pub const TOCLIENT_INVENTORY: u16 = 0x27;
    /// `TOSERVER_INVENTORY_ACTION`
    pub const TOSERVER_INVENTORY_ACTION: u16 = 0x31;
    /// `TOSERVER_PLAYERITEM`
    pub const TOSERVER_PLAYERITEM: u16 = 0x37;
    /// `TOSERVER_INTERACT`
    pub const TOSERVER_INTERACT: u16 = 0x39;
    /// `TOCLIENT_HP`
    pub const TOCLIENT_HP: u16 = 0x33;
    /// `TOCLIENT_MOVE_PLAYER`
    pub const TOCLIENT_MOVE_PLAYER: u16 = 0x34;
    /// `TOCLIENT_PRIVILEGES`
    pub const TOCLIENT_PRIVILEGES: u16 = 0x41;
    /// `TOCLIENT_DETACHED_INVENTORY`.
    pub const TOCLIENT_DETACHED_INVENTORY: u16 = 0x43;
    /// `TOCLIENT_HUDADD`.
    pub const TOCLIENT_HUDADD: u16 = 0x49;
    /// `TOCLIENT_HUDRM`.
    pub const TOCLIENT_HUDRM: u16 = 0x4a;
    /// `TOCLIENT_HUDCHANGE`.
    pub const TOCLIENT_HUDCHANGE: u16 = 0x4b;
    /// `TOCLIENT_HUD_SET_FLAGS`.
    pub const TOCLIENT_HUD_SET_FLAGS: u16 = 0x4c;
    /// `TOCLIENT_EYE_OFFSET`.
    pub const TOCLIENT_EYE_OFFSET: u16 = 0x52;
    /// `TOCLIENT_HUD_SET_PARAM`.
    pub const TOCLIENT_HUD_SET_PARAM: u16 = 0x4d;
    /// `TOCLIENT_BREATH`
    pub const TOCLIENT_BREATH: u16 = 0x4E;
    /// `TOCLIENT_MOVE_PLAYER_REL`
    pub const TOCLIENT_MOVE_PLAYER_REL: u16 = 0x5D;
    /// `TOCLIENT_BLOCKDATA`
    pub const TOCLIENT_BLOCKDATA: u16 = 0x20;
    /// `TOCLIENT_ADDNODE`
    pub const TOCLIENT_ADDNODE: u16 = 0x21;
    /// `TOCLIENT_REMOVENODE`
    pub const TOCLIENT_REMOVENODE: u16 = 0x22;
    /// `TOSERVER_GOTBLOCKS`
    pub const TOSERVER_GOTBLOCKS: u16 = 0x24;
    /// `TOSERVER_CHAT_MESSAGE`
    pub const TOSERVER_CHAT_MESSAGE: u16 = 0x32;
    /// `TOCLIENT_CHAT_MESSAGE`
    pub const TOCLIENT_CHAT_MESSAGE: u16 = 0x2F;
    /// `TOSERVER_REQUEST_MEDIA`
    pub const TOSERVER_REQUEST_MEDIA: u16 = 0x40;
    /// `TOSERVER_CLIENT_READY`
    pub const TOSERVER_CLIENT_READY: u16 = 0x43;
    /// `TOSERVER_FIRST_SRP`
    pub const TOSERVER_FIRST_SRP: u16 = 0x50;
    /// `TOSERVER_SRP_BYTES_A`
    pub const TOSERVER_SRP_BYTES_A: u16 = 0x51;
    /// `TOSERVER_SRP_BYTES_M`
    pub const TOSERVER_SRP_BYTES_M: u16 = 0x52;
    /// `TOCLIENT_HELLO`
    pub const TOCLIENT_HELLO: u16 = 0x02;
    /// `TOCLIENT_AUTH_ACCEPT`
    pub const TOCLIENT_AUTH_ACCEPT: u16 = 0x03;
    /// `TOCLIENT_ACCEPT_SUDO_MODE`
    pub const TOCLIENT_ACCEPT_SUDO_MODE: u16 = 0x04;
    /// `TOCLIENT_DENY_SUDO_MODE`
    pub const TOCLIENT_DENY_SUDO_MODE: u16 = 0x05;
    /// `TOCLIENT_MEDIA`
    pub const TOCLIENT_MEDIA: u16 = 0x38;
    /// `TOCLIENT_NODEDEF`
    pub const TOCLIENT_NODEDEF: u16 = 0x3a;
    /// `TOCLIENT_ANNOUNCE_MEDIA`
    pub const TOCLIENT_ANNOUNCE_MEDIA: u16 = 0x3c;
    /// `TOCLIENT_ITEMDEF`
    pub const TOCLIENT_ITEMDEF: u16 = 0x3d;
    /// `TOCLIENT_TIME_OF_DAY`
    pub const TOCLIENT_TIME_OF_DAY: u16 = 0x29;
    /// `TOCLIENT_CSM_RESTRICTION_FLAGS`
    pub const TOCLIENT_CSM_RESTRICTION_FLAGS: u16 = 0x2A;
    /// `TOCLIENT_MOVEMENT`
    pub const TOCLIENT_MOVEMENT: u16 = 0x45;
    /// `TOCLIENT_OVERRIDE_DAY_NIGHT_RATIO`
    pub const TOCLIENT_OVERRIDE_DAY_NIGHT_RATIO: u16 = 0x50;
    /// `TOCLIENT_SET_LIGHTING`
    pub const TOCLIENT_SET_LIGHTING: u16 = 0x63;
    /// `TOCLIENT_ACCESS_DENIED`
    pub const TOCLIENT_ACCESS_DENIED: u16 = 0x0A;
    /// `TOCLIENT_SRP_BYTES_S_B`
    pub const TOCLIENT_SRP_BYTES_S_B: u16 = 0x60;
}

/// A set of authentication mechanisms (a bit set, verified from
/// `AuthMechanism` in `networkprotocol.h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AuthMethods(pub u32);

impl AuthMethods {
    /// No mechanism (`AUTH_MECHANISM_NONE`).
    pub const NONE: Self = Self(0);
    /// SRP based on the legacy hash (`AUTH_MECHANISM_LEGACY_PASSWORD`).
    pub const LEGACY_PASSWORD: Self = Self(1 << 0);
    /// SRP based on the verification key (`AUTH_MECHANISM_SRP`).
    pub const SRP: Self = Self(1 << 1);
    /// Establishes a verification key, for first login and password changes
    /// (`AUTH_MECHANISM_FIRST_SRP`).
    pub const FIRST_SRP: Self = Self(1 << 2);

    /// Whether every mechanism in `other` is in this set.
    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

/// Why the server denied access (`AccessDeniedCode`, verified; numbered in
/// declaration order from 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum DenyReason {
    /// `SERVER_ACCESSDENIED_WRONG_PASSWORD`
    WrongPassword,
    /// `SERVER_ACCESSDENIED_UNEXPECTED_DATA`
    UnexpectedData,
    /// `SERVER_ACCESSDENIED_SINGLEPLAYER`
    Singleplayer,
    /// `SERVER_ACCESSDENIED_WRONG_VERSION`
    WrongVersion,
    /// `SERVER_ACCESSDENIED_WRONG_CHARS_IN_NAME`
    WrongCharsInName,
    /// `SERVER_ACCESSDENIED_WRONG_NAME`
    WrongName,
    /// `SERVER_ACCESSDENIED_TOO_MANY_USERS`
    TooManyUsers,
    /// `SERVER_ACCESSDENIED_EMPTY_PASSWORD`
    EmptyPassword,
    /// `SERVER_ACCESSDENIED_ALREADY_CONNECTED`
    AlreadyConnected,
    /// `SERVER_ACCESSDENIED_SERVER_FAIL`
    ServerFail,
    /// `SERVER_ACCESSDENIED_CUSTOM_STRING`: see the custom reason text.
    CustomString,
    /// `SERVER_ACCESSDENIED_SHUTDOWN`
    Shutdown,
    /// `SERVER_ACCESSDENIED_CRASH`
    Crash,
    /// A code this version of Ferris Luanti does not know.
    Unknown(u8),
}

impl DenyReason {
    /// Converts a wire value.
    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::WrongPassword,
            1 => Self::UnexpectedData,
            2 => Self::Singleplayer,
            3 => Self::WrongVersion,
            4 => Self::WrongCharsInName,
            5 => Self::WrongName,
            6 => Self::TooManyUsers,
            7 => Self::EmptyPassword,
            8 => Self::AlreadyConnected,
            9 => Self::ServerFail,
            10 => Self::CustomString,
            11 => Self::Shutdown,
            12 => Self::Crash,
            other => Self::Unknown(other),
        }
    }

    /// Converts to the wire value.
    pub fn to_u8(self) -> u8 {
        match self {
            Self::WrongPassword => 0,
            Self::UnexpectedData => 1,
            Self::Singleplayer => 2,
            Self::WrongVersion => 3,
            Self::WrongCharsInName => 4,
            Self::WrongName => 5,
            Self::TooManyUsers => 6,
            Self::EmptyPassword => 7,
            Self::AlreadyConnected => 8,
            Self::ServerFail => 9,
            Self::CustomString => 10,
            Self::Shutdown => 11,
            Self::Crash => 12,
            Self::Unknown(v) => v,
        }
    }
}

/// Which password hash an SRP login is based on (`current_login_based_on`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum LoginBase {
    /// The legacy password hash (0).
    LegacyHash,
    /// Directly the password (1).
    Password,
}

/// A message from client to server.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ToServer {
    /// `TOSERVER_INIT`: sent first after connecting.
    Init {
        /// Highest serialization version the client can read.
        serialization_version: u8,
        /// Lowest protocol version the client supports.
        min_protocol: u16,
        /// Highest protocol version the client supports.
        max_protocol: u16,
        /// The player name to join as.
        player_name: Vec<u8>,
    },
    /// `TOSERVER_INIT2`: sent once authentication is accepted. After this
    /// the server starts sending definitions and media.
    ///
    /// Luanti's client sends its gettext language code as one string, and the
    /// server reads it only if the payload is non-empty (verified from
    /// `clientpackethandler.cpp` and `serverpackethandler.cpp`).
    Init2 {
        /// Language code such as `en`; may be empty.
        language: Vec<u8>,
    },
    /// `TOSERVER_REQUEST_MEDIA`: asks the server to send these announced
    /// files (`Client::requestMedia`, verified).
    RequestMedia {
        /// File names, at most 65535.
        names: Vec<String>,
    },
    /// `TOSERVER_CLIENT_READY`: the client has everything it needs and is
    /// ready to be placed in the world.
    ///
    /// Layout from `Client::sendReady` and `handleCommand_ClientReady`
    /// (verified): `u8 major, u8 minor, u8 patch, u8 reserved (0), string
    /// version, u16 formspec API version`. The server reads the last field
    /// only if at least two bytes remain, and assumes 1 otherwise.
    ClientReady {
        /// Client major version.
        major: u8,
        /// Client minor version.
        minor: u8,
        /// Client patch version.
        patch: u8,
        /// Full version string, such as a name and version.
        version: String,
        /// Highest formspec language version the client understands.
        formspec_api: u16,
    },
    /// `TOSERVER_PLAYERPOS`: where the player is and what it is doing. Sent
    /// unreliably on channel 0: a lost one is replaced by the next.
    PlayerPos(PlayerPos),
    /// `TOSERVER_INVENTORY_ACTION`: move, drop or craft. The payload is the
    /// action's text, with no length (`Client::sendInventoryAction`,
    /// verified). Reliable, channel 0.
    InventoryAction(InventoryAction),
    /// `TOSERVER_PLAYERITEM`: which hotbar slot is selected, counting from 0.
    /// The server ignores a slot at or beyond the hotbar size it has for
    /// the player (`handleCommand_PlayerItem`).
    PlayerItem(u16),
    /// `TOSERVER_INTERACT`: dig, punch, place or use. Layout (verified,
    /// `Client::interact` and `Server::handleCommand_Interact`): `u8 action`,
    /// `u16 selected slot`, a `u32`-length serialized [`PointedThing`], then
    /// the same player state as [`ToServer::PlayerPos`]. (The header comment
    /// lists a different tail; `Client::interact` calls `writePlayerPos`.)
    /// Reliable, channel 0.
    Interact {
        /// What is being done.
        action: InteractAction,
        /// The selected hotbar slot, counting from 0.
        item: u16,
        /// What it is done to.
        pointed: PointedThing,
        /// The player's state, which the server applies first.
        player: PlayerPos,
    },
    /// `TOSERVER_GOTBLOCKS`: tells the server these map blocks arrived, so
    /// it can send more. A server stops sending once about 50 blocks are
    /// unacknowledged (`max_simultaneous_block_sends_per_client`), so a client
    /// must send these. At most 255 per message.
    GotBlocks {
        /// The positions of the blocks received.
        blocks: Vec<V3s16>,
    },
    /// `TOSERVER_INVENTORY_FIELDS`: the answer to a formspec that is not a
    /// node's: `string16 form name`, `u16 count`, then per field `string16
    /// name` and a `u32`-length value (`Client::sendInventoryFields`,
    /// `Server::handleCommand_InventoryFields`, verified). The server
    /// accepts at most 640 KiB of names and values together and ignores
    /// more, so [`ToServer::encode`] refuses to write more. Reliable,
    /// channel 0.
    InventoryFields {
        /// The name the server gave the form when it showed it; empty for
        /// the player's own inventory formspec.
        formname: String,
        /// Field names and values, as [`Submission::fields`](crate::formspec::Submission::fields).
        fields: BTreeMap<String, String>,
    },
    /// `TOSERVER_NODEMETA_FIELDS`: the answer to a node's formspec: a
    /// `v3s16` position, then the same as [`ToServer::InventoryFields`]
    /// (`Client::sendNodemetaFields`). The server needs the `interact`
    /// privilege and the node within reach.
    NodeMetaFields {
        /// The node.
        pos: V3s16,
        /// The form name, usually empty.
        formname: String,
        /// Field names and values.
        fields: BTreeMap<String, String>,
    },
    /// `TOSERVER_DAMAGE`: the player hurt itself, which the client decides for
    /// falls (`Client::sendDamage`, `handleCommand_Damage`).
    Damage {
        /// Health points lost.
        amount: u16,
    },
    /// `TOSERVER_DELETEDBLOCKS`: tells the server the client no longer has
    /// these map blocks, so that it sends them again if they come back
    /// into range (`Client::sendDeletedBlocks`, `handleCommand_DeletedBlocks`,
    /// verified: `u8 count`, then that many `v3s16`). At most 255 per
    /// message. Reliable, channel 2.
    DeletedBlocks {
        /// The positions of the blocks dropped.
        blocks: Vec<V3s16>,
    },
    /// `TOSERVER_CHAT_MESSAGE`: a chat line or a command (a line starting
    /// with `/`). A wide string, at most 65535 UTF-16 units; the server has
    /// its own, smaller limit (500 characters by default) and answers with a
    /// system message if it is exceeded.
    Chat {
        /// The text to send.
        message: String,
    },
    /// `TOSERVER_FIRST_SRP`: sets up a verification key on first login.
    FirstSrp {
        /// SRP salt.
        salt: Vec<u8>,
        /// SRP verification key.
        verifier: Vec<u8>,
        /// True if the password is empty.
        is_empty: bool,
    },
    /// `TOSERVER_SRP_BYTES_A`: the client's public value.
    SrpBytesA {
        /// The client's public ephemeral value `A`.
        bytes_a: Vec<u8>,
        /// Which password hash this login is based on.
        based_on: LoginBase,
    },
    /// `TOSERVER_SRP_BYTES_M`: the client's proof.
    SrpBytesM {
        /// The client's proof `M`.
        bytes_m: Vec<u8>,
    },
}

impl ToServer {
    /// The `Init` Luanti 5.18.0's own client sends: the current serialization
    /// version and protocol range 37 through 54.
    pub fn init(player_name: &str) -> Self {
        Self::Init {
            serialization_version: SERIALIZATION_VERSION,
            min_protocol: PROTOCOL_VERSION_MIN,
            max_protocol: LATEST_PROTOCOL_VERSION,
            player_name: player_name.as_bytes().to_vec(),
        }
    }

    /// The command id this message is sent with.
    pub fn command(&self) -> u16 {
        match self {
            Self::Init { .. } => command::TOSERVER_INIT,
            Self::Init2 { .. } => command::TOSERVER_INIT2,
            Self::RequestMedia { .. } => command::TOSERVER_REQUEST_MEDIA,
            Self::ClientReady { .. } => command::TOSERVER_CLIENT_READY,
            Self::Chat { .. } => command::TOSERVER_CHAT_MESSAGE,
            Self::GotBlocks { .. } => command::TOSERVER_GOTBLOCKS,
            Self::DeletedBlocks { .. } => command::TOSERVER_DELETEDBLOCKS,
            Self::Damage { .. } => command::TOSERVER_DAMAGE,
            Self::InventoryFields { .. } => command::TOSERVER_INVENTORY_FIELDS,
            Self::NodeMetaFields { .. } => command::TOSERVER_NODEMETA_FIELDS,
            Self::PlayerPos(_) => command::TOSERVER_PLAYERPOS,
            Self::PlayerItem(_) => command::TOSERVER_PLAYERITEM,
            Self::InventoryAction(_) => command::TOSERVER_INVENTORY_ACTION,
            Self::Interact { .. } => command::TOSERVER_INTERACT,
            Self::FirstSrp { .. } => command::TOSERVER_FIRST_SRP,
            Self::SrpBytesA { .. } => command::TOSERVER_SRP_BYTES_A,
            Self::SrpBytesM { .. } => command::TOSERVER_SRP_BYTES_M,
        }
    }

    /// The channel Luanti's client sends this command on
    /// (`serverCommandFactoryTable` in `clientopcodes.cpp`, verified): channel
    /// 1 is "Init and Authentication" and carries every handshake command;
    /// chat goes on channel 0, "everything else", and block
    /// acknowledgements on channel 2.
    pub fn channel(&self) -> u8 {
        match self {
            Self::Chat { .. }
            | Self::PlayerPos(_)
            | Self::PlayerItem(_)
            | Self::InventoryAction(_)
            | Self::InventoryFields { .. }
            | Self::NodeMetaFields { .. }
            | Self::Interact { .. }
            | Self::Damage { .. } => 0,
            // channel 2 is "Notifications back to the server"
            Self::GotBlocks { .. } | Self::DeletedBlocks { .. } => 2,
            _ => 1,
        }
    }

    /// Whether Luanti's client sends this command reliably. Everything here
    /// is reliable except `TOSERVER_INIT`, which is why the client resends
    /// it until the server answers, and `TOSERVER_PLAYERPOS`, which is
    /// repeated anyway (verified, same table).
    pub fn reliable(&self) -> bool {
        !matches!(self, Self::Init { .. } | Self::PlayerPos(_))
    }

    /// Encodes the message, command id first.
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        let mut w = Writer::new();
        w.u16(self.command());
        match self {
            Self::Init {
                serialization_version,
                min_protocol,
                max_protocol,
                player_name,
            } => {
                w.u8(*serialization_version);
                w.u16(0); // unused (network compression, never implemented)
                w.u16(*min_protocol);
                w.u16(*max_protocol);
                w.string(player_name)?;
            }
            Self::Init2 { language } => w.string(language)?,
            Self::RequestMedia { names } => {
                let count = u16::try_from(names.len()).map_err(|_| WireError::TooMany)?;
                w.u16(count);
                for name in names {
                    w.string(name.as_bytes())?;
                }
            }
            Self::ClientReady {
                major,
                minor,
                patch,
                version,
                formspec_api,
            } => {
                w.u8(*major);
                w.u8(*minor);
                w.u8(*patch);
                w.u8(0); // reserved
                w.string(version.as_bytes())?;
                w.u16(*formspec_api);
            }
            Self::Chat { message } => w.wide_string(message)?,
            Self::PlayerPos(p) => p.write(&mut w),
            Self::PlayerItem(slot) => w.u16(*slot),
            Self::InventoryAction(action) => w.raw(&action.to_bytes()?),
            Self::Interact {
                action,
                item,
                pointed,
                player,
            } => {
                w.u8(action.to_u8());
                w.u16(*item);
                w.long_string(&pointed.encode())?;
                player.write(&mut w);
            }
            Self::InventoryFields { formname, fields } => {
                w.string(formname.as_bytes())?;
                write_fields(&mut w, fields)?;
            }
            Self::NodeMetaFields {
                pos,
                formname,
                fields,
            } => {
                w.v3s16(*pos);
                w.string(formname.as_bytes())?;
                write_fields(&mut w, fields)?;
            }
            Self::GotBlocks { blocks } | Self::DeletedBlocks { blocks } => {
                let count = u8::try_from(blocks.len()).map_err(|_| WireError::TooMany)?;
                w.u8(count);
                for block in blocks {
                    w.v3s16(*block);
                }
            }
            Self::FirstSrp {
                salt,
                verifier,
                is_empty,
            } => {
                w.string(salt)?;
                w.string(verifier)?;
                w.bool(*is_empty);
            }
            Self::SrpBytesA { bytes_a, based_on } => {
                w.string(bytes_a)?;
                w.u8(match based_on {
                    LoginBase::LegacyHash => 0,
                    LoginBase::Password => 1,
                });
            }
            Self::SrpBytesM { bytes_m } => w.string(bytes_m)?,
            Self::Damage { amount } => w.u16(*amount),
        }
        Ok(w.into_bytes())
    }
}

/// How much text of form fields the server accepts: "640K ought to be enough
/// for anyone" (`pkt_read_formspec_fields`, verified).
pub const MAX_FORM_FIELDS_SIZE: usize = 640 * 1024;

/// Writes `u16 count` and the fields (`string16` name, `u32`-length value).
fn write_fields(w: &mut Writer, fields: &BTreeMap<String, String>) -> Result<(), WireError> {
    let total: usize = fields.iter().map(|(k, v)| k.len() + v.len()).sum();
    if total >= MAX_FORM_FIELDS_SIZE {
        return Err(WireError::TooLarge);
    }
    w.u16(u16::try_from(fields.len()).map_err(|_| WireError::TooMany)?);
    for (name, value) in fields {
        w.string(name.as_bytes())?;
        w.long_string(value.as_bytes())?;
    }
    Ok(())
}

/// How a server wants a player's view lit (`TOCLIENT_SET_LIGHTING`,
/// `Client::handleCommand_SetLighting`). The values are those of Luanti's
/// `set_lighting`; the defaults are what a client uses until it is told.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Lighting {
    /// How dark shadows are, 0 for none.
    pub shadow_intensity: f32,
    /// How strong colors are, 1 as they are.
    pub saturation: f32,
    /// How the view adapts to light and dark.
    pub exposure: AutoExposure,
    /// How strong light shafts are, 0 for none.
    pub volumetric_light_strength: f32,
    /// The color of shadows.
    pub shadow_tint: Color,
    /// How much bright light bleeds into its surroundings.
    pub bloom_intensity: f32,
    /// How much of that bleeding is applied.
    pub bloom_strength_factor: f32,
    /// How far it spreads.
    pub bloom_radius: f32,
    /// The direction shadows fall in, zero to follow the sun.
    pub shadow_direction: V3f,
    /// The brightness, 0 to 255, of each of the 16 map light levels, in
    /// place of the client's own curve.
    pub light_curve: Option<[u8; 16]>,
    /// How much corners are darkened (ambient occlusion), 0 for not at all.
    pub ambient_occlusion_gamma: f32,
}

/// How a view adapts to light and dark (`set_lighting`'s `exposure`).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AutoExposure {
    /// Lower bound of the luminance it adapts to.
    pub luminance_min: f32,
    /// Upper bound of the luminance it adapts to.
    pub luminance_max: f32,
    /// Bias of the exposure.
    pub exposure_correction: f32,
    /// Speed of adapting from dark to bright.
    pub speed_dark_bright: f32,
    /// Speed of adapting from bright to dark.
    pub speed_bright_dark: f32,
    /// How much the middle of the view counts.
    pub center_weight_power: f32,
}

impl Default for AutoExposure {
    fn default() -> Self {
        Self {
            luminance_min: -3.0,
            luminance_max: -3.0,
            exposure_correction: 0.0,
            speed_dark_bright: 1000.0,
            speed_bright_dark: 1000.0,
            center_weight_power: 1.0,
        }
    }
}

impl Default for Lighting {
    fn default() -> Self {
        Self {
            shadow_intensity: 0.0,
            saturation: 1.0,
            exposure: AutoExposure::default(),
            volumetric_light_strength: 0.0,
            shadow_tint: Color {
                a: 255,
                r: 0,
                g: 0,
                b: 0,
            },
            bloom_intensity: 0.05,
            bloom_strength_factor: 1.0,
            bloom_radius: 1.0,
            shadow_direction: V3f::default(),
            light_curve: None,
            ambient_occlusion_gamma: 1.8,
        }
    }
}

impl Lighting {
    // Each version of the protocol added fields at the end, so a shorter
    // message is an older server's and the rest keeps its default.
    fn decode(r: &mut Reader) -> Result<Self, WireError> {
        let mut lighting = Self {
            shadow_intensity: r.f32()?,
            ..Self::default()
        };
        if r.remaining() == 0 {
            return Ok(lighting);
        }
        lighting.saturation = r.f32()?;
        lighting.exposure = AutoExposure {
            luminance_min: r.f32()?,
            luminance_max: r.f32()?,
            exposure_correction: r.f32()?,
            speed_dark_bright: r.f32()?,
            speed_bright_dark: r.f32()?,
            center_weight_power: r.f32()?,
        };
        if r.remaining() == 0 {
            return Ok(lighting);
        }
        lighting.volumetric_light_strength = r.f32()?;
        if r.remaining() == 0 {
            return Ok(lighting);
        }
        lighting.shadow_tint = r.color()?;
        lighting.bloom_intensity = r.f32()?;
        lighting.bloom_strength_factor = r.f32()?;
        lighting.bloom_radius = r.f32()?;
        if r.remaining() == 0 {
            return Ok(lighting);
        }
        lighting.shadow_direction = r.v3f()?;
        if r.remaining() == 0 {
            return Ok(lighting);
        }
        if r.bool()? {
            let mut curve = [0; 16];
            for level in &mut curve {
                *level = r.u8()?;
            }
            lighting.light_curve = Some(curve);
        }
        lighting.ambient_occlusion_gamma = r.f32()?;
        Ok(lighting)
    }

    fn encode(&self, w: &mut Writer) {
        w.f32(self.shadow_intensity);
        w.f32(self.saturation);
        let exposure = &self.exposure;
        for value in [
            exposure.luminance_min,
            exposure.luminance_max,
            exposure.exposure_correction,
            exposure.speed_dark_bright,
            exposure.speed_bright_dark,
            exposure.center_weight_power,
            self.volumetric_light_strength,
        ] {
            w.f32(value);
        }
        w.color(self.shadow_tint);
        w.f32(self.bloom_intensity);
        w.f32(self.bloom_strength_factor);
        w.f32(self.bloom_radius);
        w.v3f(self.shadow_direction);
        w.bool(self.light_curve.is_some());
        for level in self.light_curve.into_iter().flatten() {
            w.u8(level);
        }
        w.f32(self.ambient_occlusion_gamma);
    }
}

/// The server's movement physics (`TOCLIENT_MOVEMENT`), in the order the
/// server writes them (`Server::SendMovement`, verified). All are raw `f32`s;
/// `networkprotocol.h` calls them `f1000`, but the server and client both use
/// plain floats (`handleCommand_Movement`). Speeds are in nodes per second
/// and accelerations in nodes per second squared.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Movement {
    /// `movement_acceleration_default`
    pub acceleration_default: f32,
    /// `movement_acceleration_air`
    pub acceleration_air: f32,
    /// `movement_acceleration_fast`
    pub acceleration_fast: f32,
    /// `movement_speed_walk`
    pub speed_walk: f32,
    /// `movement_speed_crouch`
    pub speed_crouch: f32,
    /// `movement_speed_fast`
    pub speed_fast: f32,
    /// `movement_speed_climb`
    pub speed_climb: f32,
    /// `movement_speed_jump`
    pub speed_jump: f32,
    /// `movement_liquid_fluidity`
    pub liquid_fluidity: f32,
    /// `movement_liquid_fluidity_smooth`
    pub liquid_fluidity_smooth: f32,
    /// `movement_liquid_sink`
    pub liquid_sink: f32,
    /// `movement_gravity`
    pub gravity: f32,
}

impl Movement {
    fn fields(&self) -> [f32; 12] {
        [
            self.acceleration_default,
            self.acceleration_air,
            self.acceleration_fast,
            self.speed_walk,
            self.speed_crouch,
            self.speed_fast,
            self.speed_climb,
            self.speed_jump,
            self.liquid_fluidity,
            self.liquid_fluidity_smooth,
            self.liquid_sink,
            self.gravity,
        ]
    }

    fn from_fields(f: [f32; 12]) -> Self {
        Self {
            acceleration_default: f[0],
            acceleration_air: f[1],
            acceleration_fast: f[2],
            speed_walk: f[3],
            speed_crouch: f[4],
            speed_fast: f[5],
            speed_climb: f[6],
            speed_jump: f[7],
            liquid_fluidity: f[8],
            liquid_fluidity_smooth: f[9],
            liquid_sink: f[10],
            gravity: f[11],
        }
    }
}

/// The kind of a chat message (`ChatMessageType` in `chatmessage.h`,
/// verified).
///
/// Ordinary chat from other players reaches a client as [`Raw`](Self::Raw),
/// already formatted by the server as, for example, `<name> text`: the
/// server's `handleChat` broadcasts a plain `ChatMessage(line)`, whose type
/// is raw. `core.chat_send_player` and `core.chat_send_all` from mods do the
/// same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ChatKind {
    /// Text to show as it is (0).
    Raw,
    /// A normal chat line (1).
    Normal,
    /// A server announcement (2).
    Announce,
    /// A system message, such as the server's answer to a refused message (3).
    System,
}

impl ChatKind {
    /// Converts a wire value; `None` for one Luanti's client would not accept.
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Raw),
            1 => Some(Self::Normal),
            2 => Some(Self::Announce),
            3 => Some(Self::System),
            _ => None,
        }
    }

    /// The wire value.
    pub fn to_u8(self) -> u8 {
        match self {
            Self::Raw => 0,
            Self::Normal => 1,
            Self::Announce => 2,
            Self::System => 3,
        }
    }
}

/// How many internal position units make one node (`BS` in `constants.h`,
/// verified). Positions on the wire are in these units: a player standing
/// at node `(3, 1, 2)` is at about `(30, 10, 20)`.
pub const BS: f32 = 10.0;

/// What a client tells the server about itself, about ten times a second
/// (`TOSERVER_PLAYERPOS`; `writePlayerPos` in `client.cpp` and
/// `Server::process_PlayerPos`, verified).
///
/// Positions and speeds are in [`BS`] units. On the wire the vectors and
/// angles are sent as `i32` hundredths (`value * 100`, truncated toward
/// zero), so a position has 1/1000 node precision.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PlayerPos {
    /// Where the player is (its feet), in [`BS`] units.
    pub position: V3f,
    /// Velocity, in [`BS`] units per second.
    pub speed: V3f,
    /// Looking up or down, in degrees.
    pub pitch: f32,
    /// Looking around, in degrees.
    pub yaw: f32,
    /// Which controls are held, as the server's key bit set.
    pub keys: u32,
    /// Field of view in radians (sent as `fov * 80` in a byte).
    pub fov: f32,
    /// How many blocks around the player the client wants map data for. The
    /// server sends `wanted_range + 1` blocks out at most, and **only
    /// radius 1 until the client says otherwise** (the server starts a
    /// player's range at 0), so this is how a client gets a larger map.
    pub wanted_range: u8,
    /// Whether the camera looks back at the player (third person, front).
    pub camera_inverted: bool,
    /// How fast the player is trying to move, 0 to 1 (clamped by the server).
    pub movement_speed: f32,
    /// Which way, as an angle in degrees relative to the yaw.
    pub movement_direction: f32,
}

impl PlayerPos {
    /// Writes the fields as `writePlayerPos` does.
    fn write(&self, w: &mut Writer) {
        // `value * 100` converted to an integer, as the client does
        let hundredths = |v: f32| (v * 100.0) as i32;
        for v in [self.position, self.speed] {
            w.i32(hundredths(v.x));
            w.i32(hundredths(v.y));
            w.i32(hundredths(v.z));
        }
        w.i32(hundredths(self.pitch));
        w.i32(hundredths(self.yaw));
        w.u32(self.keys);
        w.u8((self.fov * 80.0).clamp(0.0, 255.0) as u8);
        w.u8(self.wanted_range);
        w.bool(self.camera_inverted);
        w.f32(self.movement_speed);
        w.f32(self.movement_direction);
    }
}

/// What an interaction is done to (`PointedThing::serialize` in
/// `pointedthing.cpp`, verified).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PointedThing {
    /// Nothing: the player points at the air.
    Nothing,
    /// A node: the one pointed at, and the empty one in front of the face
    /// that was pointed at (where a placed node goes).
    Node {
        /// The node pointed at.
        under: V3s16,
        /// The node next to it, on the side the player looks at.
        above: V3s16,
    },
    /// An active object, by id.
    Object(u16),
}

impl PointedThing {
    /// The serialized form: `u8 version (0)`, `u8 type`, then a type's
    /// fields (two `v3s16` for a node, a `u16` for an object).
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u8(0);
        match self {
            Self::Nothing => w.u8(0),
            Self::Node { under, above } => {
                w.u8(1);
                w.v3s16(*under);
                w.v3s16(*above);
            }
            Self::Object(id) => {
                w.u8(2);
                w.u16(*id);
            }
        }
        w.into_bytes()
    }

    /// Reads the serialized form. Version other than 0 and unknown types are
    /// errors, as in Luanti.
    pub fn decode(data: &[u8]) -> Result<Self, WireError> {
        let mut r = Reader::new(data);
        if r.u8()? != 0 {
            return Err(WireError::UnsupportedVersion);
        }
        match r.u8()? {
            0 => Ok(Self::Nothing),
            1 => Ok(Self::Node {
                under: r.v3s16()?,
                above: r.v3s16()?,
            }),
            2 => Ok(Self::Object(r.u16()?)),
            _ => Err(WireError::Invalid),
        }
    }
}

/// What an [`ToServer::Interact`] does (`InteractAction` in
/// `networkprotocol.h`, verified).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum InteractAction {
    /// Start digging a node, or punch an object (0).
    StartDigging,
    /// Give up digging (1).
    StopDigging,
    /// Finish digging: the node breaks if the server finds it plausible (2).
    DiggingCompleted,
    /// Place the wielded node or item against a node (3).
    Place,
    /// Use the wielded item on what is pointed at (4).
    Use,
    /// Use the wielded item on nothing, "right click on air" (5).
    Activate,
}

impl InteractAction {
    /// The wire value.
    pub fn to_u8(self) -> u8 {
        match self {
            Self::StartDigging => 0,
            Self::StopDigging => 1,
            Self::DiggingCompleted => 2,
            Self::Place => 3,
            Self::Use => 4,
            Self::Activate => 5,
        }
    }
}

/// One file in a media announcement.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MediaAnnouncement {
    /// File name. Invalid UTF-8 is replaced.
    pub name: String,
    /// SHA-1 of the file's contents.
    pub sha1: [u8; 20],
}

/// A media file as sent by the server.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MediaFile {
    /// File name. Invalid UTF-8 is replaced.
    pub name: String,
    /// The file's contents, decompressed.
    pub data: Vec<u8>,
}

/// One object in a [`ToClient::ActiveObjectRemoveAdd`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AddedObject {
    /// The id the server uses for it from now on.
    pub id: u16,
    /// The object type (`ActiveObjectType`); see
    /// [`ACTIVEOBJECT_TYPE_GENERIC`](crate::object::ACTIVEOBJECT_TYPE_GENERIC).
    pub kind: u8,
    /// The initialization data; read it with
    /// [`ObjectInit::decode`](crate::object::ObjectInit::decode).
    pub init: Vec<u8>,
}

/// One entry in a [`ToClient::ActiveObjectMessages`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ObjectMessage {
    /// The object it is about.
    pub id: u16,
    /// The message; read it with
    /// [`ObjectCommand::decode`](crate::object::ObjectCommand::decode).
    pub data: Vec<u8>,
}

/// What an [`ToClient::UpdatePlayerList`] does with its names
/// (`PlayerListModifer` in `networkprotocol.h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PlayerListKind {
    /// The names are the whole list (0).
    Init,
    /// The names joined (1).
    Add,
    /// The names left (2).
    Remove,
}

impl PlayerListKind {
    /// Converts a wire value; `None` for one Luanti's client ignores.
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Init),
            1 => Some(Self::Add),
            2 => Some(Self::Remove),
            _ => None,
        }
    }

    /// The wire value.
    pub fn to_u8(self) -> u8 {
        match self {
            Self::Init => 0,
            Self::Add => 1,
            Self::Remove => 2,
        }
    }
}

/// `HUD_PARAM_HOTBAR_ITEMCOUNT` (`hud_element.h`): the [`ToClient::HudSetParam`]
/// parameter for how many slots the hotbar has.
pub const HUD_PARAM_HOTBAR_ITEMCOUNT: u16 = 1;
/// `HUD_HOTBAR_ITEMCOUNT_DEFAULT` (`hud_element.h`): the hotbar size until
/// the server says otherwise.
pub const HUD_HOTBAR_ITEMCOUNT_DEFAULT: u8 = 8;
/// `HUD_HOTBAR_ITEMCOUNT_MAX` (`hud_element.h`): the most slots a hotbar has;
/// a larger size from the server is ignored.
pub const HUD_HOTBAR_ITEMCOUNT_MAX: u8 = 32;

/// A message from server to client.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ToClient {
    /// `TOCLIENT_HELLO`: the server's answer to [`ToServer::Init`].
    Hello {
        /// Serialization version the server uses.
        serialization_version: u8,
        /// Protocol version the server uses.
        protocol_version: u16,
        /// Authentication mechanisms the server offers.
        auth_methods: AuthMethods,
    },
    /// `TOCLIENT_AUTH_ACCEPT`: login succeeded.
    AuthAccept {
        /// The world's map seed.
        map_seed: u64,
        /// Recommended interval between client position updates, in seconds.
        send_interval: f32,
        /// Mechanisms usable for sudo mode (changing the password).
        sudo_auth_methods: AuthMethods,
    },
    /// `TOCLIENT_ACCESS_DENIED`: the server refused the login.
    AccessDenied {
        /// Why.
        reason: DenyReason,
        /// Extra text, mainly for [`DenyReason::CustomString`]. Invalid UTF-8
        /// is replaced.
        custom_reason: String,
        /// Whether the client should reconnect.
        reconnect: bool,
    },
    /// `TOCLIENT_SRP_BYTES_S_B`: the server's SRP salt and public value.
    SrpBytesSB {
        /// Salt `s`.
        bytes_s: Vec<u8>,
        /// The server's public ephemeral value `B`.
        bytes_b: Vec<u8>,
    },
    /// `TOCLIENT_ITEMDEF`: the item definitions, decompressed but not yet
    /// parsed.
    ItemDef {
        /// The serialized `ItemDefManager`.
        data: Vec<u8>,
    },
    /// `TOCLIENT_NODEDEF`: the node definitions, decompressed but not yet
    /// parsed.
    NodeDef {
        /// The serialized `NodeDefManager`.
        data: Vec<u8>,
    },
    /// `TOCLIENT_ANNOUNCE_MEDIA`: the files the server has.
    AnnounceMedia {
        /// Every announced file.
        files: Vec<MediaAnnouncement>,
        /// Comma-separated base URLs of remote media servers, possibly empty.
        remote_servers: String,
    },
    /// `TOCLIENT_MEDIA`: one bunch of requested files.
    Media {
        /// How many bunches the whole answer has.
        bunches: u16,
        /// This bunch's index.
        index: u16,
        /// The files in this bunch, decompressed.
        files: Vec<MediaFile>,
    },
    /// `TOCLIENT_HP`: the player's health. (The header comment says one byte;
    /// the handler reads a `u16` and an optional "show damage effect" flag
    /// that defaults to true.)
    Hp {
        /// Health points.
        hp: u16,
        /// Whether to show the damage effect.
        damage_effect: bool,
    },
    /// `TOCLIENT_BREATH`: the player's breath.
    Breath(u16),
    /// `TOCLIENT_MOVE_PLAYER`: the server moves the player, for example a
    /// teleport, a respawn, or a correction after it rejected a move. Raw
    /// `f32`s (the header calls them `f1000`), position in [`BS`] units.
    MovePlayer {
        /// The new position, in [`BS`] units.
        position: V3f,
        /// Pitch in degrees.
        pitch: f32,
        /// Yaw in degrees.
        yaw: f32,
    },
    /// `TOCLIENT_MOVE_PLAYER_REL`: the server moves the player by an amount.
    MovePlayerRel {
        /// What to add to the position, in [`BS`] units.
        delta: V3f,
    },
    /// `TOCLIENT_PRIVILEGES`: the player's full set of privileges.
    Privileges(Vec<String>),
    /// `TOCLIENT_DETACHED_INVENTORY`: a mod's inventory that belongs to no
    /// node or player, which forms refer to as `detached:name`. Layout
    /// (`Server::sendDetachedInventory`, `Client::handleCommand_DetachedInventory`):
    /// `string name`, `u8 keep`; and, if `keep` is set, a `u16` that is the
    /// length of what follows modulo 65536 (kept for 5.0.0 clients, ignored
    /// by Luanti's client) and then the serialized inventory to the end.
    DetachedInventory {
        /// The inventory's name.
        name: String,
        /// The serialized inventory, to apply with
        /// [`Inventory::update`](crate::inventory::Inventory::update), or
        /// `None` if the server removes the inventory.
        data: Option<Vec<u8>>,
    },
    /// `TOCLIENT_HUDADD`: the server puts an element on the screen. The id is
    /// the server's, which later messages name it by.
    HudAdd {
        /// The element's id.
        id: u32,
        /// The element.
        element: HudElement,
    },
    /// `TOCLIENT_HUDRM`: the server takes an element off the screen.
    HudRemove {
        /// The element's id.
        id: u32,
    },
    /// `TOCLIENT_HUDCHANGE`: the server changes one field of an element. A
    /// field this does not know decodes as [`ToClient::Other`], as Luanti's
    /// client ignores it.
    HudChange {
        /// The element's id.
        id: u32,
        /// The field and its new value.
        change: HudChange,
    },
    /// `TOCLIENT_HUD_SET_FLAGS`: which parts of the screen show. Only the
    /// bits of `mask` are set to those of `flags` (`HUD_FLAG_*` in
    /// [`hud`](crate::hud)).
    HudSetFlags {
        /// The new values.
        flags: u32,
        /// Which bits they are for.
        mask: u32,
    },
    /// `TOCLIENT_EYE_OFFSET`: how far the camera is moved from the player's
    /// eyes (`set_eye_offset`), in tenths of a node, turning with the player:
    /// x to the right, y up, z ahead. A server older than 5.8 sends no
    /// `third_front`, which is then `third`.
    EyeOffset {
        /// In the first-person view.
        first: V3f,
        /// In the third-person view.
        third: V3f,
        /// In the view from the front.
        third_front: V3f,
    },
    /// `TOCLIENT_HUD_SET_PARAM`: `u16 param`, then the value as a `u16` length
    /// and bytes (`Client::handleCommand_HudSetParam`). Param 1 is the hotbar
    /// size, a big-endian `s32` ([`HUD_PARAM_HOTBAR_ITEMCOUNT`]).
    HudSetParam {
        /// Which parameter.
        param: u16,
        /// Its value.
        value: Vec<u8>,
    },
    /// `TOCLIENT_BLOCKDATA`: a map block. The block itself is left compressed;
    /// decode it with [`MapBlock::decode_network`](crate::map::MapBlock::decode_network)
    /// only if the map is wanted. A message too short to hold a position, or
    /// with a position beyond the world limit, is ignored by Luanti's client
    /// and decodes as [`ToClient::Other`] here.
    BlockData {
        /// The block's position, in blocks.
        pos: V3s16,
        /// The compressed block and its trailing version byte.
        data: Vec<u8>,
    },
    /// `TOCLIENT_ADDNODE`: one node changed.
    AddNode {
        /// The node's position.
        pos: V3s16,
        /// The new node.
        node: Node,
        /// Whether the node's metadata is kept (otherwise it is cleared).
        keep_metadata: bool,
    },
    /// `TOCLIENT_REMOVENODE`: a node became air.
    RemoveNode {
        /// The node's position.
        pos: V3s16,
    },
    /// `TOCLIENT_CHAT_MESSAGE`: a line of chat.
    ///
    /// The layout is `u8 version (1)`, `u8 type`, wide `sender`, wide
    /// `message`, `u64 timestamp` (Unix seconds). The header comment in
    /// `networkprotocol.h` leaves the timestamp out; `Server::SendChatMessage`
    /// and `handleCommand_ChatMessage` have it. A message with another
    /// version, or a type of 4 or more, is silently dropped by Luanti's
    /// client, so it decodes as [`ToClient::Other`] here.
    ChatMessage {
        /// What kind of message it is.
        kind: ChatKind,
        /// The sender's name. Empty for most messages: see [`ChatKind`].
        sender: String,
        /// The text. It may contain Luanti escape sequences for colors and
        /// translations; [`crate::text::unescape_enriched`] removes them.
        message: String,
        /// When the server sent it, in Unix seconds.
        timestamp: u64,
    },
    /// `TOCLIENT_MOVEMENT`: the server's movement physics.
    Movement(Movement),
    /// `TOCLIENT_TIME_OF_DAY`: `u16 time, f32 speed` (raw float; the header
    /// says `f1000`), verified in `Server::SendTimeOfDay` and
    /// `handleCommand_TimeOfDay`.
    TimeOfDay {
        /// Time of day as sent. Luanti's client takes it modulo 24000.
        time: u16,
        /// Game seconds per real second (`time_speed`).
        speed: f32,
    },
    /// `TOCLIENT_OVERRIDE_DAY_NIGHT_RATIO`: `bool override, u16 ratio`
    /// (`Server::SendOverrideDayNightRatio`): a mod sets how bright the
    /// sunlight is, whatever the time of day.
    DayNightOverride {
        /// Whether the ratio replaces the one of the time of day.
        enabled: bool,
        /// The brightness of sunlight as a fraction of 65536: 0 is night.
        ratio: u16,
    },
    /// `TOCLIENT_SET_LIGHTING`: how the server wants the player's view lit.
    Lighting(Lighting),
    /// `TOCLIENT_CSM_RESTRICTION_FLAGS`: `u64 flags, u32 node range`
    /// (`Server::SendCSMRestrictionFlags`; the header comment lists only a
    /// `u32`, but both ends use a `u64` flag set and a `u32` range).
    CsmRestrictionFlags {
        /// Which client-side-mod features the server forbids.
        flags: u64,
        /// How far from the player client mods may look up nodes.
        node_range: u32,
    },
    /// `TOCLIENT_SHOW_FORMSPEC`: open (or, if the text is empty, close) a
    /// form: a `u32`-length formspec, then a `string16` form name
    /// (`handleCommand_ShowFormSpec`, verified). Parse the text with
    /// [`Formspec::parse`](crate::formspec::Formspec::parse). Invalid UTF-8
    /// is replaced.
    ShowFormspec {
        /// The formspec text.
        formspec: String,
        /// The name to send back with the answer.
        formname: String,
    },
    /// `TOCLIENT_INVENTORY_FORMSPEC`: the formspec of the player's own
    /// inventory screen, a `u32`-length string
    /// (`handleCommand_InventoryFormSpec`).
    InventoryFormspec(String),
    /// `TOCLIENT_FORMSPEC_PREPEND`: text put in front of every formspec that
    /// does not say `no_prepend[]`; a `u16`-length string
    /// (`handleCommand_FormspecPrepend`).
    FormspecPrepend(String),
    /// `TOCLIENT_NODEMETA_CHANGED`: the metadata of some nodes changed. A
    /// `u32`-length zlib-compressed `NodeMetadataList` with absolute
    /// positions, **including entries that are now empty**
    /// (`Server::sendMetadataChanged`, `handleCommand_NodemetaChanged`,
    /// verified). Each entry replaces that node's metadata.
    NodeMetaChanged(Vec<(V3s16, NodeMetadata)>),
    /// `TOCLIENT_INVENTORY`: the player's inventory as text, to apply with
    /// [`Inventory::update`](crate::inventory::Inventory::update). Layout for
    /// protocol 52 and up: a `u32`-length string, then a flag that tells the
    /// client not to play the wield animation (`Server::SendInventory`,
    /// `handleCommand_Inventory`, verified).
    Inventory {
        /// The serialized inventory.
        data: Vec<u8>,
        /// Whether the change should skip the item-swap animation.
        skip_wield_anim: bool,
    },
    /// `TOCLIENT_ACTIVE_OBJECT_REMOVE_ADD`: objects that left and objects that
    /// came into range. Layout: `u16 count, u16 id` per removed, `u16 count`,
    /// then per added `u16 id, u8 type, u32 length, data`
    /// (`handleCommand_ActiveObjectRemoveAdd`, verified).
    ActiveObjectRemoveAdd {
        /// Ids of objects to forget.
        removed: Vec<u16>,
        /// New objects.
        added: Vec<AddedObject>,
    },
    /// `TOCLIENT_ACTIVE_OBJECT_MESSAGES`: `u16 id, u16 length, message`
    /// repeated to the end of the packet (`handleCommand_ActiveObjectMessages`,
    /// verified).
    ActiveObjectMessages(Vec<ObjectMessage>),
    /// `TOCLIENT_UPDATE_PLAYER_LIST`: `u8 kind, u16 count`, then that many
    /// names (`handleCommand_UpdatePlayerList`, verified). A kind Luanti does
    /// not know is read and ignored, so it decodes as [`ToClient::Other`].
    UpdatePlayerList {
        /// What to do with the names.
        kind: PlayerListKind,
        /// The names.
        names: Vec<String>,
    },
    /// `TOCLIENT_ACCEPT_SUDO_MODE`
    AcceptSudoMode,
    /// `TOCLIENT_DENY_SUDO_MODE`
    DenySudoMode,
    /// A command not modeled yet.
    Other {
        /// Its command id.
        command: u16,
        /// Its raw payload after the command id.
        data: Vec<u8>,
    },
}

/// From this protocol on, definitions and media are compressed with zstd (and
/// the media list is laid out differently). Before it, definitions are zlib.
const ZSTD_PROTOCOL: u16 = 48;

/// Item or node definitions, decompressed.
fn definitions(data: &[u8], protocol: u16) -> Result<Vec<u8>, WireError> {
    if protocol < ZSTD_PROTOCOL {
        zlib_decompress(data, MAX_DECOMPRESSED_SIZE)
    } else {
        zstd_decompress(data, MAX_DECOMPRESSED_SIZE)
    }
}

impl ToClient {
    /// Decodes a payload that starts with a command id, as a server of the
    /// latest protocol writes it. See [`decode_for`](Self::decode_for).
    pub fn decode(payload: &[u8]) -> Result<Self, WireError> {
        Self::decode_for(payload, LATEST_PROTOCOL_VERSION)
    }

    /// Decodes a payload as a server speaking `protocol` writes it (the
    /// version in [`ToClient::Hello`]). Some layouts changed within the
    /// versions Ferris Luanti supports.
    ///
    /// Malformed or truncated payloads of known commands return an error.
    pub fn decode_for(payload: &[u8], protocol: u16) -> Result<Self, WireError> {
        let mut r = Reader::new(payload);
        let cmd = r.u16()?;
        match cmd {
            command::TOCLIENT_HELLO => {
                let serialization_version = r.u8()?;
                let _unused_compression = r.u16()?;
                let protocol_version = r.u16()?;
                let auth_methods = AuthMethods(r.u32()?);
                let _unused_username = r.string()?;
                Ok(Self::Hello {
                    serialization_version,
                    protocol_version,
                    auth_methods,
                })
            }
            command::TOCLIENT_AUTH_ACCEPT => {
                let _unused_v3f = (r.f32()?, r.f32()?, r.f32()?);
                let map_seed = r.u64()?;
                let send_interval = r.f32()?; // a raw float, not f1000 (see PROTOCOL.md)
                let sudo_auth_methods = AuthMethods(r.u32()?);
                Ok(Self::AuthAccept {
                    map_seed,
                    send_interval,
                    sudo_auth_methods,
                })
            }
            command::TOCLIENT_ACCESS_DENIED => {
                let reason = DenyReason::from_u8(r.u8()?);
                let custom_reason = String::from_utf8_lossy(r.string()?).into_owned();
                let reconnect = r.bool()?;
                Ok(Self::AccessDenied {
                    reason,
                    custom_reason,
                    reconnect,
                })
            }
            command::TOCLIENT_SRP_BYTES_S_B => {
                let bytes_s = r.string()?.to_vec();
                let bytes_b = r.string()?.to_vec();
                Ok(Self::SrpBytesSB { bytes_s, bytes_b })
            }
            command::TOCLIENT_ITEMDEF => Ok(Self::ItemDef {
                data: definitions(r.long_string()?, protocol)?,
            }),
            command::TOCLIENT_NODEDEF => Ok(Self::NodeDef {
                data: definitions(r.long_string()?, protocol)?,
            }),
            // before protocol 48: a count, then each name with its hash as
            // unpadded base64 (`Server::sendMediaAnnouncement` in 5.10.0)
            command::TOCLIENT_ANNOUNCE_MEDIA if protocol < ZSTD_PROTOCOL => {
                let mut files = Vec::new();
                for _ in 0..r.u16()? {
                    let name = r.text()?;
                    let mut sha1 = [0u8; 20];
                    let hash = STANDARD_NO_PAD
                        .decode(r.string()?)
                        .map_err(|_| WireError::Invalid)?;
                    if hash.len() != sha1.len() {
                        return Err(WireError::Invalid);
                    }
                    sha1.copy_from_slice(&hash);
                    files.push(MediaAnnouncement { name, sha1 });
                }
                let remote_servers = String::from_utf8_lossy(r.string()?).into_owned();
                Ok(Self::AnnounceMedia {
                    files,
                    remote_servers,
                })
            }
            command::TOCLIENT_ANNOUNCE_MEDIA => {
                // protocol 48 and up: a zstd-compressed table of names, then
                // a raw 20 byte hash per name, then the remote servers
                // (`handleCommand_AnnounceMedia`, verified).
                let table = zstd_decompress(r.long_string()?, MAX_DECOMPRESSED_SIZE)?;
                let names = read_string16_array(&table)?;
                // each hash needs 20 bytes, so a bogus count fails here
                // before anything is allocated for it
                if r.remaining() < names.len().saturating_mul(20) {
                    return Err(WireError::Truncated);
                }
                let mut files = Vec::with_capacity(names.len());
                for name in names {
                    let mut sha1 = [0u8; 20];
                    sha1.copy_from_slice(r.take(20)?);
                    files.push(MediaAnnouncement { name, sha1 });
                }
                let remote_servers = String::from_utf8_lossy(r.string()?).into_owned();
                Ok(Self::AnnounceMedia {
                    files,
                    remote_servers,
                })
            }
            command::TOCLIENT_MEDIA => {
                let bunches = r.u16()?;
                let index = r.u16()?;
                let count = r.u32()?;
                // not pre-sized: `count` is untrusted
                let mut files = Vec::new();
                for _ in 0..count {
                    let name = String::from_utf8_lossy(r.string()?).into_owned();
                    let data = r.long_string()?;
                    // compressed from protocol 48
                    let data = if protocol < ZSTD_PROTOCOL {
                        data.to_vec()
                    } else {
                        zstd_decompress(data, MAX_DECOMPRESSED_SIZE)?
                    };
                    files.push(MediaFile { name, data });
                }
                Ok(Self::Media {
                    bunches,
                    index,
                    files,
                })
            }
            command::TOCLIENT_HP => Ok(Self::Hp {
                hp: r.u16()?,
                // absent in servers before 5.6, where the effect always shows
                damage_effect: if r.remaining() > 0 { r.bool()? } else { true },
            }),
            command::TOCLIENT_BREATH => Ok(Self::Breath(r.u16()?)),
            command::TOCLIENT_MOVE_PLAYER => Ok(Self::MovePlayer {
                position: r.v3f()?,
                pitch: r.f32()?,
                yaw: r.f32()?,
            }),
            command::TOCLIENT_MOVE_PLAYER_REL => Ok(Self::MovePlayerRel { delta: r.v3f()? }),
            command::TOCLIENT_PRIVILEGES => {
                let count = r.u16()?;
                let mut privileges = Vec::new();
                for _ in 0..count {
                    privileges.push(r.text()?);
                }
                Ok(Self::Privileges(privileges))
            }
            command::TOCLIENT_DETACHED_INVENTORY => {
                let name = r.text()?;
                if r.bool()? {
                    // the old length of what follows, which the client ignores
                    r.u16()?;
                    Ok(Self::DetachedInventory {
                        name,
                        data: Some(r.rest().to_vec()),
                    })
                } else {
                    Ok(Self::DetachedInventory { name, data: None })
                }
            }
            command::TOCLIENT_HUDADD => Ok(Self::HudAdd {
                id: r.u32()?,
                element: HudElement::read(&mut r, protocol)?,
            }),
            command::TOCLIENT_HUDRM => Ok(Self::HudRemove { id: r.u32()? }),
            command::TOCLIENT_HUDCHANGE => {
                let id = r.u32()?;
                Ok(match HudChange::read(&mut r, protocol)? {
                    Some(change) => Self::HudChange { id, change },
                    None => Self::Other {
                        command: cmd,
                        data: payload[2..].to_vec(),
                    },
                })
            }
            command::TOCLIENT_HUD_SET_FLAGS => Ok(Self::HudSetFlags {
                flags: r.u32()?,
                mask: r.u32()?,
            }),
            command::TOCLIENT_EYE_OFFSET => {
                let (first, third) = (r.v3f()?, r.v3f()?);
                let third_front = if r.remaining() > 0 { r.v3f()? } else { third };
                Ok(Self::EyeOffset {
                    first,
                    third,
                    third_front,
                })
            }
            command::TOCLIENT_HUD_SET_PARAM => Ok(Self::HudSetParam {
                param: r.u16()?,
                value: r.string()?.to_vec(),
            }),
            command::TOCLIENT_BLOCKDATA => {
                // under 6 bytes (no room for a position) and out-of-range
                // positions are ignored, not errors (`handleCommand_BlockData`)
                let ignored = Self::Other {
                    command: cmd,
                    data: payload[2..].to_vec(),
                };
                let Ok(pos) = r.v3s16() else {
                    return Ok(ignored);
                };
                if block_over_limit(pos) {
                    return Ok(ignored);
                }
                Ok(Self::BlockData {
                    pos,
                    data: r.rest().to_vec(),
                })
            }
            command::TOCLIENT_ADDNODE => {
                let pos = r.v3s16()?;
                let node = Node {
                    content: r.u16()?,
                    param1: r.u8()?,
                    param2: r.u8()?,
                };
                Ok(Self::AddNode {
                    pos,
                    node,
                    keep_metadata: r.bool()?,
                })
            }
            command::TOCLIENT_REMOVENODE => Ok(Self::RemoveNode { pos: r.v3s16()? }),
            command::TOCLIENT_CHAT_MESSAGE => {
                let version = r.u8()?;
                let kind = r.u8()?;
                // Luanti drops such a message without reading further
                let (1, Some(kind)) = (version, ChatKind::from_u8(kind)) else {
                    return Ok(Self::Other {
                        command: cmd,
                        data: payload[2..].to_vec(),
                    });
                };
                Ok(Self::ChatMessage {
                    kind,
                    sender: r.wide_string()?,
                    message: r.wide_string()?,
                    timestamp: r.u64()?,
                })
            }
            command::TOCLIENT_MOVEMENT => {
                let mut f = [0.0; 12];
                for slot in &mut f {
                    *slot = r.f32()?;
                }
                Ok(Self::Movement(Movement::from_fields(f)))
            }
            command::TOCLIENT_TIME_OF_DAY => Ok(Self::TimeOfDay {
                time: r.u16()?,
                speed: r.f32()?,
            }),
            command::TOCLIENT_OVERRIDE_DAY_NIGHT_RATIO => Ok(Self::DayNightOverride {
                enabled: r.bool()?,
                ratio: r.u16()?,
            }),
            command::TOCLIENT_SET_LIGHTING => Ok(Self::Lighting(Lighting::decode(&mut r)?)),
            command::TOCLIENT_CSM_RESTRICTION_FLAGS => Ok(Self::CsmRestrictionFlags {
                flags: r.u64()?,
                node_range: r.u32()?,
            }),
            command::TOCLIENT_SHOW_FORMSPEC => Ok(Self::ShowFormspec {
                formspec: String::from_utf8_lossy(r.long_string()?).into_owned(),
                formname: r.text()?,
            }),
            command::TOCLIENT_INVENTORY_FORMSPEC => Ok(Self::InventoryFormspec(
                String::from_utf8_lossy(r.long_string()?).into_owned(),
            )),
            command::TOCLIENT_FORMSPEC_PREPEND => Ok(Self::FormspecPrepend(r.text()?)),
            command::TOCLIENT_NODEMETA_CHANGED => {
                // the header comment says "compressed"; the handler inflates
                // zlib. Luanti ignores a packet of 0 bytes (`getSize() < 1`).
                let raw = zlib_decompress(r.long_string()?, MAX_DECOMPRESSED_SIZE)?;
                let (entries, _) = read_list(&raw, MetaPositions::Absolute)?;
                Ok(Self::NodeMetaChanged(entries))
            }
            // before protocol 52 the text is all there is
            command::TOCLIENT_INVENTORY if protocol < 52 => Ok(Self::Inventory {
                data: r.rest().to_vec(),
                skip_wield_anim: false,
            }),
            command::TOCLIENT_INVENTORY => Ok(Self::Inventory {
                data: r.long_string()?.to_vec(),
                skip_wield_anim: r.bool()?,
            }),
            command::TOCLIENT_ACTIVE_OBJECT_REMOVE_ADD => {
                // counts are untrusted, so nothing is pre-sized
                let mut removed = Vec::new();
                for _ in 0..r.u16()? {
                    removed.push(r.u16()?);
                }
                let mut added = Vec::new();
                for _ in 0..r.u16()? {
                    added.push(AddedObject {
                        id: r.u16()?,
                        kind: r.u8()?,
                        init: r.long_string()?.to_vec(),
                    });
                }
                Ok(Self::ActiveObjectRemoveAdd { removed, added })
            }
            command::TOCLIENT_ACTIVE_OBJECT_MESSAGES => {
                let mut messages = Vec::new();
                while r.remaining() > 0 {
                    messages.push(ObjectMessage {
                        id: r.u16()?,
                        data: r.string()?.to_vec(),
                    });
                }
                Ok(Self::ActiveObjectMessages(messages))
            }
            command::TOCLIENT_UPDATE_PLAYER_LIST => {
                let Some(kind) = PlayerListKind::from_u8(r.u8()?) else {
                    return Ok(Self::Other {
                        command: cmd,
                        data: payload[2..].to_vec(),
                    });
                };
                let mut names = Vec::new();
                for _ in 0..r.u16()? {
                    names.push(r.text()?);
                }
                Ok(Self::UpdatePlayerList { kind, names })
            }
            command::TOCLIENT_ACCEPT_SUDO_MODE => Ok(Self::AcceptSudoMode),
            command::TOCLIENT_DENY_SUDO_MODE => Ok(Self::DenySudoMode),
            command => Ok(Self::Other {
                command,
                data: r.rest().to_vec(),
            }),
        }
    }
}

impl ToClient {
    /// The command id of this message.
    pub fn command(&self) -> u16 {
        match self {
            Self::Hello { .. } => command::TOCLIENT_HELLO,
            Self::AuthAccept { .. } => command::TOCLIENT_AUTH_ACCEPT,
            Self::AccessDenied { .. } => command::TOCLIENT_ACCESS_DENIED,
            Self::SrpBytesSB { .. } => command::TOCLIENT_SRP_BYTES_S_B,
            Self::ItemDef { .. } => command::TOCLIENT_ITEMDEF,
            Self::NodeDef { .. } => command::TOCLIENT_NODEDEF,
            Self::AnnounceMedia { .. } => command::TOCLIENT_ANNOUNCE_MEDIA,
            Self::Media { .. } => command::TOCLIENT_MEDIA,
            Self::Hp { .. } => command::TOCLIENT_HP,
            Self::Breath(_) => command::TOCLIENT_BREATH,
            Self::MovePlayer { .. } => command::TOCLIENT_MOVE_PLAYER,
            Self::MovePlayerRel { .. } => command::TOCLIENT_MOVE_PLAYER_REL,
            Self::Privileges(_) => command::TOCLIENT_PRIVILEGES,
            Self::DetachedInventory { .. } => command::TOCLIENT_DETACHED_INVENTORY,
            Self::HudAdd { .. } => command::TOCLIENT_HUDADD,
            Self::HudRemove { .. } => command::TOCLIENT_HUDRM,
            Self::HudChange { .. } => command::TOCLIENT_HUDCHANGE,
            Self::HudSetFlags { .. } => command::TOCLIENT_HUD_SET_FLAGS,
            Self::HudSetParam { .. } => command::TOCLIENT_HUD_SET_PARAM,
            Self::EyeOffset { .. } => command::TOCLIENT_EYE_OFFSET,
            Self::BlockData { .. } => command::TOCLIENT_BLOCKDATA,
            Self::AddNode { .. } => command::TOCLIENT_ADDNODE,
            Self::RemoveNode { .. } => command::TOCLIENT_REMOVENODE,
            Self::ChatMessage { .. } => command::TOCLIENT_CHAT_MESSAGE,
            Self::Movement(_) => command::TOCLIENT_MOVEMENT,
            Self::TimeOfDay { .. } => command::TOCLIENT_TIME_OF_DAY,
            Self::DayNightOverride { .. } => command::TOCLIENT_OVERRIDE_DAY_NIGHT_RATIO,
            Self::Lighting(_) => command::TOCLIENT_SET_LIGHTING,
            Self::CsmRestrictionFlags { .. } => command::TOCLIENT_CSM_RESTRICTION_FLAGS,
            Self::ShowFormspec { .. } => command::TOCLIENT_SHOW_FORMSPEC,
            Self::InventoryFormspec(_) => command::TOCLIENT_INVENTORY_FORMSPEC,
            Self::FormspecPrepend(_) => command::TOCLIENT_FORMSPEC_PREPEND,
            Self::NodeMetaChanged(_) => command::TOCLIENT_NODEMETA_CHANGED,
            Self::Inventory { .. } => command::TOCLIENT_INVENTORY,
            Self::ActiveObjectRemoveAdd { .. } => command::TOCLIENT_ACTIVE_OBJECT_REMOVE_ADD,
            Self::ActiveObjectMessages(_) => command::TOCLIENT_ACTIVE_OBJECT_MESSAGES,
            Self::UpdatePlayerList { .. } => command::TOCLIENT_UPDATE_PLAYER_LIST,
            Self::AcceptSudoMode => command::TOCLIENT_ACCEPT_SUDO_MODE,
            Self::DenySudoMode => command::TOCLIENT_DENY_SUDO_MODE,
            Self::Other { command, .. } => *command,
        }
    }

    /// Encodes the message the way a server would send it, command id first.
    ///
    /// Ferris Luanti is a client, so this exists for tests and for fake servers:
    /// decoding what this produces gives the message back
    /// (`decode(encode(m)) == m`), which the tests check on random messages.
    /// Fields the client ignores are written as zero or empty.
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        use crate::compress::zstd_compress;
        let mut w = Writer::new();
        w.u16(self.command());
        match self {
            Self::Hello {
                serialization_version,
                protocol_version,
                auth_methods,
            } => {
                w.u8(*serialization_version);
                w.u16(0); // unused
                w.u16(*protocol_version);
                w.u32(auth_methods.0);
                w.string(b"")?; // unused
            }
            Self::AuthAccept {
                map_seed,
                send_interval,
                sudo_auth_methods,
            } => {
                w.v3f(Default::default()); // unused
                w.u64(*map_seed);
                w.f32(*send_interval);
                w.u32(sudo_auth_methods.0);
            }
            Self::AccessDenied {
                reason,
                custom_reason,
                reconnect,
            } => {
                w.u8(reason.to_u8());
                w.string(custom_reason.as_bytes())?;
                w.bool(*reconnect);
            }
            Self::SrpBytesSB { bytes_s, bytes_b } => {
                w.string(bytes_s)?;
                w.string(bytes_b)?;
            }
            Self::ItemDef { data } | Self::NodeDef { data } => {
                w.long_string(&zstd_compress(data))?;
            }
            Self::AnnounceMedia {
                files,
                remote_servers,
            } => {
                let mut table = Writer::new();
                table.u32(u32::try_from(files.len()).map_err(|_| WireError::TooMany)?);
                for file in files {
                    let len =
                        u16::try_from(file.name.len()).map_err(|_| WireError::StringTooLong)?;
                    table.u16(len);
                }
                for file in files {
                    table.raw(file.name.as_bytes());
                }
                w.long_string(&zstd_compress(&table.into_bytes()))?;
                for file in files {
                    w.raw(&file.sha1);
                }
                w.string(remote_servers.as_bytes())?;
            }
            Self::Media {
                bunches,
                index,
                files,
            } => {
                w.u16(*bunches);
                w.u16(*index);
                w.u32(u32::try_from(files.len()).map_err(|_| WireError::TooMany)?);
                for file in files {
                    w.string(file.name.as_bytes())?;
                    w.long_string(&zstd_compress(&file.data))?;
                }
            }
            Self::Hp { hp, damage_effect } => {
                w.u16(*hp);
                w.bool(*damage_effect);
            }
            Self::Breath(b) => w.u16(*b),
            Self::MovePlayer {
                position,
                pitch,
                yaw,
            } => {
                w.v3f(*position);
                w.f32(*pitch);
                w.f32(*yaw);
            }
            Self::MovePlayerRel { delta } => w.v3f(*delta),
            Self::Privileges(list) => {
                w.u16(u16::try_from(list.len()).map_err(|_| WireError::TooMany)?);
                for privilege in list {
                    w.string(privilege.as_bytes())?;
                }
            }
            Self::DetachedInventory { name, data } => {
                w.string(name.as_bytes())?;
                match data {
                    Some(data) => {
                        w.bool(true);
                        // the length is only kept for old clients, and wraps
                        w.u16(data.len() as u16);
                        w.raw(data);
                    }
                    None => w.bool(false),
                }
            }
            Self::HudAdd { id, element } => {
                w.u32(*id);
                element.write(&mut w)?;
            }
            Self::HudRemove { id } => w.u32(*id),
            Self::HudChange { id, change } => {
                w.u32(*id);
                change.write(&mut w)?;
            }
            Self::HudSetFlags { flags, mask } => {
                w.u32(*flags);
                w.u32(*mask);
            }
            Self::EyeOffset {
                first,
                third,
                third_front,
            } => {
                for offset in [first, third, third_front] {
                    w.v3f(*offset);
                }
            }
            Self::HudSetParam { param, value } => {
                w.u16(*param);
                w.string(value)?;
            }
            Self::BlockData { pos, data } => {
                w.v3s16(*pos);
                w.raw(data);
            }
            Self::AddNode {
                pos,
                node,
                keep_metadata,
            } => {
                w.v3s16(*pos);
                w.u16(node.content);
                w.u8(node.param1);
                w.u8(node.param2);
                w.bool(*keep_metadata);
            }
            Self::RemoveNode { pos } => w.v3s16(*pos),
            Self::ChatMessage {
                kind,
                sender,
                message,
                timestamp,
            } => {
                w.u8(1);
                w.u8(kind.to_u8());
                w.wide_string(sender)?;
                w.wide_string(message)?;
                w.u64(*timestamp);
            }
            Self::Movement(m) => {
                for f in m.fields() {
                    w.f32(f);
                }
            }
            Self::DayNightOverride { enabled, ratio } => {
                w.bool(*enabled);
                w.u16(*ratio);
            }
            Self::Lighting(lighting) => lighting.encode(&mut w),
            Self::TimeOfDay { time, speed } => {
                w.u16(*time);
                w.f32(*speed);
            }
            Self::CsmRestrictionFlags { flags, node_range } => {
                w.u64(*flags);
                w.u32(*node_range);
            }
            Self::ShowFormspec { formspec, formname } => {
                w.long_string(formspec.as_bytes())?;
                w.string(formname.as_bytes())?;
            }
            Self::InventoryFormspec(f) => w.long_string(f.as_bytes())?,
            Self::FormspecPrepend(f) => w.string(f.as_bytes())?,
            Self::NodeMetaChanged(entries) => {
                let raw = write_list(entries, MetaPositions::Absolute)?;
                w.long_string(&crate::compress::zlib_compress(&raw))?;
            }
            Self::Inventory {
                data,
                skip_wield_anim,
            } => {
                w.long_string(data)?;
                w.bool(*skip_wield_anim);
            }
            Self::ActiveObjectRemoveAdd { removed, added } => {
                w.u16(u16::try_from(removed.len()).map_err(|_| WireError::TooMany)?);
                for id in removed {
                    w.u16(*id);
                }
                w.u16(u16::try_from(added.len()).map_err(|_| WireError::TooMany)?);
                for o in added {
                    w.u16(o.id);
                    w.u8(o.kind);
                    w.long_string(&o.init)?;
                }
            }
            Self::ActiveObjectMessages(messages) => {
                for m in messages {
                    w.u16(m.id);
                    w.string(&m.data)?;
                }
            }
            Self::UpdatePlayerList { kind, names } => {
                w.u8(kind.to_u8());
                w.u16(u16::try_from(names.len()).map_err(|_| WireError::TooMany)?);
                for n in names {
                    w.string(n.as_bytes())?;
                }
            }
            Self::AcceptSudoMode | Self::DenySudoMode => {}
            Self::Other { data, .. } => w.raw(data),
        }
        Ok(w.into_bytes())
    }
}

/// Reads Luanti's `string16array`: `u32 count`, that many `u16` lengths, then
/// the contents back to back (`deserializeString16Array`, verified).
fn read_string16_array(data: &[u8]) -> Result<Vec<String>, WireError> {
    let mut r = Reader::new(data);
    let count = r.u32()? as usize;
    // every entry needs a two byte length, so a bogus count fails before
    // anything is allocated for it
    if r.remaining() < count.saturating_mul(2) {
        return Err(WireError::Truncated);
    }
    let mut lengths = Vec::with_capacity(count);
    for _ in 0..count {
        lengths.push(usize::from(r.u16()?));
    }
    let mut names = Vec::with_capacity(count);
    for len in lengths {
        names.push(String::from_utf8_lossy(r.take(len)?).into_owned());
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    /// A payload built as a server before 5.13 writes it.
    fn payload(command: u16, body: impl FnOnce(&mut crate::wire::Writer)) -> Vec<u8> {
        let mut w = crate::wire::Writer::new();
        w.u16(command);
        body(&mut w);
        w.into_bytes()
    }

    /// Decodes with that protocol; every shorter cut is an error, not a panic.
    fn decoded(bytes: &[u8], protocol: u16) -> ToClient {
        for cut in 2..bytes.len() {
            let _ = ToClient::decode_for(&bytes[..cut], protocol);
        }
        ToClient::decode_for(bytes, protocol).unwrap()
    }

    #[test]
    fn definitions_are_zlib_before_protocol_48() {
        use crate::compress::{zlib_compress, zstd_compress};
        let data = b"the definitions".to_vec();
        for (command, expected) in [
            (
                command::TOCLIENT_ITEMDEF,
                ToClient::ItemDef { data: data.clone() },
            ),
            (
                command::TOCLIENT_NODEDEF,
                ToClient::NodeDef { data: data.clone() },
            ),
        ] {
            let old = payload(command, |w| w.long_string(&zlib_compress(&data)).unwrap());
            let new = payload(command, |w| w.long_string(&zstd_compress(&data)).unwrap());
            assert_eq!(decoded(&old, 46), expected);
            assert_eq!(decoded(&old, 47), expected);
            assert_eq!(decoded(&new, 48), expected);
            assert!(ToClient::decode_for(&old, 48).is_err());
            assert!(ToClient::decode_for(&new, 47).is_err());
            // without a version, the latest is meant
            assert_eq!(ToClient::decode(&new).unwrap(), expected);
        }
    }

    #[test]
    fn media_before_protocol_48_is_listed_and_sent_uncompressed() {
        // base64 of the bytes 0..20, as Luanti writes it: not padded
        let hash = "AAECAwQFBgcICQoLDA0ODxAREhM";
        let announce = payload(command::TOCLIENT_ANNOUNCE_MEDIA, |w| {
            w.u16(2);
            for name in ["a.png", "b.ogg"] {
                w.string(name.as_bytes()).unwrap();
                w.string(hash.as_bytes()).unwrap();
            }
            w.string(b"http://example.invalid/").unwrap();
        });
        let sha1: [u8; 20] = std::array::from_fn(|i| i as u8);
        let file = |name: &str| MediaAnnouncement {
            name: name.into(),
            sha1,
        };
        assert_eq!(
            decoded(&announce, 46),
            ToClient::AnnounceMedia {
                files: vec![file("a.png"), file("b.ogg")],
                remote_servers: "http://example.invalid/".into(),
            }
        );
        for bad in ["not base64!", "AAEC"] {
            let announce = payload(command::TOCLIENT_ANNOUNCE_MEDIA, |w| {
                w.u16(1);
                w.string(b"a.png").unwrap();
                w.string(bad.as_bytes()).unwrap();
                w.string(b"").unwrap();
            });
            assert!(ToClient::decode_for(&announce, 46).is_err(), "{bad}");
        }

        let media = payload(command::TOCLIENT_MEDIA, |w| {
            w.u16(1);
            w.u16(0);
            w.u32(1);
            w.string(b"a.png").unwrap();
            w.long_string(b"raw bytes").unwrap();
        });
        assert_eq!(
            decoded(&media, 47),
            ToClient::Media {
                bunches: 1,
                index: 0,
                files: vec![MediaFile {
                    name: "a.png".into(),
                    data: b"raw bytes".to_vec(),
                }],
            }
        );
        assert!(ToClient::decode_for(&media, 48).is_err());
    }

    #[test]
    fn the_inventory_is_bare_before_protocol_52() {
        let bare = payload(command::TOCLIENT_INVENTORY, |w| w.raw(b"EndInventory\n"));
        assert_eq!(
            decoded(&bare, 51),
            ToClient::Inventory {
                data: b"EndInventory\n".to_vec(),
                skip_wield_anim: false,
            }
        );
        assert!(ToClient::decode_for(&bare, 52).is_err());
    }

    use super::*;
    use crate::hud::HudKind;
    use crate::wire::V2f;

    // Test vectors are written by hand from the layouts in networkprotocol.h.

    #[test]
    fn init_encoding() {
        let msg = ToServer::Init {
            serialization_version: 29,
            min_protocol: 37,
            max_protocol: 54,
            player_name: b"alice".to_vec(),
        };
        assert_eq!(
            msg.encode().unwrap(),
            [
                0x00, 0x02, // command
                29,   // serialization version
                0, 0, // unused
                0, 37, // min protocol
                0, 54, // max protocol
                0, 5, b'a', b'l', b'i', b'c', b'e', // name
            ]
        );
    }

    #[test]
    fn init_helper_asks_for_5_10_to_the_latest() {
        assert_eq!(
            ToServer::init("bob").encode().unwrap(),
            [0x00, 0x02, 29, 0, 0, 0, 46, 0, 54, 0, 3, b'b', b'o', b'b']
        );
    }

    #[test]
    fn delivery_matches_luanti_command_table() {
        let all = [
            ToServer::init("a"),
            ToServer::Init2 { language: vec![] },
            ToServer::FirstSrp {
                salt: vec![],
                verifier: vec![],
                is_empty: true,
            },
            ToServer::SrpBytesA {
                bytes_a: vec![],
                based_on: LoginBase::Password,
            },
            ToServer::SrpBytesM { bytes_m: vec![] },
        ];
        for m in &all {
            assert_eq!(m.channel(), 1, "{m:?}");
            // only TOSERVER_INIT is unreliable
            assert_eq!(m.reliable(), m.command() != command::TOSERVER_INIT, "{m:?}");
        }
    }

    #[test]
    fn init2_encoding() {
        assert_eq!(
            ToServer::Init2 {
                language: b"en".to_vec()
            }
            .encode()
            .unwrap(),
            [0x00, 0x11, 0, 2, b'e', b'n']
        );
        assert_eq!(
            ToServer::Init2 { language: vec![] }.encode().unwrap(),
            [0x00, 0x11, 0, 0]
        );
    }

    #[test]
    fn srp_encodings() {
        assert_eq!(
            ToServer::FirstSrp {
                salt: vec![1, 2],
                verifier: vec![3],
                is_empty: false
            }
            .encode()
            .unwrap(),
            [0x00, 0x50, 0, 2, 1, 2, 0, 1, 3, 0]
        );
        assert_eq!(
            ToServer::SrpBytesA {
                bytes_a: vec![9, 8, 7],
                based_on: LoginBase::Password
            }
            .encode()
            .unwrap(),
            [0x00, 0x51, 0, 3, 9, 8, 7, 1]
        );
        assert_eq!(
            ToServer::SrpBytesA {
                bytes_a: vec![],
                based_on: LoginBase::LegacyHash
            }
            .encode()
            .unwrap(),
            [0x00, 0x51, 0, 0, 0]
        );
        assert_eq!(
            ToServer::SrpBytesM {
                bytes_m: vec![5, 6]
            }
            .encode()
            .unwrap(),
            [0x00, 0x52, 0, 2, 5, 6]
        );
    }

    #[test]
    fn oversized_strings_fail_to_encode() {
        let msg = ToServer::Init {
            serialization_version: 29,
            min_protocol: 37,
            max_protocol: 54,
            player_name: vec![b'a'; 0x10000],
        };
        assert_eq!(msg.encode(), Err(WireError::StringTooLong));
    }

    fn hello() -> Vec<u8> {
        vec![
            0x00, 0x02, // command
            29,   // serialization version
            0, 0, // unused
            0, 54, // protocol version
            0, 0, 0, 6, // SRP | FIRST_SRP
            0, 0, // unused username (empty)
        ]
    }

    fn auth_accept() -> Vec<u8> {
        let mut v = vec![0x00, 0x03];
        v.extend_from_slice(&[0; 12]); // unused v3f
        v.extend_from_slice(&0x0102_0304_0506_0708u64.to_be_bytes());
        v.extend_from_slice(&0.09f32.to_be_bytes()); // 0.09s, as the server sends it (raw f32)
        v.extend_from_slice(&2u32.to_be_bytes()); // SRP
        v
    }

    fn access_denied() -> Vec<u8> {
        vec![0x00, 0x0a, 10, 0, 3, b'b', b'y', b'e', 1]
    }

    fn srp_s_b() -> Vec<u8> {
        vec![0x00, 0x60, 0, 2, 0xaa, 0xbb, 0, 1, 0xcc]
    }

    #[test]
    fn decodes_hello() {
        match ToClient::decode(&hello()).unwrap() {
            ToClient::Hello {
                serialization_version,
                protocol_version,
                auth_methods,
            } => {
                assert_eq!(serialization_version, 29);
                assert_eq!(protocol_version, 54);
                assert!(auth_methods.contains(AuthMethods::SRP));
                assert!(auth_methods.contains(AuthMethods::FIRST_SRP));
                assert!(!auth_methods.contains(AuthMethods::LEGACY_PASSWORD));
            }
            other => panic!("wrong message: {other:?}"),
        }
    }

    #[test]
    fn decodes_auth_accept() {
        match ToClient::decode(&auth_accept()).unwrap() {
            ToClient::AuthAccept {
                map_seed,
                send_interval,
                sudo_auth_methods,
            } => {
                assert_eq!(map_seed, 0x0102_0304_0506_0708);
                assert!((send_interval - 0.09).abs() < 1e-6);
                assert_eq!(sudo_auth_methods, AuthMethods::SRP);
            }
            other => panic!("wrong message: {other:?}"),
        }
    }

    #[test]
    fn decodes_access_denied() {
        assert_eq!(
            ToClient::decode(&access_denied()).unwrap(),
            ToClient::AccessDenied {
                reason: DenyReason::CustomString,
                custom_reason: "bye".into(),
                reconnect: true
            }
        );
    }

    #[test]
    fn decodes_srp_s_b() {
        assert_eq!(
            ToClient::decode(&srp_s_b()).unwrap(),
            ToClient::SrpBytesSB {
                bytes_s: vec![0xaa, 0xbb],
                bytes_b: vec![0xcc]
            }
        );
    }

    #[test]
    fn decodes_sudo_mode_and_unknown_commands() {
        assert_eq!(ToClient::decode(&[0, 4]).unwrap(), ToClient::AcceptSudoMode);
        assert_eq!(ToClient::decode(&[0, 5]).unwrap(), ToClient::DenySudoMode);
        assert_eq!(
            ToClient::decode(&[0x00, 0x3f, 1, 2, 3]).unwrap(),
            ToClient::Other {
                command: 0x3f,
                data: vec![1, 2, 3]
            }
        );
    }

    #[test]
    fn every_truncation_of_a_known_message_is_an_error() {
        for msg in [hello(), auth_accept(), access_denied(), srp_s_b()] {
            for len in 0..msg.len() {
                assert_eq!(
                    ToClient::decode(&msg[..len]),
                    Err(WireError::Truncated),
                    "command {:02x?} cut to {len}",
                    &msg[..2.min(msg.len())]
                );
            }
            assert!(ToClient::decode(&msg).is_ok());
        }
    }

    #[test]
    fn trailing_bytes_are_ignored() {
        let mut msg = hello();
        msg.extend_from_slice(&[9, 9, 9]);
        assert!(matches!(
            ToClient::decode(&msg),
            Ok(ToClient::Hello {
                protocol_version: 54,
                ..
            })
        ));
    }

    #[test]
    fn deny_reasons_roundtrip() {
        for v in 0..=255u8 {
            assert_eq!(DenyReason::from_u8(v).to_u8(), v);
        }
        assert_eq!(DenyReason::from_u8(0), DenyReason::WrongPassword);
        assert_eq!(DenyReason::from_u8(12), DenyReason::Crash);
        assert_eq!(DenyReason::from_u8(13), DenyReason::Unknown(13));
    }

    #[test]
    fn invalid_utf8_reason_is_replaced_not_fatal() {
        let msg = [0x00, 0x0a, 10, 0, 2, 0xff, 0xfe, 0];
        match ToClient::decode(&msg).unwrap() {
            ToClient::AccessDenied {
                custom_reason,
                reconnect,
                ..
            } => {
                assert!(custom_reason.contains('\u{fffd}'));
                assert!(!reconnect);
            }
            other => panic!("wrong message: {other:?}"),
        }
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        // deterministic xorshift so failures reproduce
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..5000 {
            let len = (next() % 40) as usize;
            let mut bytes: Vec<u8> = (0..len).map(|_| next() as u8).collect();
            // bias the command id toward known commands
            if bytes.len() >= 2 {
                bytes[0] = 0;
                bytes[1] = [
                    0x02, 0x03, 0x04, 0x05, 0x0a, 0x60, 0x3a, 0x38, 0x3c, 0x3d, 0x29, 0x2a, 0x45,
                    0x2f, 0x20, 0x21, 0x22, 0x33, 0x34, 0x41, 0x4e, 0x5d,
                ][(next() % 22) as usize];
            }
            let _ = ToClient::decode(&bytes);
        }
    }

    // ---- content messages -------------------------------------------------

    use crate::compress::zstd_compress;

    fn long(bytes: &[u8]) -> Vec<u8> {
        let mut v = (bytes.len() as u32).to_be_bytes().to_vec();
        v.extend_from_slice(bytes);
        v
    }

    fn string16_array(names: &[&str]) -> Vec<u8> {
        let mut v = (names.len() as u32).to_be_bytes().to_vec();
        for n in names {
            v.extend_from_slice(&(n.len() as u16).to_be_bytes());
        }
        for n in names {
            v.extend_from_slice(n.as_bytes());
        }
        v
    }

    fn announce(names: &[&str], hashes: &[[u8; 20]], url: &str) -> Vec<u8> {
        let mut v = vec![0x00, 0x3c];
        v.extend(long(&zstd_compress(&string16_array(names))));
        for h in hashes {
            v.extend_from_slice(h);
        }
        v.extend_from_slice(&(url.len() as u16).to_be_bytes());
        v.extend_from_slice(url.as_bytes());
        v
    }

    #[test]
    fn request_media_and_client_ready_encoding() {
        assert_eq!(
            ToServer::RequestMedia {
                names: vec!["a.png".into(), "b".into()]
            }
            .encode()
            .unwrap(),
            [
                0x00, 0x40, 0, 2, 0, 5, b'a', b'.', b'p', b'n', b'g', 0, 1, b'b'
            ]
        );
        assert_eq!(
            ToServer::ClientReady {
                major: 1,
                minor: 2,
                patch: 3,
                version: "fe".into(),
                formspec_api: 7,
            }
            .encode()
            .unwrap(),
            [0x00, 0x43, 1, 2, 3, 0, 0, 2, b'f', b'e', 0, 7]
        );
        assert_eq!(ToServer::RequestMedia { names: vec![] }.channel(), 1);
        assert!(
            ToServer::ClientReady {
                major: 0,
                minor: 0,
                patch: 0,
                version: String::new(),
                formspec_api: 1
            }
            .reliable()
        );
    }

    #[test]
    fn too_many_media_requests_is_an_error() {
        let msg = ToServer::RequestMedia {
            names: vec![String::new(); 65536],
        };
        assert_eq!(msg.encode(), Err(WireError::TooMany));
    }

    #[test]
    fn definitions_are_decompressed() {
        for (cmd, item) in [(0x3d, true), (0x3a, false)] {
            let mut p = vec![0x00, cmd];
            p.extend(long(&zstd_compress(b"serialized defs")));
            let got = ToClient::decode(&p).unwrap();
            let want = b"serialized defs".to_vec();
            assert_eq!(
                got,
                if item {
                    ToClient::ItemDef { data: want }
                } else {
                    ToClient::NodeDef { data: want }
                }
            );
        }
    }

    #[test]
    fn announce_media_decodes() {
        let p = announce(
            &["a.png", "snd.ogg"],
            &[[1; 20], [2; 20]],
            "http://x/,http://y/",
        );
        assert_eq!(
            ToClient::decode(&p).unwrap(),
            ToClient::AnnounceMedia {
                files: vec![
                    MediaAnnouncement {
                        name: "a.png".into(),
                        sha1: [1; 20]
                    },
                    MediaAnnouncement {
                        name: "snd.ogg".into(),
                        sha1: [2; 20]
                    },
                ],
                remote_servers: "http://x/,http://y/".into(),
            }
        );
        // an empty announcement is valid
        assert_eq!(
            ToClient::decode(&announce(&[], &[], "")).unwrap(),
            ToClient::AnnounceMedia {
                files: vec![],
                remote_servers: String::new()
            }
        );
    }

    #[test]
    fn announce_media_rejects_bad_input() {
        // fewer hashes than names
        let p = announce(&["a", "b"], &[[0; 20]], "");
        assert_eq!(ToClient::decode(&p), Err(WireError::Truncated));
        // a name count far larger than the table
        let mut table = u32::MAX.to_be_bytes().to_vec();
        table.extend_from_slice(&[0, 1]);
        let mut p = vec![0x00, 0x3c];
        p.extend(long(&zstd_compress(&table)));
        assert_eq!(ToClient::decode(&p), Err(WireError::Truncated));
        // not zstd
        let mut p = vec![0x00, 0x3c];
        p.extend(long(b"plain text"));
        assert_eq!(ToClient::decode(&p), Err(WireError::Decompress));
        // missing the remote server string
        let mut p = announce(&[], &[], "");
        p.truncate(p.len() - 2);
        assert_eq!(ToClient::decode(&p), Err(WireError::Truncated));
    }

    #[test]
    fn media_bunch_decodes() {
        let mut p = vec![0x00, 0x38, 0, 3, 0, 1];
        p.extend_from_slice(&2u32.to_be_bytes());
        for (name, data) in [("a.png", &b"PNGDATA"[..]), ("b.txt", &b""[..])] {
            p.extend_from_slice(&(name.len() as u16).to_be_bytes());
            p.extend_from_slice(name.as_bytes());
            p.extend(long(&zstd_compress(data)));
        }
        assert_eq!(
            ToClient::decode(&p).unwrap(),
            ToClient::Media {
                bunches: 3,
                index: 1,
                files: vec![
                    MediaFile {
                        name: "a.png".into(),
                        data: b"PNGDATA".to_vec()
                    },
                    MediaFile {
                        name: "b.txt".into(),
                        data: vec![]
                    },
                ],
            }
        );
    }

    #[test]
    fn media_bunch_with_huge_count_is_truncated_not_allocated() {
        let mut p = vec![0x00, 0x38, 0, 1, 0, 0];
        p.extend_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(ToClient::decode(&p), Err(WireError::Truncated));
    }

    #[test]
    fn content_messages_survive_every_truncation() {
        let mut media = vec![0x00, 0x38, 0, 1, 0, 0, 0, 0, 0, 1];
        media.extend_from_slice(&[0, 1, b'x']);
        media.extend(long(&zstd_compress(b"data")));
        let mut defs = vec![0x00, 0x3d];
        defs.extend(long(&zstd_compress(b"defs")));
        for full in [media, defs, announce(&["a"], &[[9; 20]], "u")] {
            assert!(ToClient::decode(&full).is_ok());
            for cut in 2..full.len() {
                assert!(ToClient::decode(&full[..cut]).is_err(), "cut at {cut}");
            }
        }
    }

    // ---- movement, time of day, CSM flags, encoding -----------------------

    use crate::testutil::Rng;

    /// The exact bytes a Luanti 5.18.0 server sent right after `CLIENT_READY`
    /// (captured from the test server): its default physics.
    const LIVE_MOVEMENT: [u8; 50] = [
        0, 0x45, 64, 64, 0, 0, 64, 0, 0, 0, 65, 32, 0, 0, 64, 128, 0, 0, 63, 172, 204, 205, 65,
        160, 0, 0, 64, 64, 0, 0, 64, 208, 0, 0, 63, 128, 0, 0, 63, 0, 0, 0, 65, 32, 0, 0, 65, 28,
        245, 195,
    ];

    #[test]
    fn decodes_the_movement_a_live_server_sent() {
        let ToClient::Movement(m) = ToClient::decode(&LIVE_MOVEMENT).unwrap() else {
            panic!("not movement");
        };
        assert_eq!(m.acceleration_default, 3.0);
        assert_eq!(m.acceleration_air, 2.0);
        assert_eq!(m.acceleration_fast, 10.0);
        assert_eq!(m.speed_walk, 4.0);
        assert!((m.speed_crouch - 1.35).abs() < 1e-6);
        assert_eq!(m.speed_fast, 20.0);
        assert_eq!(m.speed_climb, 3.0);
        assert_eq!(m.speed_jump, 6.5);
        assert_eq!(m.liquid_fluidity, 1.0);
        assert_eq!(m.liquid_fluidity_smooth, 0.5);
        assert_eq!(m.liquid_sink, 10.0);
        assert!((m.gravity - 9.81).abs() < 1e-5);
    }

    #[test]
    fn decodes_time_of_day_and_csm_flags_a_live_server_sent() {
        assert_eq!(
            ToClient::decode(&[0, 0x29, 32, 20, 66, 144, 0, 0]).unwrap(),
            ToClient::TimeOfDay {
                time: 8212,
                speed: 72.0
            }
        );
        assert_eq!(
            ToClient::decode(&[0, 0x2a, 0, 0, 0, 0, 0, 0, 0, 62, 0, 0, 0, 0]).unwrap(),
            ToClient::CsmRestrictionFlags {
                flags: 62,
                node_range: 0
            }
        );
    }

    #[test]
    fn movement_time_and_csm_survive_every_truncation() {
        let time = [0, 0x29, 32, 20, 66, 144, 0, 0];
        let csm = [0, 0x2a, 0, 0, 0, 0, 0, 0, 0, 62, 0, 0, 0, 0];
        for full in [&LIVE_MOVEMENT[..], &time[..], &csm[..]] {
            assert!(ToClient::decode(full).is_ok());
            for cut in 2..full.len() {
                assert_eq!(
                    ToClient::decode(&full[..cut]),
                    Err(WireError::Truncated),
                    "cut at {cut}"
                );
            }
        }
    }

    #[test]
    fn live_movement_re_encodes_to_the_same_bytes() {
        let m = ToClient::decode(&LIVE_MOVEMENT).unwrap();
        assert_eq!(m.encode().unwrap(), LIVE_MOVEMENT);
    }

    #[test]
    fn decodes_the_day_night_override() {
        // `do_override`, then the ratio as a fraction of 65535
        let bytes = [0x00, 0x50, 0x01, 0x80, 0x00];
        let message = ToClient::DayNightOverride {
            enabled: true,
            ratio: 0x8000,
        };
        assert_eq!(ToClient::decode(&bytes).unwrap(), message);
        assert_eq!(message.encode().unwrap(), bytes);
    }

    #[test]
    fn decodes_lighting_with_a_light_curve() {
        let mut bytes = vec![0x00, 0x63];
        // shadow intensity, saturation, six exposure values, volumetric light
        for value in [0.5f32, 1.5, -2.0, -1.0, 0.25, 3.0, 4.0, 5.0, 0.125] {
            bytes.extend_from_slice(&value.to_be_bytes());
        }
        bytes.extend_from_slice(&[10, 20, 30, 40]); // shadow tint, ARGB
        // bloom (3) and the shadow direction (3)
        for value in [0.75f32, 2.5, 6.0, 7.0, 8.0, 9.0] {
            bytes.extend_from_slice(&value.to_be_bytes());
        }
        bytes.push(1);
        let curve: [u8; 16] = std::array::from_fn(|i| i as u8 * 17);
        bytes.extend_from_slice(&curve);
        bytes.extend_from_slice(&1.25f32.to_be_bytes());

        let message = ToClient::decode(&bytes).unwrap();
        let ToClient::Lighting(lighting) = &message else {
            panic!("{message:?}");
        };
        assert_eq!((lighting.shadow_intensity, lighting.saturation), (0.5, 1.5));
        assert_eq!(lighting.exposure.center_weight_power, 5.0);
        assert_eq!(lighting.volumetric_light_strength, 0.125);
        assert_eq!(lighting.shadow_tint.b, 40);
        assert_eq!(lighting.bloom_radius, 6.0);
        assert_eq!(lighting.shadow_direction.z, 9.0);
        assert_eq!(lighting.light_curve, Some(curve));
        assert_eq!(lighting.ambient_occlusion_gamma, 1.25);
        assert_eq!(message.encode().unwrap(), bytes);
    }

    #[test]
    fn lighting_from_an_older_server_keeps_the_defaults() {
        // before 5.7 only the shadow intensity was sent
        let mut bytes = vec![0x00, 0x63];
        bytes.extend_from_slice(&0.5f32.to_be_bytes());
        let expected = Lighting {
            shadow_intensity: 0.5,
            ..Lighting::default()
        };
        assert_eq!(
            ToClient::decode(&bytes).unwrap(),
            ToClient::Lighting(expected)
        );
        assert_eq!(expected.saturation, 1.0);
        assert_eq!(expected.ambient_occlusion_gamma, 1.8);
        assert_eq!(expected.light_curve, None);
    }

    /// A random message of any kind. `Other` uses a command Ferris Luanti does not
    /// model, since a modeled one would decode to its own variant.
    fn random_message(rng: &mut Rng) -> ToClient {
        let methods = |rng: &mut Rng| AuthMethods(rng.next() as u32);
        match rng.below(41) {
            36 => ToClient::HudAdd {
                id: rng.next() as u32,
                element: HudElement {
                    kind: HudKind::from_u8(rng.below(10) as u8),
                    pos: V2f {
                        x: rng.below(100) as f32,
                        y: rng.below(100) as f32,
                    },
                    name: rng.string(8),
                    text: rng.string(12),
                    number: rng.next() as u32,
                    item: rng.next() as u32,
                    dir: rng.below(4) as u32,
                    size: V2f {
                        x: rng.below(64) as f32,
                        y: rng.below(64) as f32,
                    },
                    z_index: rng.next() as i16,
                    text2: rng.string(12),
                    style: rng.below(8) as u32,
                    hideable: rng.below(2) == 1,
                    ..HudElement::default()
                },
            },
            37 => ToClient::HudRemove {
                id: rng.next() as u32,
            },
            38 => ToClient::HudChange {
                id: rng.next() as u32,
                change: match rng.below(3) {
                    0 => HudChange::Number(rng.next() as u32),
                    1 => HudChange::Text(rng.string(10)),
                    _ => HudChange::Offset(V2f {
                        x: rng.below(50) as f32,
                        y: rng.below(50) as f32,
                    }),
                },
            },
            40 => {
                let mut v = || V3f {
                    x: rng.finite_f32(),
                    y: rng.finite_f32(),
                    z: rng.finite_f32(),
                };
                ToClient::EyeOffset {
                    first: v(),
                    third: v(),
                    third_front: v(),
                }
            }
            39 => ToClient::HudSetFlags {
                flags: rng.next() as u32,
                mask: rng.next() as u32,
            },
            34 => ToClient::DayNightOverride {
                enabled: rng.below(2) == 1,
                ratio: rng.next() as u16,
            },
            35 => ToClient::Lighting(Lighting {
                shadow_intensity: rng.finite_f32(),
                saturation: rng.finite_f32(),
                bloom_radius: rng.finite_f32(),
                light_curve: (rng.below(2) == 1).then(|| std::array::from_fn(|_| rng.next() as u8)),
                ambient_occlusion_gamma: rng.finite_f32(),
                ..Lighting::default()
            }),
            0 => ToClient::Hello {
                serialization_version: rng.next() as u8,
                protocol_version: rng.next() as u16,
                auth_methods: methods(rng),
            },
            1 => ToClient::AuthAccept {
                map_seed: rng.next(),
                send_interval: rng.finite_f32(),
                sudo_auth_methods: methods(rng),
            },
            2 => ToClient::AccessDenied {
                reason: DenyReason::from_u8(rng.below(20) as u8),
                custom_reason: rng.string(30),
                reconnect: rng.next() & 1 == 1,
            },
            3 => ToClient::SrpBytesSB {
                bytes_s: rng.bytes(40),
                bytes_b: rng.bytes(300),
            },
            4 => ToClient::ItemDef {
                data: rng.bytes(2000),
            },
            5 => ToClient::NodeDef {
                data: rng.bytes(2000),
            },
            6 => ToClient::AnnounceMedia {
                files: (0..rng.below(8))
                    .map(|_| {
                        let mut sha1 = [0u8; 20];
                        sha1.iter_mut().for_each(|b| *b = rng.next() as u8);
                        MediaAnnouncement {
                            name: rng.string(20),
                            sha1,
                        }
                    })
                    .collect(),
                remote_servers: rng.string(30),
            },
            7 => ToClient::Media {
                bunches: rng.next() as u16,
                index: rng.next() as u16,
                files: (0..rng.below(5))
                    .map(|_| MediaFile {
                        name: rng.string(20),
                        data: rng.bytes(500),
                    })
                    .collect(),
            },
            8 => {
                let mut f = [0.0; 12];
                f.iter_mut().for_each(|x| *x = rng.finite_f32());
                ToClient::Movement(Movement::from_fields(f))
            }
            9 => ToClient::TimeOfDay {
                time: rng.next() as u16,
                speed: rng.finite_f32(),
            },
            10 => ToClient::CsmRestrictionFlags {
                flags: rng.next(),
                node_range: rng.next() as u32,
            },
            11 => ToClient::AcceptSudoMode,
            12 => ToClient::DenySudoMode,
            17 => ToClient::Hp {
                hp: rng.next() as u16,
                damage_effect: rng.next() & 1 == 1,
            },
            18 => ToClient::Breath(rng.next() as u16),
            19 => ToClient::MovePlayer {
                position: V3f {
                    x: rng.finite_f32(),
                    y: rng.finite_f32(),
                    z: rng.finite_f32(),
                },
                pitch: rng.finite_f32(),
                yaw: rng.finite_f32(),
            },
            20 => ToClient::MovePlayerRel {
                delta: V3f {
                    x: rng.finite_f32(),
                    y: rng.finite_f32(),
                    z: rng.finite_f32(),
                },
            },
            27 => ToClient::ShowFormspec {
                formspec: rng.string(200),
                formname: rng.string(20),
            },
            28 => ToClient::InventoryFormspec(rng.string(200)),
            29 => ToClient::FormspecPrepend(rng.string(100)),
            26 => ToClient::NodeMetaChanged(
                (0..rng.below(4))
                    .map(|i| {
                        let mut meta = NodeMetadata::default();
                        for _ in 0..rng.below(3) {
                            meta.fields.insert(rng.string(6), rng.bytes(20));
                        }
                        (
                            V3s16 {
                                x: rng.next() as i16,
                                y: rng.next() as i16,
                                z: i as i16,
                            },
                            meta,
                        )
                    })
                    .collect(),
            ),
            25 => ToClient::Inventory {
                data: rng.bytes(200),
                skip_wield_anim: rng.next() & 1 == 1,
            },
            22 => ToClient::ActiveObjectRemoveAdd {
                removed: (0..rng.below(5)).map(|_| rng.next() as u16).collect(),
                added: (0..rng.below(4))
                    .map(|_| AddedObject {
                        id: rng.next() as u16,
                        kind: rng.next() as u8,
                        init: rng.bytes(120),
                    })
                    .collect(),
            },
            23 => ToClient::ActiveObjectMessages(
                (0..rng.below(5))
                    .map(|_| ObjectMessage {
                        id: rng.next() as u16,
                        data: rng.bytes(60),
                    })
                    .collect(),
            ),
            24 => ToClient::UpdatePlayerList {
                kind: PlayerListKind::from_u8(rng.below(3) as u8).unwrap_or(PlayerListKind::Init),
                names: (0..rng.below(5)).map(|_| rng.string(12)).collect(),
            },
            21 => ToClient::Privileges((0..rng.below(6)).map(|_| rng.string(12)).collect()),
            32 => ToClient::DetachedInventory {
                name: rng.string(12),
                data: (rng.next() & 1 == 1).then(|| rng.bytes(80)),
            },
            33 => ToClient::HudSetParam {
                param: rng.next() as u16,
                value: rng.bytes(8),
            },
            14 => ToClient::BlockData {
                pos: V3s16 {
                    x: rng.below(3000) as i16 - 1500,
                    y: rng.below(3000) as i16 - 1500,
                    z: rng.below(3000) as i16 - 1500,
                },
                data: rng.bytes(200),
            },
            15 => ToClient::AddNode {
                pos: V3s16 {
                    x: rng.next() as i16,
                    y: rng.next() as i16,
                    z: rng.next() as i16,
                },
                node: Node {
                    content: rng.next() as u16,
                    param1: rng.next() as u8,
                    param2: rng.next() as u8,
                },
                keep_metadata: rng.next() & 1 == 1,
            },
            16 => ToClient::RemoveNode {
                pos: V3s16 {
                    x: rng.next() as i16,
                    y: rng.next() as i16,
                    z: rng.next() as i16,
                },
            },
            13 => ToClient::ChatMessage {
                kind: ChatKind::from_u8(rng.below(4) as u8).unwrap_or(ChatKind::Raw),
                sender: rng.string(12),
                message: rng.string(80),
                timestamp: rng.next(),
            },
            _ => ToClient::Other {
                // 0x80 and up is outside every command id Ferris Luanti models
                command: 0x80 + rng.below(0x70) as u16,
                data: rng.bytes(60),
            },
        }
    }

    #[test]
    fn damage_is_a_u16_on_the_general_channel() {
        let damage = ToServer::Damage { amount: 7 };
        assert_eq!(damage.encode().unwrap(), [0x00, 0x35, 0x00, 0x07]);
        assert_eq!((damage.channel(), damage.reliable()), (0, true));
    }

    #[test]
    fn random_server_messages_round_trip() {
        let mut rng = Rng::new(0x5eed_0001_dead_beef);
        for _ in 0..1500 {
            let message = random_message(&mut rng);
            let bytes = message.encode().unwrap();
            assert_eq!(
                ToClient::decode(&bytes).unwrap(),
                message,
                "bytes {bytes:02x?}"
            );
        }
    }

    #[test]
    fn damaged_messages_never_panic() {
        let mut rng = Rng::new(0x5eed_0002_cafe_f00d);
        for _ in 0..1500 {
            let mut bytes = random_message(&mut rng).encode().unwrap();
            match rng.below(4) {
                // cut anywhere
                0 => bytes.truncate(rng.below(bytes.len() + 1)),
                // flip a few bits
                1 => {
                    for _ in 0..1 + rng.below(4) {
                        let i = rng.below(bytes.len());
                        bytes[i] ^= 1 << rng.below(8);
                    }
                }
                // overwrite a run with noise
                2 => {
                    let at = rng.below(bytes.len());
                    for b in &mut bytes[at..] {
                        *b = rng.next() as u8;
                    }
                }
                // trailing junk is ignored by design
                _ => bytes.extend(rng.bytes(16)),
            }
            // any outcome but a panic is acceptable
            let _ = ToClient::decode(&bytes);
        }
    }

    #[test]
    fn oversized_fields_are_encode_errors_not_panics() {
        let too_long = "x".repeat(0x10000);
        let denied = ToClient::AccessDenied {
            reason: DenyReason::CustomString,
            custom_reason: too_long.clone(),
            reconnect: false,
        };
        assert_eq!(denied.encode(), Err(WireError::StringTooLong));
        let announce = ToClient::AnnounceMedia {
            files: vec![MediaAnnouncement {
                name: too_long,
                sha1: [0; 20],
            }],
            remote_servers: String::new(),
        };
        assert_eq!(announce.encode(), Err(WireError::StringTooLong));
    }

    // ---- chat --------------------------------------------------------------

    #[test]
    fn chat_is_sent_on_channel_0_reliably_as_a_wide_string() {
        let m = ToServer::Chat {
            message: "hi ☃".into(),
        };
        assert_eq!(
            m.encode().unwrap(),
            [0x00, 0x32, 0, 4, 0, b'h', 0, b'i', 0, b' ', 0x26, 0x03]
        );
        assert_eq!(m.channel(), 0);
        assert!(m.reliable());
        // a message too long for the wire is an error, not a panic
        let long = ToServer::Chat {
            message: "x".repeat(65536),
        };
        assert_eq!(long.encode(), Err(WireError::StringTooLong));
    }

    #[test]
    fn decodes_chat_with_its_timestamp() {
        let mut w = Writer::new();
        w.u16(0x2f);
        w.u8(1);
        w.u8(3); // system
        w.wide_string("").unwrap();
        w.wide_string("-!- You don't have permission to shout.")
            .unwrap();
        w.u64(1_700_000_000);
        assert_eq!(
            ToClient::decode(&w.into_bytes()).unwrap(),
            ToClient::ChatMessage {
                kind: ChatKind::System,
                sender: String::new(),
                message: "-!- You don't have permission to shout.".into(),
                timestamp: 1_700_000_000,
            }
        );
    }

    #[test]
    fn chat_with_an_unknown_version_or_type_is_dropped_like_luanti_does() {
        // version 2, and type 4: both ignored without reading the rest
        for header in [[1u8, 4], [2, 1], [0, 0]] {
            let payload = [&[0x00u8, 0x2f][..], &header[..], &[0xff, 0xff]].concat();
            assert!(
                matches!(
                    ToClient::decode(&payload),
                    Ok(ToClient::Other { command: 0x2f, .. })
                ),
                "{header:?}"
            );
        }
    }

    #[test]
    fn chat_survives_every_truncation() {
        let full = ToClient::ChatMessage {
            kind: ChatKind::Normal,
            sender: "alice".into(),
            message: "hello 😀".into(),
            timestamp: 5,
        }
        .encode()
        .unwrap();
        assert!(ToClient::decode(&full).is_ok());
        for cut in 2..full.len() {
            assert_eq!(
                ToClient::decode(&full[..cut]),
                Err(WireError::Truncated),
                "cut at {cut}"
            );
        }
    }

    // ---- objects and the player list ----------------------------------------

    #[test]
    fn remove_add_has_the_layout_the_client_reads() {
        let mut w = Writer::new();
        w.u16(0x31);
        w.u16(2); // removed
        w.u16(5);
        w.u16(6);
        w.u16(1); // added
        w.u16(9);
        w.u8(101);
        w.long_string(&[1, 2, 3]).unwrap();
        assert_eq!(
            ToClient::decode(&w.into_bytes()).unwrap(),
            ToClient::ActiveObjectRemoveAdd {
                removed: vec![5, 6],
                added: vec![AddedObject {
                    id: 9,
                    kind: 101,
                    init: vec![1, 2, 3]
                }],
            }
        );
    }

    #[test]
    fn remove_add_survives_every_truncation_and_huge_counts() {
        let full = ToClient::ActiveObjectRemoveAdd {
            removed: vec![1, 2],
            added: vec![AddedObject {
                id: 3,
                kind: 101,
                init: vec![7; 10],
            }],
        }
        .encode()
        .unwrap();
        assert!(ToClient::decode(&full).is_ok());
        for cut in 2..full.len() {
            assert_eq!(
                ToClient::decode(&full[..cut]),
                Err(WireError::Truncated),
                "cut at {cut}"
            );
        }
        // 65535 removed ids claimed, none present
        assert_eq!(
            ToClient::decode(&[0x00, 0x31, 0xff, 0xff]),
            Err(WireError::Truncated)
        );
    }

    #[test]
    fn object_messages_run_to_the_end_of_the_packet() {
        let mut w = Writer::new();
        w.u16(0x32);
        w.u16(4);
        w.string(&[1, 2]).unwrap();
        w.u16(5);
        w.string(&[]).unwrap();
        let bytes = w.into_bytes();
        assert_eq!(
            ToClient::decode(&bytes).unwrap(),
            ToClient::ActiveObjectMessages(vec![
                ObjectMessage {
                    id: 4,
                    data: vec![1, 2]
                },
                ObjectMessage {
                    id: 5,
                    data: vec![]
                },
            ])
        );
        // a cut inside the second record is an error; one between records is
        // a shorter list, since nothing says how many there are
        assert_eq!(
            ToClient::decode(&bytes[..bytes.len() - 1]),
            Err(WireError::Truncated)
        );
        assert!(matches!(
            ToClient::decode(&bytes[..bytes.len() - 4]),
            Ok(ToClient::ActiveObjectMessages(m)) if m.len() == 1
        ));
        assert_eq!(
            ToClient::decode(&[0x00, 0x32]).unwrap(),
            ToClient::ActiveObjectMessages(vec![])
        );
    }

    #[test]
    fn player_list_has_the_layout_the_client_reads() {
        let mut w = Writer::new();
        w.u16(0x56);
        w.u8(1);
        w.u16(2);
        w.string(b"alice").unwrap();
        w.string(b"bob").unwrap();
        let bytes = w.into_bytes();
        assert_eq!(
            ToClient::decode(&bytes).unwrap(),
            ToClient::UpdatePlayerList {
                kind: PlayerListKind::Add,
                names: vec!["alice".into(), "bob".into()],
            }
        );
        for cut in 2..bytes.len() {
            assert_eq!(ToClient::decode(&bytes[..cut]), Err(WireError::Truncated));
        }
        // an unknown kind is ignored by Luanti's client
        assert!(matches!(
            ToClient::decode(&[0x00, 0x56, 9, 0, 0]),
            Ok(ToClient::Other { command: 0x56, .. })
        ));
    }

    // ---- map messages -------------------------------------------------------

    #[test]
    fn got_blocks_goes_on_channel_2() {
        let m = ToServer::GotBlocks {
            blocks: vec![V3s16 { x: 1, y: -2, z: 3 }, V3s16 { x: 0, y: 0, z: -1 }],
        };
        assert_eq!(
            m.encode().unwrap(),
            [
                0x00, 0x24, 2, 0, 1, 0xff, 0xfe, 0, 3, 0, 0, 0, 0, 0xff, 0xff
            ]
        );
        assert_eq!((m.channel(), m.reliable()), (2, true));
        let too_many = ToServer::GotBlocks {
            blocks: vec![V3s16::default(); 256],
        };
        assert_eq!(too_many.encode(), Err(WireError::TooMany));
        assert!(
            ToServer::GotBlocks {
                blocks: vec![V3s16::default(); 255]
            }
            .encode()
            .is_ok()
        );
    }

    #[test]
    fn decodes_node_changes() {
        // ADDNODE: pos (1,-2,3), content 0x0102, param1 5, param2 6, keep
        let add = [0x00, 0x21, 0, 1, 0xff, 0xfe, 0, 3, 0x01, 0x02, 5, 6, 1];
        assert_eq!(
            ToClient::decode(&add).unwrap(),
            ToClient::AddNode {
                pos: V3s16 { x: 1, y: -2, z: 3 },
                node: Node {
                    content: 0x0102,
                    param1: 5,
                    param2: 6
                },
                keep_metadata: true
            }
        );
        assert_eq!(
            ToClient::decode(&[0x00, 0x22, 0, 7, 0, 8, 0, 9]).unwrap(),
            ToClient::RemoveNode {
                pos: V3s16 { x: 7, y: 8, z: 9 }
            }
        );
        for full in [&add[..], &[0x00, 0x22, 0, 7, 0, 8, 0, 9][..]] {
            for cut in 2..full.len() {
                assert_eq!(ToClient::decode(&full[..cut]), Err(WireError::Truncated));
            }
        }
    }

    #[test]
    fn block_data_keeps_the_block_compressed_and_ignores_what_luanti_ignores() {
        let m = ToClient::BlockData {
            pos: V3s16 { x: -3, y: 0, z: 4 },
            data: vec![1, 2, 3],
        };
        assert_eq!(ToClient::decode(&m.encode().unwrap()).unwrap(), m);
        // too short for a position
        for len in 0..6 {
            let mut p = vec![0x00, 0x20];
            p.extend(vec![0u8; len]);
            assert!(matches!(
                ToClient::decode(&p),
                Ok(ToClient::Other { command: 0x20, .. })
            ));
        }
        // a position beyond the world
        let far = ToClient::BlockData {
            pos: V3s16 {
                x: 1938,
                y: 0,
                z: 0,
            },
            data: vec![1],
        };
        assert!(matches!(
            ToClient::decode(&far.encode().unwrap()),
            Ok(ToClient::Other { command: 0x20, .. })
        ));
        // exactly at the limit is fine
        let edge = ToClient::BlockData {
            pos: V3s16 {
                x: 1937,
                y: -1937,
                z: 0,
            },
            data: vec![],
        };
        assert_eq!(ToClient::decode(&edge.encode().unwrap()).unwrap(), edge);
    }

    // ---- formspecs ----------------------------------------------------------

    #[test]
    fn formspec_messages_have_the_layouts_the_client_reads() {
        let mut w = Writer::new();
        w.u16(0x44);
        w.long_string(b"size[1,1]").unwrap();
        w.string(b"mod:form").unwrap();
        let bytes = w.into_bytes();
        assert_eq!(
            ToClient::decode(&bytes).unwrap(),
            ToClient::ShowFormspec {
                formspec: "size[1,1]".into(),
                formname: "mod:form".into()
            }
        );
        for cut in 2..bytes.len() {
            assert_eq!(ToClient::decode(&bytes[..cut]), Err(WireError::Truncated));
        }
        // the inventory one has a long length, the prepend a short one
        assert_eq!(
            ToClient::decode(&[0x00, 0x42, 0, 0, 0, 2, b'h', b'i']).unwrap(),
            ToClient::InventoryFormspec("hi".into())
        );
        assert_eq!(
            ToClient::decode(&[0x00, 0x61, 0, 2, b'h', b'i']).unwrap(),
            ToClient::FormspecPrepend("hi".into())
        );
    }

    #[test]
    fn form_answers_are_names_and_long_values_on_channel_0() {
        let fields: BTreeMap<String, String> = [("a", "1"), ("quit", "true")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let m = ToServer::InventoryFields {
            formname: "f".into(),
            fields: fields.clone(),
        };
        assert_eq!((m.channel(), m.reliable()), (0, true));
        let mut expected = vec![0x00, 0x3c, 0, 1, b'f', 0, 2];
        expected.extend_from_slice(&[0, 1, b'a', 0, 0, 0, 1, b'1']);
        expected.extend_from_slice(&[0, 4, b'q', b'u', b'i', b't', 0, 0, 0, 4]);
        expected.extend_from_slice(b"true");
        assert_eq!(m.encode().unwrap(), expected);
        let n = ToServer::NodeMetaFields {
            pos: V3s16 { x: 1, y: 2, z: 3 },
            formname: String::new(),
            fields,
        };
        let bytes = n.encode().unwrap();
        assert_eq!(&bytes[..10], &[0x00, 0x3b, 0, 1, 0, 2, 0, 3, 0, 0]);
        assert_eq!(&bytes[10..12], &[0, 2]);
        // more than the server reads is refused here
        let big = BTreeMap::from([("x".to_string(), "y".repeat(MAX_FORM_FIELDS_SIZE))]);
        assert_eq!(
            ToServer::InventoryFields {
                formname: String::new(),
                fields: big
            }
            .encode(),
            Err(WireError::TooLarge)
        );
    }

    // ---- node metadata and dropped blocks ---------------------------------

    #[test]
    fn node_metadata_changes_are_zlib_and_survive_truncation() {
        let mut meta = NodeMetadata::default();
        meta.fields.insert("text".into(), b"hello".to_vec());
        let m = ToClient::NodeMetaChanged(vec![(V3s16 { x: 1, y: -2, z: 3 }, meta)]);
        let bytes = m.encode().unwrap();
        assert_eq!(ToClient::decode(&bytes).unwrap(), m);
        for cut in 2..bytes.len() {
            assert!(ToClient::decode(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        // not zlib at all
        let mut w = Writer::new();
        w.u16(0x59);
        w.long_string(b"plain").unwrap();
        assert_eq!(
            ToClient::decode(&w.into_bytes()),
            Err(WireError::Decompress)
        );
    }

    #[test]
    fn deleted_blocks_use_the_notification_channel() {
        let m = ToServer::DeletedBlocks {
            blocks: vec![V3s16 { x: 1, y: 2, z: 3 }],
        };
        assert_eq!((m.channel(), m.reliable()), (2, true));
        assert_eq!(m.encode().unwrap(), [0x00, 0x25, 1, 0, 1, 0, 2, 0, 3]);
        let too_many = ToServer::DeletedBlocks {
            blocks: vec![V3s16::default(); 256],
        };
        assert_eq!(too_many.encode(), Err(WireError::TooMany));
    }

    // ---- inventory ----------------------------------------------------------

    #[test]
    fn inventory_has_the_protocol_52_layout_and_survives_truncation() {
        let mut w = Writer::new();
        w.u16(0x27);
        w.long_string(b"EndInventory\n").unwrap();
        w.bool(true);
        let bytes = w.into_bytes();
        assert_eq!(
            ToClient::decode(&bytes).unwrap(),
            ToClient::Inventory {
                data: b"EndInventory\n".to_vec(),
                skip_wield_anim: true
            }
        );
        for cut in 2..bytes.len() {
            assert_eq!(ToClient::decode(&bytes[..cut]), Err(WireError::Truncated));
        }
    }

    #[test]
    fn an_inventory_action_is_raw_text_on_channel_0() {
        use crate::inventory::InventoryLocation;
        let m = ToServer::InventoryAction(InventoryAction::Craft {
            count: 1,
            craft_inv: InventoryLocation::CurrentPlayer,
        });
        let mut expected = vec![0x00, 0x31];
        expected.extend_from_slice(b"Craft 1 current_player");
        assert_eq!(m.encode().unwrap(), expected);
        assert_eq!((m.channel(), m.reliable()), (0, true));
    }

    // ---- interaction ------------------------------------------------------------

    #[test]
    fn pointed_things_round_trip_and_reject_what_luanti_rejects() {
        let v = |x, y, z| V3s16 { x, y, z };
        for p in [
            PointedThing::Nothing,
            PointedThing::Node {
                under: v(1, -2, 3),
                above: v(1, -1, 3),
            },
            PointedThing::Object(513),
        ] {
            assert_eq!(PointedThing::decode(&p.encode()).unwrap(), p);
        }
        // bytes as the server's deSerialize reads them
        assert_eq!(PointedThing::Nothing.encode(), [0, 0]);
        assert_eq!(PointedThing::Object(0x0102).encode(), [0, 2, 1, 2]);
        assert_eq!(
            PointedThing::decode(&[1, 0]),
            Err(WireError::UnsupportedVersion)
        );
        assert_eq!(PointedThing::decode(&[0, 9]), Err(WireError::Invalid));
        let full = PointedThing::Node {
            under: v(1, 2, 3),
            above: v(4, 5, 6),
        }
        .encode();
        for cut in 0..full.len() {
            assert_eq!(
                PointedThing::decode(&full[..cut]),
                Err(WireError::Truncated)
            );
        }
    }

    #[test]
    fn interact_has_the_layout_the_server_reads() {
        let player = PlayerPos {
            position: V3f {
                x: 10.0,
                y: 20.0,
                z: 30.0,
            },
            ..PlayerPos::default()
        };
        let m = ToServer::Interact {
            action: InteractAction::Place,
            item: 4,
            pointed: PointedThing::Object(7),
            player,
        };
        assert_eq!((m.channel(), m.reliable()), (0, true));
        let bytes = m.encode().unwrap();
        let mut r = Reader::new(&bytes);
        assert_eq!(r.u16().unwrap(), 0x39);
        assert_eq!((r.u8().unwrap(), r.u16().unwrap()), (3, 4));
        let pointed = r.long_string().unwrap();
        assert_eq!(PointedThing::decode(pointed), Ok(PointedThing::Object(7)));
        // what follows is exactly what PLAYERPOS carries after its command id
        let pos_only = ToServer::PlayerPos(player).encode().unwrap();
        assert_eq!(r.rest(), &pos_only[2..]);
    }

    #[test]
    fn selecting_a_slot_is_a_reliable_u16_on_channel_0() {
        let m = ToServer::PlayerItem(3);
        assert_eq!(m.encode().unwrap(), [0x00, 0x37, 0, 3]);
        assert_eq!((m.channel(), m.reliable()), (0, true));
    }

    // ---- player ---------------------------------------------------------------

    #[test]
    fn player_pos_has_luantis_layout_and_is_unreliable_on_channel_0() {
        let m = ToServer::PlayerPos(PlayerPos {
            position: V3f {
                x: 12.5,
                y: -3.25,
                z: 0.001,
            },
            speed: V3f {
                x: 1.0,
                y: 0.0,
                z: -2.0,
            },
            pitch: 10.5,
            yaw: 270.0,
            keys: 0x0000_0101,
            fov: 1.25,
            wanted_range: 6,
            camera_inverted: true,
            movement_speed: 1.0,
            movement_direction: 0.0,
        });
        let bytes = m.encode().unwrap();
        assert_eq!(bytes.len(), 2 + 12 + 12 + 4 + 4 + 4 + 1 + 1 + 1 + 4 + 4);
        let mut r = Reader::new(&bytes);
        assert_eq!(r.u16().unwrap(), 0x23);
        // hundredths: 12.5 -> 1250, -3.25 -> -325, 0.001 -> 0 (truncated)
        assert_eq!(
            (r.i32().unwrap(), r.i32().unwrap(), r.i32().unwrap()),
            (1250, -325, 0)
        );
        assert_eq!(
            (r.i32().unwrap(), r.i32().unwrap(), r.i32().unwrap()),
            (100, 0, -200)
        );
        assert_eq!(r.i32().unwrap(), 1050); // pitch
        assert_eq!(r.i32().unwrap(), 27000); // yaw
        assert_eq!(r.u32().unwrap(), 0x101);
        assert_eq!(r.u8().unwrap(), 100); // 1.25 * 80
        assert_eq!(r.u8().unwrap(), 6);
        assert!(r.bool().unwrap());
        assert_eq!(r.f32().unwrap(), 1.0);
        assert_eq!(r.f32().unwrap(), 0.0);
        assert_eq!(r.remaining(), 0);
        assert_eq!((m.channel(), m.reliable()), (0, false));
    }

    #[test]
    fn player_pos_does_not_panic_on_wild_values() {
        let m = ToServer::PlayerPos(PlayerPos {
            position: V3f {
                x: f32::NAN,
                y: f32::INFINITY,
                z: f32::NEG_INFINITY,
            },
            fov: 1e30,
            ..PlayerPos::default()
        });
        assert!(m.encode().is_ok());
    }

    #[test]
    fn decodes_what_the_live_server_sent_about_the_player() {
        // HP as sent: u16 20 and the damage-effect flag
        assert_eq!(
            ToClient::decode(&[0x00, 0x33, 0, 20, 1]).unwrap(),
            ToClient::Hp {
                hp: 20,
                damage_effect: true
            }
        );
        // an older server omits the flag
        assert_eq!(
            ToClient::decode(&[0x00, 0x33, 0, 3]).unwrap(),
            ToClient::Hp {
                hp: 3,
                damage_effect: true
            }
        );
        assert_eq!(
            ToClient::decode(&[0x00, 0x4e, 0, 10]).unwrap(),
            ToClient::Breath(10)
        );
        // a detached inventory: an update with its (ignored) length, and a removal
        let mut w = Writer::new();
        w.u16(0x43);
        w.string(b"trash").unwrap();
        w.bool(true);
        w.u16(13);
        w.raw(b"EndInventory\n");
        assert_eq!(
            ToClient::decode(&w.into_bytes()).unwrap(),
            ToClient::DetachedInventory {
                name: "trash".into(),
                data: Some(b"EndInventory\n".to_vec())
            }
        );
        assert_eq!(
            ToClient::decode(&[0x00, 0x43, 0, 1, b'x', 0]).unwrap(),
            ToClient::DetachedInventory {
                name: "x".into(),
                data: None
            }
        );
        // an update cut before its length is an error, as in Luanti
        assert!(ToClient::decode(&[0x00, 0x43, 0, 1, b'x', 1, 0]).is_err());
        // the screen's elements
        let mut w = Writer::new();
        w.u16(0x49);
        w.u32(7);
        HudElement {
            kind: HudKind::Text,
            text: "hello".into(),
            number: 0x00ff_0000,
            ..HudElement::default()
        }
        .write(&mut w)
        .unwrap();
        let bytes = w.into_bytes();
        let ToClient::HudAdd { id, element } = ToClient::decode(&bytes).unwrap() else {
            panic!();
        };
        assert_eq!(
            (id, element.kind, element.text.as_str()),
            (7, HudKind::Text, "hello")
        );
        assert_eq!(
            ToClient::decode(&[0x00, 0x4a, 0, 0, 0, 9]).unwrap(),
            ToClient::HudRemove { id: 9 }
        );
        assert_eq!(
            ToClient::decode(&[0x00, 0x4b, 0, 0, 0, 9, 4, 0, 0, 0, 12]).unwrap(),
            ToClient::HudChange {
                id: 9,
                change: HudChange::Number(12)
            }
        );
        // a stat that is not known is ignored
        assert!(matches!(
            ToClient::decode(&[0x00, 0x4b, 0, 0, 0, 9, 99]).unwrap(),
            ToClient::Other { command: 0x4b, .. }
        ));
        assert_eq!(
            ToClient::decode(&[0x00, 0x4c, 0, 0, 0, 5, 0, 0, 0, 7]).unwrap(),
            ToClient::HudSetFlags { flags: 5, mask: 7 }
        );
        // eye offsets, of which an old server sends only two
        let mut w = Writer::new();
        w.u16(0x52);
        let v = |x, y, z| V3f { x, y, z };
        w.v3f(v(1.0, 2.0, 3.0));
        w.v3f(v(4.0, 5.0, 6.0));
        let mut old = ToClient::decode(&w.into_bytes()).unwrap();
        assert_eq!(
            old,
            ToClient::EyeOffset {
                first: v(1.0, 2.0, 3.0),
                third: v(4.0, 5.0, 6.0),
                third_front: v(4.0, 5.0, 6.0),
            }
        );
        if let ToClient::EyeOffset { third_front, .. } = &mut old {
            *third_front = v(7.0, 8.0, 9.0);
        }
        assert_eq!(ToClient::decode(&old.encode().unwrap()).unwrap(), old);
        // the hotbar size: param 1, four bytes
        assert_eq!(
            ToClient::decode(&[0x00, 0x4d, 0, 1, 0, 4, 0, 0, 0, 5]).unwrap(),
            ToClient::HudSetParam {
                param: HUD_PARAM_HOTBAR_ITEMCOUNT,
                value: vec![0, 0, 0, 5]
            }
        );
        let mut w = Writer::new();
        w.u16(0x41);
        w.u16(2);
        w.string(b"interact").unwrap();
        w.string(b"shout").unwrap();
        assert_eq!(
            ToClient::decode(&w.into_bytes()).unwrap(),
            ToClient::Privileges(vec!["interact".into(), "shout".into()])
        );
        let mut w = Writer::new();
        w.u16(0x34);
        w.v3f(V3f {
            x: 10.0,
            y: 20.0,
            z: -30.0,
        });
        w.f32(5.0);
        w.f32(90.0);
        let bytes = w.into_bytes();
        assert_eq!(
            ToClient::decode(&bytes).unwrap(),
            ToClient::MovePlayer {
                position: V3f {
                    x: 10.0,
                    y: 20.0,
                    z: -30.0
                },
                pitch: 5.0,
                yaw: 90.0
            }
        );
        for cut in 2..bytes.len() {
            assert_eq!(ToClient::decode(&bytes[..cut]), Err(WireError::Truncated));
        }
    }
}
