//! What goes between a bot and its viewers, over TCP.
//!
//! All of it is sealed ([`seal`](super::seal)); within that, each frame is a `u32` length, big-endian, of what follows: a `u8` kind and
//! a body. World data is the Luanti protocol's own messages; everything else
//! is JSON.

use std::io::{self, Read, Write};

use ferris_luanti_proto::formspec::Submission;
use ferris_luanti_proto::inventory::InventoryAction;
use serde::{Deserialize, Serialize};

/// The version of this link. Both ends must have the same one.
pub const VERSION: u16 = 3;

/// The longest frame a viewer takes from a bot.
pub const MAX_FRAME: usize = 64 << 20;

/// The longest first frame a bot takes from a viewer, which it does not know
/// yet.
pub const MAX_HELLO: usize = 4 << 10;

const JSON: u8 = 0;
const MESSAGE: u8 = 1;
const PAYLOAD: u8 = 2;
const FILE: u8 = 3;

/// The longest frame a bot takes from a viewer it has let in.
pub const MAX_REQUEST: usize = 64 << 10;

/// How many files a viewer asks for in one frame at most.
pub const MAX_WANTED: usize = 500;

/// The first thing a viewer says once the link is sealed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    /// [`VERSION`].
    pub version: u16,
}

/// How the bot's connection to its server is.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Status {
    /// Joining.
    #[default]
    Connecting,
    /// In the game.
    Playing,
    /// The connection ended and the bot is about to try again.
    Reconnecting,
    /// The bot has no health left.
    Died,
    /// The server refused the bot or put it out, with what it said.
    Denied(String),
    /// The connection is closed.
    Closed,
}

/// A form the bot has open, other than its inventory screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Menu {
    /// One its server shows.
    Server {
        /// The name it is answered by.
        formname: String,
        /// Its text.
        formspec: String,
    },
    /// A node's own, which the viewer reads from the node's metadata.
    Node {
        /// Where the node is.
        position: [i16; 3],
    },
}

/// How control of the bot stands, as one viewer is told. One at a time may
/// have it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Control {
    /// The bot program never allows it.
    #[default]
    WatchOnly,
    /// The bot program has turned it off.
    Off,
    /// This viewer is on another computer, and the bot program picked the
    /// token: from there it takes one the library made.
    NotFromHere,
    /// Nobody has it.
    Free,
    /// This viewer has it.
    Yours,
    /// Another viewer has it.
    Taken,
}

/// What a bot tells a viewer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ToViewer {
    /// The token was wrong or the versions differ; the bot closes the link.
    Refused(String),
    /// A copy of the bot's state starts: whatever was kept is thrown away.
    Welcome {
        /// The bot's player name.
        player_name: String,
        /// The protocol its server speaks, which [`Self::Payload`] is in.
        protocol: u16,
        /// The address of that server, if the bot knows it.
        #[serde(default)]
        server: Option<String>,
    },
    /// A message of the state as it was, in the latest protocol's layout.
    Message(#[serde(skip)] Vec<u8>),
    /// A message as the bot's server wrote it.
    Payload(#[serde(skip)] Vec<u8>),
    /// Where the bot is, which its own moves change without the server
    /// saying.
    Player {
        /// In nodes.
        position: [f32; 3],
        /// Looking up or down, in degrees.
        pitch: f32,
        /// Looking around, in degrees.
        yaw: f32,
        /// The chosen hotbar slot.
        wield_index: u16,
        /// Whether it goes through nodes.
        #[serde(default)]
        noclip: bool,
    },
    /// The form a Luanti client would have on its screen now, `None` once
    /// there is none.
    Form(Option<Menu>),
    /// How the bot's connection is.
    Status(Status),
    /// What the bot program says the bot is doing.
    Activity(String),
    /// How control stands. A viewer told nothing may only watch.
    Control(Control),
    /// The node the bot is digging, `None` once it is not.
    Digging(Option<Dig>),
    /// The media files the bot's server has, each name with the SHA-1 of its
    /// contents; `None` if the bot keeps no media cache to send them from.
    Media(Option<Vec<(String, [u8; 20])>>),
    /// A file a viewer asked for.
    File {
        /// The SHA-1 it was asked for by.
        #[serde(skip)]
        sha1: [u8; 20],
        /// Its contents.
        #[serde(skip)]
        data: Vec<u8>,
    },
}

/// The movement keys a viewer holds, and what it has switched on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
pub struct Moves {
    /// Walk forward.
    pub forward: bool,
    /// Walk backward.
    pub back: bool,
    /// Walk to the left.
    pub left: bool,
    /// Walk to the right.
    pub right: bool,
    /// Jump, or go up.
    pub jump: bool,
    /// Sneak, or go down.
    pub sneak: bool,
    /// The "special" key.
    pub aux1: bool,
    /// Flying is switched on; it takes the `fly` privilege.
    pub fly: bool,
    /// Fast movement is switched on; it takes the `fast` privilege.
    pub fast: bool,
    /// Going through nodes is switched on; it takes the `noclip` privilege.
    pub noclip: bool,
}

/// A dig under way, for the cracks to be drawn.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Dig {
    /// The node.
    pub position: [i16; 3],
    /// Seconds since the dig started.
    pub so_far: f32,
    /// Seconds the whole of it takes.
    pub takes: f32,
}

