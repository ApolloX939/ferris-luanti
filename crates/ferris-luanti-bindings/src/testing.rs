//! A server on loopback, driven by the test.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::{Duration, Instant};

use ferris_luanti::net::UdpTransport;
use ferris_luanti::proto::compress::zstd_compress;
use ferris_luanti::proto::message::{ToClient, ToServer};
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
async fn join(server: &mut UdpTransport) {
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
    // no items, no nodes, and an announcement of no files
    let bodies: [(u8, &[u8], &[u8]); 3] = [
        (0x3d, &[0, 0, 0, 0, 0], &[]),
        (0x3a, &[1, 0, 0, 0, 0, 0, 0], &[]),
        (0x3c, &[0, 0, 0, 0], &[0, 0]),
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
        Self::run(true)
    }

    /// A server that refuses the client.
    pub(crate) fn refusing() -> Self {
        Self::run(false)
    }

    fn run(accepting: bool) -> Self {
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
                    join(&mut server).await;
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

    /// Ends the connection from the server's side.
    pub(crate) fn close(&self) {
        let _ = self.to_do.send(Do::Close);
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
