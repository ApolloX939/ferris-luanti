//! A server on loopback, driven by the test.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::{Duration, Instant};

use ferris_luanti::net::UdpTransport;
use ferris_luanti::proto::compress::zstd_compress;
use ferris_luanti::proto::content::{CONTENT_AIR, CONTENT_UNKNOWN};
use ferris_luanti::proto::map::{MapBlock, Node};
use ferris_luanti::proto::message::{AddedObject, ChatKind, PlayerListKind, ToClient, ToServer};
use ferris_luanti::proto::nodemeta::NodeMetadata;
use ferris_luanti::proto::object::{ObjectCommand, ObjectInit, ObjectProperties};
use ferris_luanti::proto::wire::{V3f, V3s16};
use ferris_luanti::session::{AuthError, AuthProvider, Mechanism};
use tokio::net::UdpSocket;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

/// A login that says what the fake server expects, without the arithmetic.
pub(crate) struct StubAuth;

impl AuthProvider for StubAuth {
    fn start(&mut self, _mechanism: Mechanism, _name: &str) -> Result<ToServer, AuthError> {
        Ok(ToServer::SrpBytesA {
            bytes_a: vec![0xa],
            based_on: ferris_luanti::proto::message::LoginBase::Password,
        })
    }

    fn challenge(&mut self, _salt: &[u8], _b: &[u8]) -> Result<ToServer, AuthError> {
        Ok(ToServer::SrpBytesM { bytes_m: vec![0xc] })
    }
}

enum Do {
    Send(Vec<u8>),
    Close,
}

pub(crate) struct Fake {
    pub(crate) addr: String,
    to_do: UnboundedSender<Do>,
    received: std::sync::mpsc::Receiver<Vec<u8>>,
}

async fn receive(server: &mut UdpTransport) -> Option<Vec<u8>> {
    loop {
        let incoming = server.next().await.ok()??;
        if !incoming.data.is_empty() {
            return Some(incoming.data);
        }
    }
}

/// The server's side of a join, its payloads laid out as in PROTOCOL.md.
async fn join(server: &mut UdpTransport, media: Option<(&str, [u8; 20])>) {
    receive(server).await; // Init
    let mut hello = vec![0x00, 0x02, 29, 0, 0, 0, 54];
    hello.extend(2u32.to_be_bytes());
    hello.extend([0, 0]);
    server.send(0, &hello, true).await.unwrap();
    receive(server).await; // SRP A
    let challenge = [0x00, 0x60, 0, 2, 0xaa, 0xbb, 0, 1, 0xcc];
    server.send(0, &challenge, true).await.unwrap();
    receive(server).await; // SRP M
    let mut accept = vec![0x00, 0x03];
    accept.extend([0; 12]);
    accept.extend(7u64.to_be_bytes());
    accept.extend(0.09f32.to_be_bytes());
    accept.extend(2u32.to_be_bytes());
    server.send(0, &accept, true).await.unwrap();
    receive(server).await; // Init2
    // no items, no nodes, and an announcement of one file or none: the
    // names, then their hashes and the remote servers
    let mut names = u32::from(media.is_some()).to_be_bytes().to_vec();
    let mut hashes = Vec::new();
    if let Some((name, sha1)) = media {
        names.extend(u16::try_from(name.len()).unwrap().to_be_bytes());
        names.extend(name.bytes());
        hashes.extend(sha1);
    }
    hashes.extend([0, 0]);
    let bodies: [(u8, &[u8], &[u8]); 3] = [
        (0x3d, &[0, 0, 0, 0, 0], &[]),
        (0x3a, &[1, 0, 0, 0, 0, 0, 0], &[]),
        (0x3c, &names, &hashes),
    ];
    for (command, body, after) in bodies {
        let packed = zstd_compress(body);
        let mut payload = vec![0x00, command];
        payload.extend(u32::try_from(packed.len()).unwrap().to_be_bytes());
        payload.extend(packed);
        payload.extend(after);
        server.send(0, &payload, true).await.unwrap();
    }
}

impl Fake {
    /// A server that lets one client join.
    pub(crate) fn start() -> Self {
        Self::run(true, None)
    }

    /// [`start`](Self::start), with one media file to announce.
    pub(crate) fn with_media(name: &'static str, sha1: [u8; 20]) -> Self {
        Self::run(true, Some((name, sha1)))
    }

    /// A server that refuses the client.
    pub(crate) fn refusing() -> Self {
        Self::run(false, None)
    }