/// What a viewer tells a bot, once it has been let in. All but
/// [`Self::Want`] and [`Self::Control`] are heeded only from the viewer that
/// has control.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ToBot {
    /// Send the files with these SHA-1s: no more than [`MAX_WANTED`].
    Want(Vec<[u8; 20]>),
    /// Asks for control, or gives it up. [`ToViewer::Control`] says what came
    /// of it; one that is refused hears nothing new.
    Control(bool),
    /// Turn the head.
    Look {
        /// Looking up or down, in degrees.
        pitch: f32,
        /// Looking around, in degrees.
        yaw: f32,
    },
    /// The movement keys held from now on.
    Move(Moves),
    /// Say a line of chat; one starting with `/` is a command.
    Chat(String),
    /// The mouse buttons held from now on: `dig` is the left one, which
    /// punches too, and `place` the right one, which uses too.
    Buttons {
        /// The left button.
        dig: bool,
        /// The right button.
        place: bool,
    },
    /// Take what is in a hotbar slot in hand, counting from 0.
    Wield(u16),
    /// Move, drop or craft items.
    Inventory(InventoryAction),
    /// Answer a form.
    Answer {
        /// Which form.
        form: Answered,
        /// What it holds.
        fields: Submission,
    },
}

/// The form an answer is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Answered {
    /// One the server shows, by its name; the inventory screen's is empty.
    Server(String),
    /// A node's own, by where the node is.
    Node([i16; 3]),
}

impl ToBot {
    /// Writes the frame.
    pub fn write(&self, to: &mut impl Write) -> io::Result<()> {
        write(to, JSON, &serde_json::to_vec(self)?)
    }

    /// Reads a frame, which may be no longer than [`MAX_REQUEST`].
    pub fn read(from: &mut impl Read) -> io::Result<Self> {
        match read(from, MAX_REQUEST)? {
            (JSON, body) => Ok(serde_json::from_slice(&body)?),
            _ => Err(invalid("not a request")),
        }
    }
}

/// Writes one frame.
fn write(to: &mut impl Write, kind: u8, body: &[u8]) -> io::Result<()> {
    let length = u32::try_from(body.len() + 1).map_err(|_| invalid("a frame too long"))?;
    // in one piece, so that a socket does not send the head by itself
    let mut frame = Vec::with_capacity(body.len() + 5);
    frame.extend_from_slice(&length.to_be_bytes());
    frame.push(kind);
    frame.extend_from_slice(body);
    to.write_all(&frame)
}

/// Reads one frame of at most `max` bytes after the length.
fn read(from: &mut impl Read, max: usize) -> io::Result<(u8, Vec<u8>)> {
    let mut length = [0; 4];
    from.read_exact(&mut length)?;
    let length = u32::from_be_bytes(length) as usize;
    if length == 0 || length > max {
        return Err(invalid("a frame of a length not taken"));
    }
    let mut kind = [0];
    from.read_exact(&mut kind)?;
    // filled as it arrives: the length alone reserves nothing
    let mut body = Vec::new();
    from.take(length as u64 - 1).read_to_end(&mut body)?;
    if body.len() + 1 < length {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok((kind[0], body))
}

fn invalid(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

impl Hello {
    /// Writes the frame.
    pub fn write(&self, to: &mut impl Write) -> io::Result<()> {
        write(to, JSON, &serde_json::to_vec(self)?)
    }

    /// Reads the frame, which may be no longer than [`MAX_HELLO`].
    pub fn read(from: &mut impl Read) -> io::Result<Self> {
        match read(from, MAX_HELLO)? {
            (JSON, body) => Ok(serde_json::from_slice(&body)?),
            _ => Err(invalid("not a hello")),
        }
    }
}

impl ToViewer {
    /// Writes the frame.
    pub fn write(&self, to: &mut impl Write) -> io::Result<()> {
        match self {
            Self::Message(bytes) => write(to, MESSAGE, bytes),
            Self::Payload(bytes) => write(to, PAYLOAD, bytes),
            Self::File { sha1, data } => write(to, FILE, &[&sha1[..], data].concat()),
            other => write(to, JSON, &serde_json::to_vec(other)?),
        }
    }

    /// Reads a frame, which may be no longer than [`MAX_FRAME`].
    pub fn read(from: &mut impl Read) -> io::Result<Self> {
        match read(from, MAX_FRAME)? {
            (MESSAGE, body) => Ok(Self::Message(body)),
            (PAYLOAD, body) => Ok(Self::Payload(body)),
            (FILE, body) => match body.split_first_chunk() {
                Some((&sha1, data)) => Ok(Self::File {
                    sha1,
                    data: data.to_vec(),
                }),
                None => Err(invalid("a file without its hash")),
            },
            (JSON, body) => Ok(serde_json::from_slice(&body)?),
            _ => Err(invalid("a frame of an unknown kind")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_kind() -> Vec<ToViewer> {
        vec![
            ToViewer::Refused("no".into()),
            ToViewer::Welcome {
                player_name: "ada".into(),
                protocol: 51,
                server: Some("127.0.0.1:30000".into()),
            },
            ToViewer::Message(vec![0, 1, 2]),
            ToViewer::Payload(Vec::new()),
            ToViewer::Player {
                position: [1.0, -2.5, 3.0],
                pitch: 10.0,
                yaw: 20.0,
                wield_index: 3,
                noclip: false,
            },
            ToViewer::Status(Status::Denied("banned".into())),
            ToViewer::Activity("digging".into()),
            ToViewer::Form(None),
            ToViewer::Form(Some(Menu::Node {
                position: [1, -2, 3],
            })),
            ToViewer::Media(None),
            ToViewer::Media(Some(vec![("a.png".into(), [7; 20])])),
            ToViewer::File {
                sha1: [9; 20],
                data: vec![1, 2, 3],
            },
        ]
    }

    #[test]
    fn frames_come_out_as_they_went_in() {
        let mut bytes = Vec::new();
        let hello = Hello { version: VERSION };
        hello.write(&mut bytes).unwrap();
        for frame in every_kind() {
            frame.write(&mut bytes).unwrap();
        }
        let mut from = bytes.as_slice();
        assert_eq!(Hello::read(&mut from).unwrap(), hello);
        for frame in every_kind() {
            assert_eq!(ToViewer::read(&mut from).unwrap(), frame);
        }
        assert!(ToViewer::read(&mut from).is_err());
    }

    #[test]
    fn world_data_is_not_wrapped_in_json() {
        let mut bytes = Vec::new();
        ToViewer::Payload(vec![9, 8, 7]).write(&mut bytes).unwrap();
        assert_eq!(bytes, [0, 0, 0, 4, PAYLOAD, 9, 8, 7]);
    }

    #[test]
    fn a_file_goes_as_its_hash_and_its_bytes() {
        let mut bytes = Vec::new();
        let file = ToViewer::File {
            sha1: [5; 20],
            data: vec![9],
        };
        file.write(&mut bytes).unwrap();
        assert_eq!(bytes[..6], [0, 0, 0, 22, FILE, 5]);
        assert_eq!(bytes.len(), 26);
    }

    #[test]
    fn a_viewer_asks_for_files_in_short_frames() {
        let want = ToBot::Want(vec![[1; 20]; MAX_WANTED]);
        let mut bytes = Vec::new();
        want.write(&mut bytes).unwrap();
        assert!(bytes.len() <= MAX_REQUEST, "{}", bytes.len());
        assert_eq!(ToBot::read(&mut bytes.as_slice()).unwrap(), want);
        let long = u32::try_from(MAX_REQUEST + 1).unwrap().to_be_bytes();
        let error = ToBot::read(&mut long.as_slice()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn bad_frames_are_errors() {
        // longer than a hello may be, said before it is read
        let long = u32::try_from(MAX_HELLO + 2).unwrap().to_be_bytes();
        let error = Hello::read(&mut long.as_slice()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        for bad in [
            &[0, 0, 0, 0][..],
            &[0, 0, 0, 1, 77],
            &[0, 0, 0, 2, JSON, b'{'],
            &[0, 0, 0, 9, PAYLOAD, 1],
            // a file too short to hold its hash
            &[0, 0, 0, 2, FILE, 1],
        ] {
            assert!(ToViewer::read(&mut &*bad).is_err(), "{bad:?}");
        }
    }
}