    fn run(accepting: bool, media: Option<(&'static str, [u8; 20])>) -> Self {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.set_nonblocking(true).unwrap();
        let addr = socket.local_addr().unwrap().to_string();
        let (to_do, mut orders) = unbounded_channel();
        let (heard, received) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let socket = UdpSocket::from_std(socket).unwrap();
                let mut datagram = [0; 1500];
                let (_, client) = socket.peek_from(&mut datagram).await.unwrap();
                socket.connect(client).await.unwrap();
                let mut server = UdpTransport::from_socket(socket);
                if accepting {
                    join(&mut server, media).await;
                } else {
                    receive(&mut server).await;
                    // access denied, for a wrong password
                    let denied = [0x00, 0x0a, 0, 0, 0, 0];
                    server.send(0, &denied, true).await.unwrap();
                }
                loop {
                    tokio::select! {
                        order = orders.recv() => match order {
                            Some(Do::Send(payload)) => {
                                server.send(0, &payload, true).await.unwrap();
                            }
                            Some(Do::Close) => {
                                let _ = server.disconnect().await;
                            }
                            None => return,
                        },
                        payload = receive(&mut server) => {
                            let Some(payload) = payload else { return };
                            let _ = heard.send(payload);
                        }
                    }
                }
            });
        });
        Self {
            addr,
            to_do,
            received,
        }
    }

    pub(crate) fn send(&self, message: &ToClient) {
        let payload = message.encode().unwrap();
        let _ = self.to_do.send(Do::Send(payload));
    }

    /// A block of solid undefined nodes below y = 8 and air above, with the
    /// player standing on it in the node (3, 8, 3).
    pub(crate) fn floor(&self) {
        let mut block = MapBlock::filled(Node::new(CONTENT_AIR));
        for x in 0..16 {
            for y in 0..8 {
                for z in 0..16 {
                    block.set_node(V3s16 { x, y, z }, Node::new(CONTENT_UNKNOWN));
                }
            }
        }
        // one of them with a form of its own, such as a chest has
        let mut metadata = NodeMetadata::default();
        metadata.fields.insert(
            "formspec".into(),
            b"field[note;Note;]button[0,0;1,1;ok;OK]".to_vec(),
        );
        let items = b"List main 1\nWidth 0\nItem default:dirt 2\nEndInventoryList\nEndInventory\n";
        metadata.inventory.update(items).unwrap();
        block.set_metadata(V3s16 { x: 1, y: 7, z: 3 }, metadata);
        self.send(&ToClient::BlockData {
            pos: V3s16::default(),
            data: block.encode_network(),
        });
        self.place_player();
    }

    /// Puts the client where `floor` does, without sending any of the map.
    pub(crate) fn place_player(&self) {
        self.send(&ToClient::MovePlayer {
            // in tenths of a node
            position: V3f {
                x: 30.0,
                y: 75.0,
                z: 30.0,
            },
            pitch: 0.0,
            yaw: 0.0,
        });
    }

    /// An inventory with a main list of 8 slots, dirt in the third.
    pub(crate) fn inventory(&self) {
        let empty = "Empty\n";
        let data = format!(
            "List main 8\nWidth 0\n{}Item default:dirt 5\n{}EndInventoryList\nEndInventory\n",
            empty.repeat(2),
            empty.repeat(5)
        );
        self.send(&ToClient::Inventory {
            data: data.into_bytes(),
            skip_wield_anim: false,
        });
    }

    /// Another player, and some dirt lying a node away from where `floor`
    /// puts the client.
    pub(crate) fn objects(&self) {
        let dirt = ObjectProperties {
            visual: "wielditem".into(),
            wield_item: "default:dirt 3".into(),
            ..ObjectProperties::default()
        };
        let announce = |id, name: &str, is_player, z, messages| AddedObject {
            id,
            kind: 101,
            init: ObjectInit {
                name: name.into(),
                is_player,
                id,
                // in tenths of a node
                position: V3f {
                    x: 30.0,
                    y: 80.0,
                    z,
                },
                rotation: V3f::default(),
                hp: 20,
                messages,
            }
            .encode()
            .unwrap(),
        };
        let properties = ObjectCommand::SetProperties(Box::new(dirt)).encode();
        self.send(&ToClient::UpdatePlayerList {
            kind: PlayerListKind::Init,
            names: vec!["bot".into(), "other".into()],
        });
        self.send(&ToClient::ActiveObjectRemoveAdd {
            removed: vec![],
            added: vec![
                announce(1, "other", true, 90.0, vec![]),
                announce(2, "__builtin:item", false, 40.0, vec![properties]),
            ],
        });
    }

    /// A detached inventory, such as a game keeps for its own use.
    pub(crate) fn detached(&self, name: &str) {
        let data = "List craft 1\nWidth 0\nEmpty\nEndInventoryList\nEndInventory\n";
        self.send(&ToClient::DetachedInventory {
            name: name.into(),
            data: Some(data.into()),
        });
    }

    /// Ends the connection from the server's side.
    pub(crate) fn close(&self) {
        let _ = self.to_do.send(Do::Close);
    }

    /// Whether no message of this command comes for a while.
    pub(crate) fn nothing(&self, command: u8) -> bool {
        let end = Instant::now() + Duration::from_millis(500);
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            match self.received.recv_timeout(left) {
                Ok(payload) if payload[..2] == [0x00, command] => return false,
                Ok(_) => {}
                Err(_) => break,
            }
        }
        true
    }

    /// A line of chat, as a command's answer comes.
    pub(crate) fn says(&self, message: &str) {
        self.send(&ToClient::ChatMessage {
            kind: ChatKind::Raw,
            sender: String::new(),
            message: message.into(),
            timestamp: 1,
        });
    }

    /// The `/help` form, listing `help` and `ban`, with a description.
    pub(crate) fn shows_help(&self, description: &str) {
        let formspec = format!(
            "tablecolumns[color;tree;text;text]             table[0,0;9,9;list;#FFF,0,Command,Parameters,#7AF,0,*builtin*,,             #7F7,1,help,all,#BBB,1,ban,name;0]textarea[0,9;9,1;;;{description}]"
        );
        self.send(&ToClient::ShowFormspec {
            formname: "__builtin:help_cmds".into(),
            formspec,
        });
    }

    /// The client's next message of this command.
    pub(crate) fn gets(&self, command: u8) -> Vec<u8> {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let payload = self
                .received
                .recv_timeout(end - Instant::now())
                .expect("the client never sent it");
            if payload[..2] == [0x00, command] {
                return payload;
            }
        }
    }
}
